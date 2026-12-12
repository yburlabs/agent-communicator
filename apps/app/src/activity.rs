//! What the app does, for the satellite: the voice input and the note taker
//! tell the relay, and the relay tells the feed once the feed exists.
//!
//! The recognizer gives partial words many times a second on each channel,
//! so the relay lets at most 10 of them through each second.
//!
//! The app can start to listen before the feed exists. The relay keeps the
//! happenings that change the scene until then, so the satellite starts in
//! the right state. It drops the motions: they are late by then.

use std::sync::{Arc, Mutex, PoisonError};

use button_look_contract::{ButtonLook, Throb};
use notes_feed::Coalescer;
use notes_feed_contract::{ActivitySink, Happening, SatelliteLook, Shed};

/// The most happenings that the relay keeps before the feed exists.
const EARLY_KEPT: usize = 8;

/// What runs when the user starts to listen.
pub(crate) type OnListening = Box<dyn Fn() + Send + Sync>;

/// Forwards each happening to the feed's sink, after the feed is built.
#[derive(Default)]
pub(crate) struct Relay {
    sink: Mutex<Option<Arc<dyn ActivitySink>>>,
    /// What changed the scene before the feed existed.
    early: Mutex<Vec<Happening>>,
    heard: Mutex<Coalescer>,
    now_ms: Option<fn() -> i64>,
    on_listening: Mutex<Option<OnListening>>,
}

impl std::fmt::Debug for Relay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Relay")
    }
}

fn clock_ms() -> i64 {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

impl Relay {
    /// A relay with no feed yet.
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            now_ms: Some(clock_ms),
            ..Self::default()
        })
    }

    /// Run `hook` each time the user starts to listen. It must not block.
    pub(crate) fn on_listening(&self, hook: OnListening) {
        *self
            .on_listening
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(hook);
    }

    /// From now on, each happening goes to `sink`.
    pub(crate) fn connect(&self, sink: Arc<dyn ActivitySink>) {
        let mut slot = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
        let early = std::mem::take(&mut *self.early.lock().unwrap_or_else(PoisonError::into_inner));
        for happening in early {
            sink.tell(happening);
        }
        *slot = Some(sink);
    }
}

impl ActivitySink for Relay {
    fn tell(&self, happening: Happening) {
        if happening == Happening::ListeningStarted {
            let hook = self
                .on_listening
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(hook) = hook.as_ref() {
                hook();
            }
        }
        if happening == Happening::Heard {
            let now = self.now_ms.map_or(0, |now| now());
            let open = self
                .heard
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .admit(now);
            if !open {
                return;
            }
        }
        let slot = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(sink) = slot.as_ref() {
            sink.tell(happening);
        } else if !matches!(happening, Happening::Heard | Happening::Committed) {
            let mut early = self.early.lock().unwrap_or_else(PoisonError::into_inner);
            early.push(happening);
            // Only the last few can matter: each one sets the whole state.
            if early.len() > EARLY_KEPT {
                early.remove(0);
            }
        }
    }
}

/// What the satellite takes from the button's `look`.
pub(crate) fn satellite_look(look: &ButtonLook) -> SatelliteLook {
    let satellite = button_look::satellite(look);
    SatelliteLook {
        colors: satellite.colors.iter().map(|&color| rgb(color)).collect(),
        pulse_colors: satellite
            .pulse_colors
            .iter()
            .map(|&color| rgb(color))
            .collect(),
        angle_deg: satellite.angle_deg,
        tint_alpha: satellite.tint_alpha,
        line: rgb(satellite.line),
        shadow: (
            rgb(satellite.shadow.0),
            satellite.shadow.1,
            satellite.shadow.2,
        ),
        loop_seconds: satellite.loop_seconds,
        planet: satellite.planet,
        planet_line_width: satellite.planet_line_width,
        figure_reach: satellite.figure_reach,
        edge: button_look::edge_frames(),
        edge_seconds: button_look::EDGE_SECONDS,
    }
}

/// The button's throb for a `shed` that the satellite asks for.
pub(crate) const fn throb(shed: Shed) -> Throb {
    match shed {
        Shed::Beat {
            begin,
            every,
            rise,
            fall,
            strength,
        } => Throb::Repeat {
            begin,
            every,
            rise,
            fall,
            strength,
        },
        Shed::Once {
            begin,
            rise,
            fall,
            strength,
        } => Throb::Once {
            begin,
            rise,
            fall,
            strength,
        },
        Shed::Stop => Throb::Stop,
    }
}

/// The parts of `color`, from 0 to 1.
const fn rgb(color: button_look_contract::Srgb) -> (f64, f64, f64) {
    (color.r, color.g, color.b)
}

/// A short name of `happening` for the dev log: it never holds the words.
pub(crate) fn name(happening: &Happening) -> String {
    if let Happening::BatchWrote { notes } = happening {
        format!("BatchWrote({})", notes.len())
    } else {
        format!("{happening:?}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Heard(Mutex<Vec<Happening>>);

    impl ActivitySink for Heard {
        fn tell(&self, happening: Happening) {
            self.0.lock().unwrap().push(happening);
        }
    }

    #[test]
    fn the_relay_keeps_the_state_for_the_feed_and_thins_out_partials() {
        let relay = Relay {
            now_ms: Some(|| 1_000),
            ..Relay::default()
        };
        relay.tell(Happening::ListeningStarted);
        relay.tell(Happening::Committed);
        let heard = Arc::new(Heard::default());
        let sink: Arc<dyn ActivitySink> = Arc::<Heard>::clone(&heard);
        relay.connect(sink);
        for _ in 0..5 {
            relay.tell(Happening::Heard);
        }
        relay.tell(Happening::Committed);
        assert_eq!(
            *heard.0.lock().unwrap(),
            [
                Happening::ListeningStarted,
                Happening::Heard,
                Happening::Committed
            ],
            "the state from before the feed, then one partial at one time"
        );
    }

    #[test]
    fn the_log_name_holds_no_note_ids() {
        let name = name(&Happening::BatchWrote {
            notes: vec!["01SECRET".to_owned()],
        });
        assert_eq!(name, "BatchWrote(1)");
    }
}
