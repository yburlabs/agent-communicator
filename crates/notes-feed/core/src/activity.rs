//! What the satellite shows of the app's own work, with no text.
//!
//! Three signals stay apart:
//!
//! 1. Recognition: a faint ripple leaves the button's edge for each burst
//!    of new words, and a spark flies from the button to the satellite for
//!    each turn that goes to the journal. The satellite stays parked while
//!    the user listens, so the spark has a target.
//! 2. The agent works: the figure of the satellite turns busy, with more
//!    petals or loops, while a batch is in flight.
//! 3. The agent finished: the figure blooms when notes land, settles when
//!    there was nothing to keep, and a dim amber dot stays after a failure
//!    or a limit pause until a batch succeeds again.
//!
//! [`Activity`] turns each [`Happening`] into the standing [`Scene`] and
//! the one-shot [`Cue`]s. The curves below give every motion as a function
//! of its progress, so the adapter animates them and a snapshot draws any
//! frame of them.

use core::f64::consts::PI;

use notes_feed_contract::Happening;

/// The shortest gap between two ripples, in milliseconds: at most 10 a second.
pub const HEARD_GAP_MS: i64 = 100;
/// The seconds of one ripple.
pub const RIPPLE_SECONDS: f64 = 0.9;
/// How far a ripple grows past the button's edge, in points.
pub const RIPPLE_REACH: f64 = 10.0;
/// The seconds that a spark flies from the button to the satellite.
pub const SPARK_SECONDS: f64 = 0.55;
/// The seconds of a bloom.
pub const BLOOM_SECONDS: f64 = 0.9;
/// The seconds in which the figure settles.
pub const SETTLE_SECONDS: f64 = 0.7;
/// The seconds that the satellite stays after the last signal, so the
/// bloom or the settle plays before it fades.
pub const LINGER_SECONDS: f64 = 1.6;
/// The seconds of one calm drift there and back.
pub const CALM_DRIFT_SECONDS: f64 = 7.0;
/// The seconds of one busy drift there and back.
pub const BUSY_DRIFT_SECONDS: f64 = 2.4;

/// The standing figure of the satellite.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mood {
    /// At rest: the calm figure drifts slowly.
    #[default]
    Calm,
    /// The agent thinks: the busy figure drifts faster.
    Busy,
}

/// What the satellite shows until the next happening.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scene {
    /// The satellite shows by itself, parked: the user listens, or the
    /// agent works on what they said.
    pub held: bool,
    /// The figure.
    pub mood: Mood,
    /// A dim amber dot: the last batch failed, or a limit pauses the agent.
    pub trouble: bool,
}

/// A motion that plays once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cue {
    /// A ripple leaves the button's edge.
    Ripple,
    /// A spark flies from the button to the satellite.
    Spark,
    /// The figure blooms, and the count takes the color of the first note.
    Bloom {
        /// The ids of the notes that landed.
        notes: Vec<String>,
    },
    /// The figure settles, with a short gray tint: checked, nothing to keep.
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

/// A ripple at progress `p`, 0 to 1: how far it has grown past the edge,
/// in points, and its opacity.
#[must_use]
pub fn ripple(p: f64) -> (f64, f64) {
    let p = p.clamp(0.0, 1.0);
    (RIPPLE_REACH * ease_out(p), 0.32 * (1.0 - p).powf(1.5))
}

/// A spark at progress `p`, 0 to 1: the share of the way from the button
/// to the satellite, its opacity and its scale.
#[must_use]
pub fn spark(p: f64) -> (f64, f64, f64) {
    let p = p.clamp(0.0, 1.0);
    let opacity = if p < 0.15 {
        p / 0.15
    } else if p > 0.85 {
        (1.0 - p) / 0.15
    } else {
        1.0
    };
    (ease_in_out(p), opacity, 0.4f64.mul_add(-p, 1.0))
}

/// A bloom at progress `p`, 0 to 1: how far the figure has opened toward
/// the bloom shape, its scale and the opacity of the note's color.
#[must_use]
pub fn bloom(p: f64) -> (f64, f64, f64) {
    let wave = (PI * p.clamp(0.0, 1.0)).sin();
    (wave, 0.22f64.mul_add(wave, 1.0), 0.8 * wave)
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
    fn each_motion_starts_and_ends_quietly() {
        assert_eq!(ripple(0.0), (0.0, 0.32), "a ripple starts at the edge");
        assert!(ripple(1.0).1.abs() < 1e-9, "and fades out");
        assert!((ripple(1.0).0 - RIPPLE_REACH).abs() < 1e-9, "at its reach");
        let (start, end) = (spark(0.0), spark(1.0));
        assert!(
            start.0.abs() < 1e-9 && start.1.abs() < 1e-9,
            "a spark starts hidden at the button"
        );
        assert!(
            (end.0 - 1.0).abs() < 1e-9 && end.1.abs() < 1e-9,
            "and ends hidden at the satellite"
        );
        assert!(
            bloom(0.0).0.abs() < 1e-9 && bloom(1.0).0.abs() < 1e-9,
            "a bloom goes back"
        );
        assert!(
            (bloom(0.5).1 - 1.22).abs() < 1e-9,
            "it swells in the middle"
        );
        assert!(
            settle(0.0).abs() < 1e-9 && settle(1.0).abs() < 1e-9,
            "a settle goes back"
        );
    }

    #[test]
    fn samples_cover_both_ends() {
        assert_eq!(samples(3, |p| p), [0.0, 0.5, 1.0]);
        assert_eq!(samples(1, |p| p), [0.0, 1.0], "at least the two ends");
    }
}
