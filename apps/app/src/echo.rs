//! The self-echo guard: while the app speaks, the microphone hears its own voice.
//!
//! Apple's voice processing (echo cancellation) is not an option. We measured
//! it on 2026-12-10: it cut off the mic input of another process, which never
//! recovered (Apple forum thread 751100), and it used about 40 times the CPU.
//!
//! [`EchoSpeaker`] wraps the speaker and tells [`Echo`] when the speech plays.
//! The voice input drops each turn of an input channel that overlaps that time.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use speech_out_contract::{Speaker, SpeechError, SpeechEvent, SpeechHandler};

/// A speech that sends no end event is not echo for longer than this.
const LONGEST_SPEECH: Duration = Duration::from_secs(180);

/// Tells if the app's own speech plays now.
#[derive(Debug, Default)]
pub(crate) struct Echo {
    playing: AtomicBool,
    since: Mutex<Option<Instant>>,
}

impl Echo {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn set(&self, playing: bool) {
        *self.since.lock().unwrap_or_else(PoisonError::into_inner) = playing.then(Instant::now);
        self.playing.store(playing, Ordering::Release);
    }

    /// True while the speaker plays. It is a flag, so the audio thread reads it at no cost.
    pub(crate) fn playing(&self) -> bool {
        self.playing.load(Ordering::Acquire)
            && self
                .since
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some_and(|since| since.elapsed() < LONGEST_SPEECH)
    }
}

/// A speaker that tells an [`Echo`] when it plays.
pub(crate) struct EchoSpeaker {
    inner: Arc<dyn Speaker>,
    echo: Arc<Echo>,
}

impl EchoSpeaker {
    pub(crate) fn wrap(inner: Arc<dyn Speaker>, echo: &Arc<Echo>) -> Arc<dyn Speaker> {
        Arc::new(Self {
            inner,
            echo: Arc::clone(echo),
        })
    }
}

impl Speaker for EchoSpeaker {
    fn speak(&self, text: &str, language: &str, events: SpeechHandler) -> Result<(), SpeechError> {
        // The sound can start before the first event, so the flag goes up first.
        self.echo.set(true);
        let echo = Arc::clone(&self.echo);
        let started = self.inner.speak(
            text,
            language,
            Box::new(move |event| {
                if matches!(event, SpeechEvent::Finished | SpeechEvent::Failed(_)) {
                    echo.set(false);
                }
                events(event);
            }),
        );
        if started.is_err() {
            self.echo.set(false);
        }
        started
    }

    fn stop(&self) {
        self.inner.stop();
        self.echo.set(false);
    }

    fn available(&self) -> bool {
        self.inner.available()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays nothing and keeps the handler, so the test sends the events.
    struct Stub(Mutex<Option<SpeechHandler>>);

    impl Speaker for Stub {
        fn speak(&self, _: &str, _: &str, events: SpeechHandler) -> Result<(), SpeechError> {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(events);
            Ok(())
        }

        fn stop(&self) {}
    }

    #[test]
    fn the_flag_follows_the_speech() {
        let echo = Echo::new();
        let stub = Arc::new(Stub(Mutex::new(None)));
        let inner: Arc<dyn Speaker> = Arc::<Stub>::clone(&stub);
        let speaker = EchoSpeaker::wrap(inner, &echo);
        assert!(!echo.playing(), "quiet at first");
        speaker.speak("hi", "en", Box::new(|_| {})).unwrap();
        assert!(echo.playing(), "up before the first event");
        let handler = stub.0.lock().unwrap().take().unwrap();
        handler(SpeechEvent::Started);
        assert!(echo.playing(), "still playing");
        handler(SpeechEvent::Finished);
        assert!(!echo.playing(), "down at the end");
        speaker.speak("again", "en", Box::new(|_| {})).unwrap();
        speaker.stop();
        assert!(!echo.playing(), "down after a stop");
    }

    #[test]
    fn a_failed_start_does_not_leave_the_flag_up() {
        struct Broken;
        impl Speaker for Broken {
            fn speak(&self, _: &str, _: &str, _: SpeechHandler) -> Result<(), SpeechError> {
                Err(SpeechError::NotAvailable)
            }

            fn stop(&self) {}
        }
        let echo = Echo::new();
        let speaker = EchoSpeaker::wrap(Arc::new(Broken), &echo);
        assert!(
            speaker.speak("hi", "en", Box::new(|_| {})).is_err(),
            "fails"
        );
        assert!(!echo.playing(), "quiet");
    }
}
