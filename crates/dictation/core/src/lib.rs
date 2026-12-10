//! The domain and use cases of the `dictation` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `dictation-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use dictation_contract::{Channel, ListeningState, TranscriptEvent, Turn, Word};

/// A probability above this value means that the sentence ended.
const SENTENCE_END: f32 = 0.5;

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
        }
    }

    /// The text that is not final yet, for a live view.
    #[must_use]
    pub fn partial(&self) -> &str {
        &self.partial
    }

    /// Take one event. Returns the turn that the event ends, if any.
    pub fn push(&mut self, event: TranscriptEvent) -> Option<Turn> {
        match event {
            TranscriptEvent::Partial { text } => {
                self.partial = text;
                None
            }
            TranscriptEvent::Commit { words } => {
                self.note_end(&words);
                self.committed.extend(words);
                self.partial.clear();
                None
            }
            TranscriptEvent::Replace { words } => {
                self.note_end(&words);
                self.committed = words;
                self.partial.clear();
                None
            }
            TranscriptEvent::Language { code } => {
                self.language = Some(code);
                None
            }
            TranscriptEvent::EndOfTurn { at, probability } => {
                self.last_at = self.last_at.max(at);
                if probability > SENTENCE_END {
                    self.take_turn(false)
                } else {
                    None
                }
            }
        }
    }

    /// The session ended. Returns the words that no turn holds yet.
    pub fn finish(&mut self) -> Option<Turn> {
        self.take_turn(true)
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
        let turn = a.push(end_of_turn(1.9, 0.93));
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
        a.push(commit(vec![word("Hello.", 0.1, 0.6)]));
        assert_eq!(
            a.finish().map(|t| t.text),
            Some("Hello.".to_owned()),
            "one turn"
        );
        assert_eq!(a.finish(), None, "no second turn");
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
