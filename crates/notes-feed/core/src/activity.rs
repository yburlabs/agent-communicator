//! What the satellite shows of the app's own work, with no text.
//!
//! The satellite speaks one language: pulses that the button's figure
//! sheds. The figure throbs, and a glowing packet peels off its line, in
//! the glow of the figure. The packet runs out to the edge of the glass,
//! flashes as it crosses it, and flies free to the satellite, swelling and
//! dimming, with a short fading tail. No path stays on screen. It enters
//! the satellite: a ring opens around the mark and the glass glows.
//!
//! 1. The beat: while the satellite shows, the figure sheds a pulse at the
//!    tempo of the button's own loop, and the satellite's tint breathes
//!    with it. While the agent works the beat is twice as fast.
//! 2. Recognition: new words shed small, frequent pulses. A turn that goes
//!    to the journal sheds one big pulse, with a strong throb.
//! 3. The agent finished: notes shed a pulse in the color of the first
//!    note's kind, which blooms in the satellite. Nothing to keep grays the
//!    mark for a moment, and a dim amber dot stays after a failure or a
//!    limit pause until a batch succeeds.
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
/// The share of a pulse at which the figure's throb peaks and the packet
/// has peeled off its line.
pub const SHED_SHARE: f64 = 0.12;
/// The share of a pulse at which the packet crosses the edge of the glass.
pub const CROSS_SHARE: f64 = 0.26;
/// The share of a pulse at which the throb has settled again.
pub const THROB_END_SHARE: f64 = 0.34;
/// The share of a pulse at which the packet enters the satellite; the
/// landing takes the rest.
pub const TRAVEL_SHARE: f64 = 0.55;
/// The seconds of an edge flash, as a share of a pulse.
const FLASH_SHARE: f64 = 0.14;
/// The lag of each grain of the tail behind the one before, as a share of
/// a pulse: close grains read as one fine line of light.
pub const TAIL_LAG: f64 = 0.006;
/// The grains of a packet's tail: a long, soft comet's tail.
pub const TAIL_DOTS: usize = 14;
/// How much each grain of the tail keeps of the light of the one before.
const TAIL_FADE: f64 = 0.84;
/// How much each grain of the tail keeps of the size of the one before.
pub const TAIL_TAPER: f64 = 0.93;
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

/// One kind of pulse that the figure sheds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emit {
    /// New words: a small, quick pulse with a light throb.
    Heard,
    /// The beat of the satellite.
    Beat,
    /// A turn: one big pulse with a strong throb.
    Turn,
    /// Notes landed: a pulse in the note's color that blooms.
    Note,
}

impl Emit {
    /// The seconds from the shed to the end of the landing. A beat takes
    /// the beat's length.
    #[must_use]
    pub const fn seconds(self, beat: f64) -> f64 {
        match self {
            Self::Heard => 0.7,
            Self::Beat => beat,
            Self::Turn => 1.0,
            Self::Note => 1.3,
        }
    }

    /// The diameter of the packet's core, in points: a fine point of
    /// light, not a blob.
    #[must_use]
    pub const fn size_pt(self) -> f64 {
        match self {
            Self::Heard => 2.2,
            Self::Beat => 3.0,
            Self::Turn => 3.8,
            Self::Note => 3.6,
        }
    }

    /// The brightness of the packet, 0 to 1.
    #[must_use]
    pub const fn brightness(self) -> f64 {
        match self {
            Self::Heard => 0.9,
            Self::Beat | Self::Turn | Self::Note => 1.0,
        }
    }

    /// How hard the figure throbs as it sheds the packet, 0 to 1.
    #[must_use]
    pub const fn throb(self) -> f64 {
        match self {
            Self::Heard => 0.25,
            Self::Beat => 0.5,
            Self::Turn => 1.0,
            Self::Note => 0.8,
        }
    }

    /// Tells if the packet opens a ring in the satellite as it enters. A
    /// small pulse only makes the glass glow a little.
    #[must_use]
    pub const fn rings(self) -> bool {
        !matches!(self, Self::Heard)
    }
}

/// A motion that plays once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cue {
    /// New words: the figure sheds a small pulse.
    Ripple,
    /// A turn: the figure throbs and sheds one big pulse.
    Spark,
    /// Notes landed: the figure sheds a pulse in the color of the first
    /// note, and it blooms in the satellite.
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

/// The throb of the figure at progress `p` of a pulse, 0 to 1: it swells
/// fast to [`SHED_SHARE`] as the packet peels off, and settles by
/// [`THROB_END_SHARE`].
#[must_use]
pub fn throb(p: f64) -> f64 {
    if p <= SHED_SHARE {
        ease_out(p / SHED_SHARE)
    } else {
        1.0 - ease_in_out((p - SHED_SHARE) / (THROB_END_SHARE - SHED_SHARE))
    }
}

/// Where a packet is and how it shows, at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Packet {
    /// The way it has come: 0 is the edge of the figure, 1 the edge of the
    /// glass, 2 the edge of the satellite's mark.
    pub reach: f64,
    /// Its size, as a share of the packet's diameter.
    pub size: f64,
    /// Its opacity, 0 to 1.
    pub alpha: f64,
}

/// The packet at progress `p` of a pulse.
///
/// It grows out of the figure's line, runs out to the glass faster and
/// faster, then flies free and pulses twice on the way: it swells and
/// dims. It shrinks into the satellite at [`TRAVEL_SHARE`], and is gone
/// after it.
#[must_use]
pub fn packet(p: f64) -> Packet {
    if p <= 0.0 || p >= TRAVEL_SHARE {
        return Packet {
            reach: if p <= 0.0 { 0.0 } else { 2.0 },
            size: 0.0,
            alpha: 0.0,
        };
    }
    if p <= SHED_SHARE {
        let grow = ease_out(p / SHED_SHARE);
        return Packet {
            reach: 0.0,
            size: 0.7f64.mul_add(grow, 0.3),
            alpha: grow,
        };
    }
    if p <= CROSS_SHARE {
        let out = (p - SHED_SHARE) / (CROSS_SHARE - SHED_SHARE);
        return Packet {
            reach: out * out,
            size: 1.0,
            alpha: 1.0,
        };
    }
    let flight = (p - CROSS_SHARE) / (TRAVEL_SHARE - CROSS_SHARE);
    // Leave the glass at the speed of the run out, then ease into the orb.
    let reach = 1.0 + flight.mul_add(2.0 - flight, 0.0).clamp(0.0, 1.0);
    let wave = (2.0 * PI * 2.0 * flight).sin();
    let absorb = ((flight - 0.8) / 0.2).clamp(0.0, 1.0);
    Packet {
        reach,
        size: 0.22f64.mul_add(wave, 1.0) * 0.65f64.mul_add(-absorb, 1.0),
        alpha: 0.2f64.mul_add(wave, 0.8) * (1.0 - absorb),
    }
}

/// The dot `index` of a packet's tail at progress `p`, 0 the nearest. It
/// follows the packet a little later, smaller and fainter, and shows only
/// once the packet runs.
#[must_use]
pub fn tail(p: f64, index: usize) -> Packet {
    let behind = f64::from(u32::try_from(index + 1).unwrap_or(1));
    let dot = packet(TAIL_LAG.mul_add(-behind, p));
    let fade = TAIL_FADE.powf(behind);
    let runs = if dot.reach > 0.0 { 1.0 } else { 0.0 };
    Packet {
        reach: dot.reach,
        size: dot.size * TAIL_TAPER.powf(behind),
        alpha: dot.alpha * fade * runs,
    }
}

/// The flash on the edge of the glass at progress `p` of a pulse, as the
/// packet crosses it: the radius of its ring as a share of its widest, and
/// its opacity.
#[must_use]
pub fn edge_flash(p: f64) -> (f64, f64) {
    let at = (p - CROSS_SHARE) / FLASH_SHARE;
    if !(0.0..=1.0).contains(&at) {
        return (0.0, 0.0);
    }
    (
        0.8f64.mul_add(ease_out(at), 0.2),
        0.9 * (1.0 - at).powf(1.5),
    )
}

/// The color of a packet that has come `reach`: 0 is the button's color, 1
/// the satellite's. It turns on the free flight.
#[must_use]
pub fn hue_shift(reach: f64) -> f64 {
    ease_in_out(reach - 1.0)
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

/// A note's pulse at progress `p`, 0 to 1: nothing before the packet
/// enters the satellite, then the [`bloom`].
#[must_use]
pub fn bloom_pulse(p: f64) -> (f64, f64, f64) {
    if p <= TRAVEL_SHARE {
        (MARK_SHARE, 0.0, 0.0)
    } else {
        bloom((p - TRAVEL_SHARE) / (1.0 - TRAVEL_SHARE))
    }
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
    fn the_figure_throbs_as_it_sheds() {
        assert!(throb(0.0).abs() < 1e-9, "it starts at rest");
        assert!(
            (throb(SHED_SHARE) - 1.0).abs() < 1e-9,
            "it peaks at the shed"
        );
        assert!(throb(THROB_END_SHARE).abs() < 1e-9 && throb(0.8).abs() < 1e-9);
        let peel = packet(SHED_SHARE / 2.0);
        assert!(
            peel.reach.abs() < 1e-9 && peel.size > 0.3 && peel.alpha > 0.5,
            "the packet grows on the figure's line"
        );
    }

    #[test]
    fn a_packet_crosses_the_glass_and_enters_the_satellite() {
        let reaches: Vec<f64> = samples(64, |p| packet(p * TRAVEL_SHARE * 0.999).reach);
        assert!(
            reaches.windows(2).all(|pair| pair[1] >= pair[0] - 1e-9),
            "it never goes back"
        );
        assert!(
            (packet(CROSS_SHARE).reach - 1.0).abs() < 1e-9,
            "the glass edge"
        );
        let before = packet(TRAVEL_SHARE - 0.01);
        assert!(before.reach > 1.95 && before.alpha < 0.3, "it shrinks in");
        assert!(packet(TRAVEL_SHARE).alpha.abs() < 1e-9, "and is gone");
        let flight: Vec<f64> = samples(32, |f| {
            packet((TRAVEL_SHARE - CROSS_SHARE).mul_add(f * 0.75, CROSS_SHARE)).size
        });
        let (low, high) = flight
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), &s| (lo.min(s), hi.max(s)));
        assert!(high - low > 0.3, "it swells and dims on the way");
        assert!(
            edge_flash(CROSS_SHARE - 0.01).1.abs() < 1e-9,
            "no flash inside"
        );
        assert!(
            edge_flash(CROSS_SHARE + 0.02).1 > 0.5,
            "a flash at the edge"
        );
        assert!(hue_shift(1.0).abs() < 1e-9 && (hue_shift(2.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_tail_follows_smaller_and_fainter() {
        let p = 0.4;
        let (head, near, far) = (packet(p), tail(p, 0), tail(p, TAIL_DOTS - 1));
        assert!(near.reach < head.reach && far.reach < near.reach);
        assert!(near.alpha < head.alpha && far.alpha < near.alpha);
        assert!(
            tail(SHED_SHARE / 2.0, 0).alpha.abs() < 1e-9,
            "no tail on the line"
        );
    }

    #[test]
    fn a_pulse_lands_and_the_tint_breathes() {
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
        assert!(bloom_pulse(0.3).2.abs() < 1e-9 && bloom_pulse(0.8).2 > 0.3);
    }

    #[test]
    fn each_kind_sheds_its_own_pulse() {
        assert!(Emit::Heard.size_pt() < Emit::Beat.size_pt());
        assert!(Emit::Beat.size_pt() < Emit::Turn.size_pt());
        assert!(Emit::Heard.throb() < Emit::Beat.throb() && Emit::Turn.throb() >= 1.0);
        assert!(!Emit::Heard.rings() && Emit::Turn.rings());
        assert!((Emit::Beat.seconds(1.8) - 1.8).abs() < 1e-9);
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
