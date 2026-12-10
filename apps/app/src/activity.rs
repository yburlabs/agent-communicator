//! What the app does, for the satellite: the voice input and the note taker
//! tell the relay, and the relay tells the feed once the feed exists.
//!
//! The recognizer gives partial words many times a second on each channel,
//! so the relay lets at most 10 of them through each second.

use std::sync::{Arc, Mutex, PoisonError};

use button_look_contract::ButtonLook;
use notes_feed::Coalescer;
use notes_feed_contract::{ActivitySink, Happening, MoonFigure};

/// Forwards each happening to the feed's sink, after the feed is built.
#[derive(Default)]
pub(crate) struct Relay {
    sink: Mutex<Option<Arc<dyn ActivitySink>>>,
    heard: Mutex<Coalescer>,
    now_ms: Option<fn() -> i64>,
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

    /// From now on, each happening goes to `sink`.
    pub(crate) fn connect(&self, sink: Arc<dyn ActivitySink>) {
        *self.sink.lock().unwrap_or_else(PoisonError::into_inner) = Some(sink);
    }
}

impl ActivitySink for Relay {
    fn tell(&self, happening: Happening) {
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
        let sink = self
            .sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(sink) = sink {
            sink.tell(happening);
        }
    }
}

/// The moon of the button's `look`, for the satellite.
pub(crate) fn moon_figure(look: &ButtonLook) -> MoonFigure {
    let moon = button_look::moon(look);
    MoonFigure {
        calm: moon.calm,
        calm_drift: moon.calm_drift,
        busy: moon.busy,
        busy_drift: moon.busy_drift,
        bloom: moon.bloom,
        line: (moon.line.r, moon.line.g, moon.line.b),
        line_width: button_look::MOON_LINE,
    }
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
    fn the_relay_waits_for_the_feed_and_thins_out_partials() {
        let relay = Relay {
            now_ms: Some(|| 1_000),
            ..Relay::default()
        };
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
            [Happening::Heard, Happening::Committed],
            "nothing before the feed, one partial at one time"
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
