//! What the satellite shows of the app's own work, with no text.
//!
//! The satellite speaks one language: pulses. A pulse is a short line of
//! light that leaves the button's figure, flows along an arc to the
//! satellite and lands in it: a ring opens around the mark and the glass
//! glows for a moment.
//!
//! 1. The beat: while the satellite shows, a pulse leaves the button at the
//!    tempo of the button's own loop, and the satellite's tint breathes
//!    with it. While the agent works the beat is twice as fast.
//! 2. Recognition: a burst of new words sends a faint pulse that fades on
//!    the way. A turn that goes to the journal sends a bright pulse that
//!    lands.
//! 3. The agent finished: notes bloom in the color of the first note's
//!    kind, nothing to keep grays the mark for a moment, and a dim amber
//!    dot stays after a failure or a limit pause until a batch succeeds.
//!
//! [`Activity`] turns each [`Happening`] into the standing [`Scene`] and
//! the one-shot [`Cue`]s. The curves below give every motion as a function
//! of its progress, so the adapter animates them and a snapshot draws any
//! frame of them.

use core::f64::consts::PI;

use notes_feed_contract::Happening;

/// The shortest gap between two faint pulses, in milliseconds: at most 10
/// a second.
pub const HEARD_GAP_MS: i64 = 100;
/// The seconds of a faint pulse: it fades before it reaches the satellite.
pub const HEARD_SECONDS: f64 = 0.6;
/// The seconds of a bright pulse: its flight and its landing.
pub const PULSE_SECONDS: f64 = 0.9;
/// The share of a pulse that its flight takes; the landing takes the rest.
pub const TRAVEL_SHARE: f64 = 0.55;
/// The seconds of a bloom.
pub const BLOOM_SECONDS: f64 = 0.9;
/// The seconds in which the mark settles.
pub const SETTLE_SECONDS: f64 = 0.7;
/// The seconds that the satellite stays after the last signal, so the
/// bloom or the settle plays before it fades.
pub const LINGER_SECONDS: f64 = 1.6;
/// The longest beat, in seconds: a slower loop of the button beats 2 or 3
/// times in each of its cycles, so the satellite never looks asleep.
pub const MAX_BEAT_SECONDS: f64 = 2.4;
/// The shortest beat, in seconds: far below 3 flashes a second (WCAG 2.3.1).
pub const MIN_BEAT_SECONDS: f64 = 0.8;
/// The radius where the mark ends, as a share of the orb's radius. A
/// landing ring starts there.
pub const MARK_SHARE: f64 = 0.55;

/// The tempo of the satellite.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mood {
    /// At rest: the satellite beats with the button.
    #[default]
    Calm,
    /// The agent thinks: the satellite beats twice as fast.
    Busy,
}

/// What the satellite shows until the next happening.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scene {
    /// The satellite shows by itself, parked: the user listens, or the
    /// agent works on what they said.
    pub held: bool,
    /// The tempo.
    pub mood: Mood,
    /// A dim amber dot: the last batch failed, or a limit pauses the agent.
    pub trouble: bool,
}

/// A motion that plays once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cue {
    /// New words: a faint pulse leaves the button and fades on the way.
    Ripple,
    /// A turn: a bright pulse flies to the satellite and lands in it.
    Spark,
    /// Notes landed: the satellite blooms in the color of the first note.
    Bloom {
        /// The ids of the notes that landed.
        notes: Vec<String>,
    },
    /// The mark settles, with a short gray tint: checked, nothing to keep.
    Settle,
}

/// What one happening changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// The scene after it.
    pub scene: Scene,
    /// The motions to play now.
    pub cues: Vec<Cue>,
}

/// The state behind the satellite's signals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    listening: bool,
    busy: bool,
    trouble: bool,
}

impl Activity {
    /// The scene now.
    #[must_use]
    pub const fn scene(self) -> Scene {
        Scene {
            held: self.listening || self.busy,
            mood: if self.busy { Mood::Busy } else { Mood::Calm },
            trouble: self.trouble,
        }
    }

    /// Apply `happening`. Recognition shows only while the satellite is
    /// held, so words that come after the user stopped show nothing new.
    pub fn on(&mut self, happening: &Happening) -> Change {
        let held = self.scene().held;
        let cue = match happening {
            Happening::ListeningStarted => {
                self.listening = true;
                None
            }
            Happening::ListeningStopped => {
                self.listening = false;
                None
            }
            Happening::Heard => held.then_some(Cue::Ripple),
            Happening::Committed => held.then_some(Cue::Spark),
            Happening::BatchSent => {
                self.busy = true;
                None
            }
            Happening::BatchWrote { notes } => {
                self.busy = false;
                self.trouble = false;
                Some(Cue::Bloom {
                    notes: notes.clone(),
                })
            }
            Happening::BatchNothing => {
                self.busy = false;
                self.trouble = false;
                Some(Cue::Settle)
            }
            Happening::BatchFailed | Happening::AgentPaused => {
                self.busy = false;
                self.trouble = true;
                None
            }
            Happening::AgentOff => {
                self.busy = false;
                self.trouble = false;
                None
            }
        };
        Change {
            scene: self.scene(),
            cues: cue.into_iter().collect(),
        }
    }
}

/// Lets through at most one event in each gap of [`HEARD_GAP_MS`]. The
/// recognizer gives partial words many times a second on each channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coalescer {
    last_ms: Option<i64>,
}

impl Coalescer {
    /// Tell if an event at `now_ms` goes through.
    pub fn admit(&mut self, now_ms: i64) -> bool {
        let open = self
            .last_ms
            .is_none_or(|last| now_ms.saturating_sub(last) >= HEARD_GAP_MS || now_ms < last);
        if open {
            self.last_ms = Some(now_ms);
        }
        open
    }
}

fn ease_out(p: f64) -> f64 {
    1.0 - (1.0 - p.clamp(0.0, 1.0)).powi(3)
}

fn ease_in_out(p: f64) -> f64 {
    let p = p.clamp(0.0, 1.0);
    if p < 0.5 {
        4.0 * p * p * p
    } else {
        1.0 - (-2.0f64).mul_add(p, 2.0).powi(3) / 2.0
    }
}

/// The beat of the satellite, in seconds, for a button whose loop takes
/// `loop_seconds`. A long loop is split into whole beats, so the beat
/// stays in step with it.
#[must_use]
pub fn beat_seconds(loop_seconds: f64, mood: Mood) -> f64 {
    let cycle = if loop_seconds.is_finite() && loop_seconds > 0.0 {
        loop_seconds
    } else {
        MAX_BEAT_SECONDS
    };
    let beats = (cycle / MAX_BEAT_SECONDS).ceil().max(1.0);
    let calm = cycle / beats;
    let beat = match mood {
        Mood::Calm => calm,
        Mood::Busy => calm / 2.0,
    };
    beat.max(MIN_BEAT_SECONDS)
}

/// The lit part of a pulse's path at progress `p` of the pulse, 0 to 1: its
/// tail and its head, as shares of the path. The line leaves the button,
/// stretches, and is drawn into the satellite at [`TRAVEL_SHARE`].
#[must_use]
pub fn travel(p: f64) -> (f64, f64) {
    let flight = (p / TRAVEL_SHARE).clamp(0.0, 1.0);
    let head = ease_in_out(flight / 0.6);
    let tail = ease_in_out((flight - 0.4) / 0.6);
    (tail, head)
}

/// The color of a pulse at progress `p`: 0 is the button's color, 1 the
/// satellite's. It turns on the way.
#[must_use]
pub fn hue_shift(p: f64) -> f64 {
    ease_in_out(p / TRAVEL_SHARE)
}

/// The landing of a pulse at progress `p` of the pulse, 0 to 1: the radius
/// of the ring as a share of the orb's radius, the ring's opacity, and the
/// glow of the glass. Nothing shows before the pulse arrives.
#[must_use]
pub fn landing(p: f64) -> (f64, f64, f64) {
    let p = p.clamp(0.0, 1.0);
    if p <= TRAVEL_SHARE {
        return (MARK_SHARE, 0.0, 0.0);
    }
    let land = (p - TRAVEL_SHARE) / (1.0 - TRAVEL_SHARE);
    (
        (1.0 - MARK_SHARE).mul_add(ease_out(land), MARK_SHARE),
        (1.0 - land).powf(1.5),
        0.7 * (PI * land).sin(),
    )
}

/// The breath of the tint at progress `p` of a beat: the share of the
/// button's tint alpha. It rests a little below the button's tint and
/// about doubles as the pulse lands.
#[must_use]
pub fn breath(p: f64) -> f64 {
    1.2f64.mul_add(landing(p).2 / 0.7, 0.8)
}

/// A faint pulse at progress `p`: the lit part of its path and its opacity.
/// It fades before it reaches the satellite.
#[must_use]
pub fn murmur(p: f64) -> (f64, f64, f64) {
    let p = p.clamp(0.0, 1.0);
    let head = 0.75 * ease_out(p);
    let tail = 0.75 * ease_out((p - 0.25).max(0.0) / 0.75);
    (tail, head, 0.5 * (PI * p).sin())
}

/// A bloom at progress `p`, 0 to 1: the radius of its ring as a share of
/// the orb's radius, the ring's opacity, and the opacity of the note's
/// color in the glass and on the mark.
#[must_use]
pub fn bloom(p: f64) -> (f64, f64, f64) {
    let p = p.clamp(0.0, 1.0);
    let wave = (PI * p).sin();
    (
        (1.0 - MARK_SHARE).mul_add(ease_out(p), MARK_SHARE),
        0.9 * (1.0 - p).powf(1.2),
        0.85 * wave,
    )
}

/// A settle at progress `p`, 0 to 1: the opacity of the gray tint.
#[must_use]
pub fn settle(p: f64) -> f64 {
    0.55 * (PI * p.clamp(0.0, 1.0)).sin()
}

/// `count` samples of `curve` from progress 0 to 1, for keyframes.
#[must_use]
pub fn samples<T>(count: usize, curve: impl Fn(f64) -> T) -> Vec<T> {
    let last = count.max(2) - 1;
    (0..=last)
        .map(|index| {
            let share = f64::from(u32::try_from(index).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(last).unwrap_or(u32::MAX));
            curve(share)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(steps: &[Happening]) -> (Activity, Vec<Change>) {
        let mut activity = Activity::default();
        let changes = steps.iter().map(|h| activity.on(h)).collect();
        (activity, changes)
    }

    #[test]
    fn listening_holds_the_satellite_and_shows_words() {
        let (_, changes) = run(&[
            Happening::Heard,
            Happening::ListeningStarted,
            Happening::Heard,
            Happening::Committed,
            Happening::ListeningStopped,
            Happening::Heard,
        ]);
        assert!(changes[0].cues.is_empty(), "no ripple before listening");
        assert!(changes[1].scene.held, "held while listening");
        assert_eq!(changes[2].cues, [Cue::Ripple], "words ripple");
        assert_eq!(changes[3].cues, [Cue::Spark], "a turn flies");
        assert!(!changes[4].scene.held, "free after the stop");
        assert!(changes[5].cues.is_empty(), "late words show nothing");
    }

    #[test]
    fn a_batch_keeps_the_satellite_until_it_ends() {
        let (activity, changes) = run(&[
            Happening::ListeningStarted,
            Happening::Committed,
            Happening::ListeningStopped,
            Happening::BatchSent,
            Happening::Committed,
            Happening::BatchWrote {
                notes: vec!["01A".to_owned()],
            },
        ]);
        assert!(!changes[2].scene.held, "nothing to wait for yet");
        let busy = changes[3].scene;
        assert!(busy.held && busy.mood == Mood::Busy, "the agent thinks");
        assert_eq!(changes[4].cues, [Cue::Spark], "a late turn still flies");
        assert_eq!(
            changes[5].cues,
            [Cue::Bloom {
                notes: vec!["01A".to_owned()]
            }],
            "notes bloom"
        );
        assert_eq!(activity.scene(), Scene::default(), "back at rest");
    }

    #[test]
    fn nothing_settles_and_a_failure_shows_until_a_batch_succeeds() {
        let (_, changes) = run(&[
            Happening::BatchSent,
            Happening::BatchNothing,
            Happening::BatchSent,
            Happening::BatchFailed,
            Happening::AgentPaused,
            Happening::BatchSent,
            Happening::BatchNothing,
        ]);
        assert_eq!(changes[1].cues, [Cue::Settle], "checked, nothing to keep");
        assert!(changes[3].scene.trouble, "amber after a failure");
        assert!(changes[4].scene.trouble, "amber in a pause");
        assert!(changes[5].scene.trouble, "amber stays while it tries");
        assert!(!changes[6].scene.trouble, "gone after a success");
    }

    #[test]
    fn turning_the_agent_off_clears_its_signals() {
        let (activity, _) = run(&[
            Happening::BatchSent,
            Happening::BatchFailed,
            Happening::AgentOff,
        ]);
        assert_eq!(activity.scene(), Scene::default());
    }

    #[test]
    fn words_ripple_at_most_ten_times_a_second() {
        let mut gate = Coalescer::default();
        let admitted = (0..100).filter(|n| gate.admit(n * 10)).count();
        assert_eq!(admitted, 10, "one second of partials every 10 ms");
        assert!(gate.admit(5), "a clock that goes back opens the gate");
    }

    #[test]
    fn a_pulse_leaves_the_button_and_lands_in_the_satellite() {
        assert_eq!(travel(0.0), (0.0, 0.0), "it starts at the button");
        let (tail, head) = travel(TRAVEL_SHARE / 2.0);
        assert!(head > tail && head < 1.0, "it is a line on the way");
        let arrived = travel(TRAVEL_SHARE);
        assert!(
            (arrived.0 - 1.0).abs() < 1e-9 && (arrived.1 - 1.0).abs() < 1e-9,
            "the satellite draws it in"
        );
        assert!(hue_shift(0.0).abs() < 1e-9 && (hue_shift(TRAVEL_SHARE) - 1.0).abs() < 1e-9);
        assert_eq!(
            landing(0.3),
            (MARK_SHARE, 0.0, 0.0),
            "no ring before it lands"
        );
        let (ring, alpha, glow) = landing(0.75);
        assert!(ring > MARK_SHARE && alpha > 0.0 && glow > 0.0, "it lands");
        let (edge, faded, dark) = landing(1.0);
        assert!(
            (edge - 1.0).abs() < 1e-9 && faded.abs() < 1e-9 && dark.abs() < 1e-9,
            "and fades at the edge"
        );
        assert!((breath(0.0) - 0.8).abs() < 1e-9 && breath(0.775) > 1.9);
    }

    #[test]
    fn a_faint_pulse_fades_on_the_way() {
        let (_, head, alpha) = murmur(1.0);
        assert!(head < 1.0 && alpha.abs() < 1e-9);
        assert!(murmur(0.5).2 > 0.4);
    }

    #[test]
    fn the_beat_follows_the_button_and_quickens_when_busy() {
        assert!((beat_seconds(1.8, Mood::Calm) - 1.8).abs() < 1e-9);
        assert!(
            (beat_seconds(6.0, Mood::Calm) - 2.0).abs() < 1e-9,
            "3 beats a loop"
        );
        assert!((beat_seconds(1.8, Mood::Busy) - 0.9).abs() < 1e-9);
        assert!((beat_seconds(1.2, Mood::Busy) - MIN_BEAT_SECONDS).abs() < 1e-9);
        assert!((beat_seconds(f64::NAN, Mood::Calm) - MAX_BEAT_SECONDS).abs() < 1e-9);
    }

    #[test]
    fn a_bloom_and_a_settle_go_back() {
        assert!(bloom(0.0).2.abs() < 1e-9 && bloom(1.0).2.abs() < 1e-9);
        assert!(bloom(1.0).1.abs() < 1e-9, "the ring fades");
        assert!(settle(0.0).abs() < 1e-9 && settle(1.0).abs() < 1e-9);
    }

    #[test]
    fn samples_cover_both_ends() {
        assert_eq!(samples(3, |p| p), [0.0, 0.5, 1.0]);
        assert_eq!(samples(1, |p| p), [0.0, 1.0], "at least the two ends");
    }
}
