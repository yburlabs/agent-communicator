//! The domain and use cases of the `dictation` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `dictation-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

mod duplicates;

use dictation_contract::{Channel, ListeningState, TranscriptEvent, Turn, Word};
pub use duplicates::{CAP_MS, DuplicateFilter, Mic, Settled};

/// A probability above this value means that the sentence ended.
const SENTENCE_END: f32 = 0.5;

/// A turn that spans this many seconds of final words ends at the next commit.
const MAX_TURN_SECONDS: f64 = 25.0;

/// A turn that holds this many final words ends at the next commit.
const MAX_TURN_WORDS: usize = 120;

/// A turn with final words ends after this many seconds with no event.
const QUIET_END_SECONDS: f64 = 2.5;

/// How long after a sentence end the engine may still send the last words, in seconds of audio.
/// The engine sends the end 0.24 s into the pause and the words at 0.48 s.
const LAST_WORDS_WITHIN: f64 = 0.8;

/// What the caller does after a click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickAction {
    /// Start the microphone and open a recognizer session.
    StartCapture,
    /// Stop the microphone and finish the session.
    StopCapture,
    /// Do nothing: dictation is between two states.
    Ignore,
}

/// The state machine of dictation. It does no I/O: the caller does the work
/// that each [`ClickAction`] names and reports back.
#[derive(Debug)]
pub struct Listener {
    state: ListeningState,
}

impl Default for Listener {
    fn default() -> Self {
        Self::new()
    }
}

impl Listener {
    /// A listener in the `Idle` state.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: ListeningState::Idle,
        }
    }

    /// The current state.
    #[must_use]
    pub const fn state(&self) -> &ListeningState {
        &self.state
    }

    /// The user clicked the button: the first click starts, the next stops.
    pub fn click(&mut self) -> ClickAction {
        match self.state {
            ListeningState::Idle | ListeningState::Unavailable { .. } => {
                self.state = ListeningState::Starting;
                ClickAction::StartCapture
            }
            ListeningState::Listening => {
                self.state = ListeningState::Finishing;
                ClickAction::StopCapture
            }
            ListeningState::Starting | ListeningState::Finishing => ClickAction::Ignore,
        }
    }

    /// The microphone and the recognizer run.
    pub fn started(&mut self) {
        if self.state == ListeningState::Starting {
            self.state = ListeningState::Listening;
        }
    }

    /// The recognizer gave its last events.
    pub fn finished(&mut self) {
        if self.state == ListeningState::Finishing {
            self.state = ListeningState::Idle;
        }
    }

    /// A part failed. Dictation stops until the next click.
    pub fn failed(&mut self, reason: impl Into<String>) {
        self.state = ListeningState::Unavailable {
            reason: reason.into(),
        };
    }
}

/// Builds [`Turn`]s from the events of one session.
#[derive(Debug)]
pub struct TurnAssembler {
    channel: Channel,
    committed: Vec<Word>,
    partial: String,
    language: Option<String>,
    last_at: f64,
    /// Seconds of audio since the last event.
    quiet: f64,
    /// The time of a sentence end that came before the last words of the sentence.
    ended_at: Option<f64>,
}

impl TurnAssembler {
    /// An assembler with no text, for the turns of one channel.
    #[must_use]
    pub const fn new(channel: Channel) -> Self {
        Self {
            channel,
            committed: Vec::new(),
            partial: String::new(),
            language: None,
            last_at: 0.0,
            quiet: 0.0,
            ended_at: None,
        }
    }

    /// The text that is not final yet, for a live view.
    #[must_use]
    pub fn partial(&self) -> &str {
        &self.partial
    }

    /// Take one event. Returns the turn that the event ends, if any. A sentence
    /// end gives its turn with the words that follow it, or from [`Self::settle`].
    pub fn push(&mut self, event: TranscriptEvent) -> Option<Turn> {
        self.quiet = 0.0;
        match event {
            TranscriptEvent::Partial { text } => {
                // New words after the end mean that the speaker went on.
                if self.ended_at.is_some() && text != self.partial {
                    self.ended_at = None;
                }
                self.partial = text;
                None
            }
            TranscriptEvent::Commit { words } => {
                let turn = self.words_after_end(&words);
                self.note_end(&words);
                self.committed.extend(words);
                self.partial.clear();
                turn.or_else(|| self.close_if_ended())
                    .or_else(|| self.take_if_long())
            }
            TranscriptEvent::Replace { words } => {
                let turn = self.words_after_end(&words);
                self.note_end(&words);
                self.committed = words;
                self.partial.clear();
                turn.or_else(|| self.close_if_ended())
                    .or_else(|| self.take_if_long())
            }
            TranscriptEvent::Language { code } => {
                self.language = Some(code);
                None
            }
            TranscriptEvent::EndOfTurn { at, probability } => {
                self.last_at = self.last_at.max(at);
                // The engine sends the end 0.24 s into the pause, before the last
                // words of the sentence. The turn closes with those words.
                if probability > SENTENCE_END {
                    self.ended_at = Some(at);
                }
                None
            }
        }
    }

    /// `seconds` of audio passed with no event. Returns the turn that the
    /// silence ends: final words and no event for 2.5 s. The host calls this
    /// with the length of each block of audio, so the audio is the clock.
    pub fn tick(&mut self, seconds: f64) -> Option<Turn> {
        self.quiet += seconds;
        if self.quiet >= QUIET_END_SECONDS && !self.committed.is_empty() {
            self.take_turn(false)
        } else {
            None
        }
    }

    /// Call as the audio goes on, with the seconds of audio so far. A sentence
    /// end whose last words never came gives its turn, from the live text.
    pub fn settle(&mut self, now: f64) -> Option<Turn> {
        let at = self.ended_at?;
        if now < at + LAST_WORDS_WITHIN {
            return None;
        }
        self.ended_at = None;
        self.take_turn(true)
    }

    /// Words that start after the sentence end belong to the next sentence.
    /// Gives the turn of the words before them, if any.
    fn words_after_end(&mut self, words: &[Word]) -> Option<Turn> {
        let at = self.ended_at?;
        if words.first().is_some_and(|w| w.start >= at) {
            self.ended_at = None;
            return self.take_turn(false);
        }
        None
    }

    fn close_if_ended(&mut self) -> Option<Turn> {
        self.ended_at.take()?;
        self.take_turn(false)
    }

    /// The session ended. Returns the words that no turn holds yet.
    pub fn finish(&mut self) -> Option<Turn> {
        self.ended_at = None;
        self.take_turn(true)
    }

    /// A speaker who never pauses would make one turn that grows without end.
    fn take_if_long(&mut self) -> Option<Turn> {
        let span = match (self.committed.first(), self.committed.last()) {
            (Some(first), Some(last)) => last.end - first.start,
            _ => return None,
        };
        if span >= MAX_TURN_SECONDS || self.committed.len() >= MAX_TURN_WORDS {
            self.take_turn(false)
        } else {
            None
        }
    }

    const fn note_end(&mut self, words: &[Word]) {
        if let Some(word) = words.last() {
            self.last_at = self.last_at.max(word.end);
        }
    }

    // `use_partial`: with no final words, keep the open text. Only the end of the
    // session does that: at its end the engine sends the end of turn before the last words.
    fn take_turn(&mut self, use_partial: bool) -> Option<Turn> {
        let words = std::mem::take(&mut self.committed);
        let partial = std::mem::take(&mut self.partial);
        let (text, started_at, ended_at) = match (words.first(), words.last()) {
            (Some(first), Some(last)) => {
                let text = words
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                (text, first.start, last.end)
            }
            // The engine gave no final words: keep what the user saw.
            _ if use_partial => (partial, self.last_at, self.last_at),
            _ => return None,
        };
        let text = text.trim().to_owned();
        if text.is_empty() {
            return None;
        }
        Some(Turn {
            channel: self.channel.clone(),
            text,
            language: self.language.clone(),
            started_at,
            ended_at,
        })
    }
}

/// The loudness of a frame: its root mean square, from 0 to 1.
#[must_use]
pub fn level(frames: &[f32]) -> f32 {
    if frames.is_empty() {
        return 0.0;
    }
    let (sum, count) = frames.iter().fold((0.0_f32, 0.0_f32), |(sum, n), x| {
        (x.mul_add(*x, sum), n + 1.0)
    });
    (sum / count).sqrt().min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mic() -> Channel {
        Channel::Input {
            device: "mic".to_owned(),
        }
    }

    fn word(text: &str, start: f64, end: f64) -> Word {
        Word {
            text: text.to_owned(),
            start,
            end,
        }
    }

    fn commit(words: Vec<Word>) -> TranscriptEvent {
        TranscriptEvent::Commit { words }
    }

    fn end_of_turn(at: f64, probability: f32) -> TranscriptEvent {
        TranscriptEvent::EndOfTurn { at, probability }
    }

    #[test]
    fn clicks_start_then_stop() {
        let mut l = Listener::default();
        assert_eq!(l.click(), ClickAction::StartCapture, "first click");
        assert_eq!(l.state(), &ListeningState::Starting, "starting");
        assert_eq!(l.click(), ClickAction::Ignore, "click while starting");
        l.started();
        assert_eq!(l.state(), &ListeningState::Listening, "listening");
        assert_eq!(l.click(), ClickAction::StopCapture, "second click");
        assert_eq!(l.click(), ClickAction::Ignore, "click while finishing");
        l.finished();
        assert_eq!(l.state(), &ListeningState::Idle, "idle again");
    }

    #[test]
    fn a_failure_blocks_until_the_next_click() {
        let mut l = Listener::new();
        l.click();
        l.failed("no microphone");
        assert_eq!(
            l.state(),
            &ListeningState::Unavailable {
                reason: "no microphone".to_owned()
            },
            "unavailable"
        );
        assert_eq!(l.click(), ClickAction::StartCapture, "retry");
    }

    #[test]
    fn late_reports_do_not_change_other_states() {
        let mut l = Listener::new();
        l.started();
        l.finished();
        assert_eq!(l.state(), &ListeningState::Idle, "still idle");
    }

    #[test]
    fn a_commit_past_25_seconds_closes_the_turn() {
        let mut a = TurnAssembler::new(mic());
        assert_eq!(a.push(commit(vec![word("one", 0.0, 12.0)])), None);
        assert_eq!(a.push(commit(vec![word("two", 12.0, 24.9)])), None);
        let turn = a.push(commit(vec![word("three", 24.9, 25.0)]));
        assert_eq!(turn.map(|t| t.text), Some("one two three".to_owned()));
        assert_eq!(a.finish(), None, "the turn took every word");
    }

    #[test]
    fn a_commit_of_120_words_closes_the_turn() {
        let mut a = TurnAssembler::new(mic());
        let words = (0..119)
            .map(|n| {
                word(
                    "w",
                    f64::from(n) * 0.1,
                    f64::mul_add(f64::from(n), 0.1, 0.05),
                )
            })
            .collect();
        assert_eq!(a.push(commit(words)), None);
        let turn = a.push(commit(vec![word("last", 12.0, 12.1)]));
        assert_eq!(turn.map(|t| t.text.split(' ').count()), Some(120));
    }

    #[test]
    fn a_short_run_of_words_stays_open() {
        let mut a = TurnAssembler::new(mic());
        assert_eq!(a.push(commit(vec![word("hi", 0.0, 10.0)])), None);
        assert_eq!(a.push(commit(vec![word("there", 10.0, 24.0)])), None);
    }

    #[test]
    fn two_and_a_half_seconds_with_no_event_close_the_turn() {
        let mut a = TurnAssembler::new(mic());
        a.push(commit(vec![word("hello", 0.0, 0.4)]));
        assert_eq!(a.tick(1.0), None);
        assert_eq!(a.tick(1.4), None, "2.4 s is not enough");
        let turn = a.tick(0.1);
        assert_eq!(turn.map(|t| t.text), Some("hello".to_owned()));
        assert_eq!(a.tick(5.0), None, "an empty assembler has no turn");
    }

    #[test]
    fn an_event_restarts_the_quiet_time() {
        let mut a = TurnAssembler::new(mic());
        a.push(commit(vec![word("hello", 0.0, 0.4)]));
        assert_eq!(a.tick(2.0), None);
        a.push(TranscriptEvent::Partial {
            text: "wor".to_owned(),
        });
        assert_eq!(a.tick(2.0), None, "the partial restarted the count");
        assert!(a.tick(0.6).is_some());
    }

    #[test]
    fn quiet_with_only_a_partial_keeps_it() {
        let mut a = TurnAssembler::new(mic());
        a.push(TranscriptEvent::Partial {
            text: "wor".to_owned(),
        });
        assert_eq!(a.tick(10.0), None);
        assert_eq!(a.partial(), "wor");
    }

    #[test]
    fn a_sentence_end_closes_a_turn() {
        let mut a = TurnAssembler::new(mic());
        a.push(TranscriptEvent::Language {
            code: "ru".to_owned(),
        });
        a.push(TranscriptEvent::Partial {
            text: "Привет".to_owned(),
        });
        assert_eq!(a.partial(), "Привет", "live text");
        a.push(commit(vec![
            word("Привет,", 0.5, 0.9),
            word("мир.", 1.0, 1.4),
        ]));
        assert_eq!(a.partial(), "", "commit clears the partial");
        assert_eq!(a.push(end_of_turn(1.9, 0.93)), None, "the words may follow");
        assert_eq!(a.settle(2.0), None, "not yet");
        let turn = a.settle(2.8);
        assert_eq!(
            turn,
            Some(Turn {
                channel: mic(),
                text: "Привет, мир.".to_owned(),
                language: Some("ru".to_owned()),
                started_at: 0.5,
                ended_at: 1.4,
            }),
            "turn"
        );
        assert_eq!(a.finish(), None, "nothing left");
    }

    #[test]
    fn a_pause_that_goes_on_keeps_the_words() {
        let mut a = TurnAssembler::new(mic());
        a.push(commit(vec![word("so", 0.0, 0.2)]));
        assert_eq!(a.push(end_of_turn(0.8, 0.2)), None, "speaker goes on");
        a.push(commit(vec![word("then", 1.0, 1.3)]));
        let turn = a.finish();
        assert_eq!(turn.map(|t| t.text), Some("so then".to_owned()), "joined");
    }

    #[test]
    fn replace_swaps_the_open_words() {
        let mut a = TurnAssembler::new(mic());
        a.push(commit(vec![word("hello", 0.0, 0.3)]));
        a.push(TranscriptEvent::Replace {
            words: vec![word("Hello.", 0.0, 0.4)],
        });
        assert_eq!(
            a.finish().map(|t| t.text),
            Some("Hello.".to_owned()),
            "replaced"
        );
    }

    #[test]
    fn finish_keeps_a_partial_when_nothing_is_final() {
        let mut a = TurnAssembler::new(mic());
        a.push(TranscriptEvent::Partial {
            text: " maybe ".to_owned(),
        });
        a.push(end_of_turn(2.0, 0.1));
        let turn = a.finish();
        assert_eq!(
            turn,
            Some(Turn {
                channel: mic(),
                text: "maybe".to_owned(),
                language: None,
                started_at: 2.0,
                ended_at: 2.0,
            }),
            "partial turn"
        );
    }

    #[test]
    fn the_end_of_turn_before_the_last_words_gives_one_turn() {
        let mut a = TurnAssembler::new(mic());
        a.push(TranscriptEvent::Partial {
            text: "Hello.".to_owned(),
        });
        assert_eq!(a.push(end_of_turn(1.0, 0.8)), None, "no final words yet");
        let turn = a.push(commit(vec![word("Hello.", 0.1, 0.6)]));
        assert_eq!(turn.map(|t| t.text), Some("Hello.".to_owned()), "one turn");
        assert_eq!(a.finish(), None, "no second turn");
    }

    #[test]
    fn the_last_words_after_the_sentence_end_close_the_turn_at_once() {
        // The engine sends the end 0.24 s into the pause and the words 0.24 s later.
        let mut a = TurnAssembler::new(mic());
        assert_eq!(a.push(end_of_turn(4.12, 0.58)), None, "no words yet");
        let turn = a.push(commit(vec![
            word("Покажи", 2.88, 3.2),
            word("погоду.", 3.48, 3.88),
        ]));
        assert_eq!(
            turn.map(|t| t.text),
            Some("Покажи погоду.".to_owned()),
            "the turn waits for no later speech"
        );
        assert_eq!(a.finish(), None, "no second turn");
    }

    #[test]
    fn a_sentence_whose_end_had_a_low_chance_joins_the_next_one() {
        // The first end is 0.49, so the speaker goes on. The second end comes
        // before the words of the second sentence, which close the turn.
        let mut a = TurnAssembler::new(mic());
        a.push(commit(vec![word("Привет.", 0.0, 0.5)]));
        assert_eq!(a.push(end_of_turn(0.8, 0.49)), None, "not an end");
        assert_eq!(a.push(end_of_turn(2.0, 0.82)), None, "words follow");
        let turn = a.push(commit(vec![word("Хочу.", 1.2, 1.7)]));
        assert_eq!(
            turn.map(|t| t.text),
            Some("Привет. Хочу.".to_owned()),
            "one turn"
        );
    }

    #[test]
    fn words_that_start_after_the_end_belong_to_the_next_turn() {
        // The end at 1.0 came first, then new speech began at 1.2.
        let mut a = TurnAssembler::new(mic());
        a.push(end_of_turn(1.0, 0.9));
        assert_eq!(a.push(commit(vec![word("two", 1.2, 1.5)])), None, "kept");
        assert_eq!(a.finish().map(|t| t.text), Some("two".to_owned()), "later");
    }

    #[test]
    fn an_end_with_no_last_words_settles_from_the_live_text() {
        let mut a = TurnAssembler::new(mic());
        a.push(TranscriptEvent::Partial {
            text: "Стоп".to_owned(),
        });
        a.push(end_of_turn(2.0, 0.9));
        assert_eq!(a.settle(2.5), None, "the words may still come");
        assert_eq!(
            a.settle(2.9).map(|t| t.text),
            Some("Стоп".to_owned()),
            "settled"
        );
        assert_eq!(a.settle(9.0), None, "once");
    }

    #[test]
    fn new_live_words_cancel_a_waiting_end() {
        let mut a = TurnAssembler::new(mic());
        a.push(TranscriptEvent::Partial {
            text: "раз".to_owned(),
        });
        a.push(end_of_turn(1.0, 0.9));
        a.push(TranscriptEvent::Partial {
            text: "раз два".to_owned(),
        });
        assert_eq!(a.settle(5.0), None, "the speaker went on");
    }

    #[test]
    fn an_empty_session_gives_no_turn() {
        assert_eq!(TurnAssembler::new(mic()).finish(), None, "no turn");
    }

    #[test]
    fn level_is_the_rms_in_range() {
        assert!(level(&[]).abs() < f32::EPSILON, "empty is silent");
        assert!(
            (level(&[0.5, -0.5, 0.5, -0.5]) - 0.5).abs() < 1e-6,
            "rms of a square wave"
        );
        assert!(
            (level(&[3.0, -3.0]) - 1.0).abs() < f32::EPSILON,
            "clamped to 1"
        );
    }
}

use dictation_contract::{ChannelInfo, Transport};

/// The app that owns an audio process.
///
/// A browser or an Electron app plays sound from helper processes with ids
/// such as `com.google.Chrome.helper.Renderer`. This gives the id of the app
/// itself, so all its helpers share one channel.
#[must_use]
pub fn app_of(bundle: &str) -> &str {
    bundle
        .to_ascii_lowercase()
        .find(".helper")
        .and_then(|at| bundle.get(..at))
        .filter(|app| !app.is_empty())
        .unwrap_or(bundle)
}

/// The apps that only play music. The app does not recognize their sound:
/// it records the fact of listening. An app that also plays speech, such as
/// a browser or a podcast app, is not in the list.
const MUSIC_APPS: [&str; 8] = [
    "com.apple.Music",
    "com.apple.iTunes",
    "com.spotify.client",
    "com.tidal.desktop",
    "com.deezer.deezer-desktop",
    "ru.yandex.desktop.music",
    "com.amazon.music",
    "org.strawberrymusicplayer.strawberry",
];

/// True if `channel` is an app that plays only music.
#[must_use]
pub fn is_music(channel: &Channel) -> bool {
    matches!(channel, Channel::App { bundle } if MUSIC_APPS.iter().any(|app| app.eq_ignore_ascii_case(bundle)))
}

/// One time that music played in an app, from `started_at_ms` to `ended_at_ms`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MusicSpell {
    /// The bundle id of the app.
    pub bundle: String,
    /// When the music started, in milliseconds since the Unix epoch.
    pub started_at_ms: i64,
    /// When the music stopped, in milliseconds since the Unix epoch.
    pub ended_at_ms: i64,
}

/// Follows which music apps play, from one poll of the channels to the next.
#[derive(Debug, Default)]
pub struct MusicTracker {
    since: std::collections::HashMap<String, i64>,
}

impl MusicTracker {
    /// The music apps in `playing` now, at `now_ms`. Gives the spells of the
    /// apps that stopped since the last call.
    pub fn update(&mut self, playing: &[Channel], now_ms: i64) -> Vec<MusicSpell> {
        let now: Vec<&str> = playing
            .iter()
            .filter(|channel| is_music(channel))
            .map(|channel| match channel {
                Channel::App { bundle } => bundle.as_str(),
                Channel::Input { device } => device.as_str(),
                Channel::SystemOutput => "system",
            })
            .collect();
        for bundle in &now {
            self.since.entry((*bundle).to_owned()).or_insert(now_ms);
        }
        let mut spells = Vec::new();
        self.since.retain(|bundle, started_at_ms| {
            let keep = now.contains(&bundle.as_str());
            if !keep {
                spells.push(MusicSpell {
                    bundle: bundle.clone(),
                    started_at_ms: *started_at_ms,
                    ended_at_ms: now_ms,
                });
            }
            keep
        });
        spells.sort_by(|a, b| {
            a.started_at_ms
                .cmp(&b.started_at_ms)
                .then(a.bundle.cmp(&b.bundle))
        });
        spells
    }

    /// End every spell at `now_ms`, when the user stops listening.
    pub fn finish(&mut self, now_ms: i64) -> Vec<MusicSpell> {
        self.update(&[], now_ms)
    }
}

/// The channels to listen to. An app channel always counts. An input
/// device on Bluetooth counts only if `bluetooth_inputs` is true, because
/// opening its microphone lowers the sound in the headphones.
#[must_use]
pub fn wanted(found: &[ChannelInfo], bluetooth_inputs: bool) -> Vec<Channel> {
    found
        .iter()
        .filter(|info| match (&info.channel, info.transport) {
            (Channel::Input { .. }, Transport::Bluetooth) => bluetooth_inputs,
            _ => true,
        })
        .map(|info| info.channel.clone())
        .collect()
}

#[cfg(test)]
mod wanted_tests {
    use super::*;

    fn app(bundle: &str) -> Channel {
        Channel::App {
            bundle: bundle.to_owned(),
        }
    }

    #[test]
    fn only_music_apps_are_music() {
        assert!(is_music(&app("com.spotify.client")), "spotify");
        assert!(is_music(&app("com.apple.Music")), "music");
        assert!(
            !is_music(&app("com.google.Chrome")),
            "a browser also plays speech"
        );
        assert!(
            !is_music(&Channel::Input {
                device: "com.spotify.client".to_owned()
            }),
            "a device"
        );
    }

    #[test]
    fn the_tracker_gives_a_spell_when_the_music_stops() {
        let mut tracker = MusicTracker::default();
        let spotify = app("com.spotify.client");
        assert!(
            tracker
                .update(std::slice::from_ref(&spotify), 1_000)
                .is_empty(),
            "starts"
        );
        assert!(
            tracker
                .update(&[spotify.clone(), app("com.google.Chrome")], 3_000)
                .is_empty(),
            "plays"
        );
        let spells = tracker.update(&[app("com.google.Chrome")], 9_000);
        assert_eq!(
            spells,
            vec![MusicSpell {
                bundle: "com.spotify.client".to_owned(),
                started_at_ms: 1_000,
                ended_at_ms: 9_000
            }],
            "stops"
        );
        assert!(tracker.update(&[], 10_000).is_empty(), "nothing left");
    }

    #[test]
    fn stopping_to_listen_ends_the_spells() {
        let mut tracker = MusicTracker::default();
        tracker.update(&[app("com.apple.Music")], 5);
        assert_eq!(tracker.finish(50).len(), 1, "one spell");
        assert!(tracker.finish(60).is_empty(), "once");
    }

    #[test]
    fn helpers_share_the_channel_of_their_app() {
        assert_eq!(
            app_of("com.google.Chrome.helper.Renderer"),
            "com.google.Chrome",
            "chrome"
        );
        assert_eq!(
            app_of("com.tinyspeck.slackmacgap.helper"),
            "com.tinyspeck.slackmacgap",
            "slack"
        );
        assert_eq!(app_of("com.apple.Music"), "com.apple.Music", "plain app");
        assert_eq!(app_of(".helper"), ".helper", "nothing before");
    }

    fn input(uid: &str, transport: Transport) -> ChannelInfo {
        ChannelInfo {
            channel: Channel::Input {
                device: uid.to_owned(),
            },
            transport,
        }
    }

    fn found() -> Vec<ChannelInfo> {
        vec![
            input("BuiltInMicrophoneDevice", Transport::Other),
            input("AirPods", Transport::Bluetooth),
            ChannelInfo {
                channel: Channel::SystemOutput,
                transport: Transport::Other,
            },
        ]
    }

    #[test]
    fn a_bluetooth_microphone_stays_closed_by_default() {
        let ids: Vec<String> = wanted(&found(), false).iter().map(Channel::id).collect();
        assert_eq!(
            ids,
            vec!["input:BuiltInMicrophoneDevice", "output:system"],
            "no headset mic"
        );
    }

    #[test]
    fn the_user_can_turn_the_bluetooth_microphone_on() {
        let ids: Vec<String> = wanted(&found(), true).iter().map(Channel::id).collect();
        assert_eq!(ids.len(), 3, "all channels");
        assert!(ids.contains(&"input:AirPods".to_owned()), "the headset mic");
    }

    #[test]
    fn the_system_output_is_never_dropped() {
        let only = vec![ChannelInfo {
            channel: Channel::SystemOutput,
            transport: Transport::Other,
        }];
        assert_eq!(wanted(&only, false), vec![Channel::SystemOutput], "kept");
    }
}
