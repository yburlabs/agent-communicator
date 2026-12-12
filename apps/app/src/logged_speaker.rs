//! The speaker of the dev app: it logs what it says and each stop, in `voice.log`.

use std::sync::Arc;

use speech_out_contract::{Speaker, SpeechError, SpeechHandler};

struct LoggedSpeaker(Arc<dyn Speaker>);

/// The speaker with its log, for the dev app.
pub(crate) fn logged(real: Arc<dyn Speaker>) -> Arc<dyn Speaker> {
    Arc::new(LoggedSpeaker(real))
}

impl Speaker for LoggedSpeaker {
    fn speak(&self, text: &str, language: &str, events: SpeechHandler) -> Result<(), SpeechError> {
        crate::voice_log::trace(&format!("speaker says ({language}): {text}"));
        self.0.speak(
            text,
            language,
            Box::new(move |event| {
                crate::voice_log::trace(&format!("speaker event {event:?}"));
                events(event);
            }),
        )
    }

    fn stop(&self) {
        crate::voice_log::trace("speaker stop");
        self.0.stop();
    }

    fn available(&self) -> bool {
        self.0.available()
    }
}
