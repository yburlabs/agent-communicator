//! The switches of the add-ons (`features` module) in the app: the gates that
//! hide a function.

use std::path::PathBuf;
use std::sync::Arc;

use features::Flags;
use features_adapters::FileFeatures;
use features_contract::{Feature, Features};
use speech_out_adapters::EngineSwitch;
use speech_out_contract::{Speaker, SpeechError, SpeechHandler};

/// A speaker that reads only while the feature «Voice» is on. Its play
/// buttons hide when it is off, and nothing fails.
pub(crate) struct GatedSpeaker {
    inner: Arc<dyn Speaker>,
    features: Arc<dyn Features>,
}

impl GatedSpeaker {
    pub(crate) fn wrap(inner: Arc<dyn Speaker>, features: &Arc<dyn Features>) -> Arc<dyn Speaker> {
        Arc::new(Self {
            inner,
            features: Arc::clone(features),
        })
    }
}

impl Speaker for GatedSpeaker {
    fn speak(&self, text: &str, language: &str, events: SpeechHandler) -> Result<(), SpeechError> {
        if !self.available() {
            return Err(SpeechError::NotAvailable);
        }
        self.inner.speak(text, language, events)
    }

    fn stop(&self) {
        self.inner.stop();
    }

    fn available(&self) -> bool {
        self.features.is_on(Feature::Voice) && self.inner.available()
    }
}

/// The switches of the data folder. Every add-on is off until the user turns
/// it on. The voice follows the file `tts-voice`, so an edit of it counts.
pub(crate) fn open(data_dir: Option<&PathBuf>, switch: Option<&EngineSwitch>) -> Arc<dyn Features> {
    // Without a data folder the switches live in memory only.
    let features: Arc<dyn Features> = match data_dir {
        Some(dir) => Arc::new(FileFeatures::open(dir.join("features"))),
        None => Arc::new(Flags::default()),
    };
    if let Some(switch) = switch {
        crate::voice_menu::features_follow(features.as_ref(), &switch.preferences());
    }
    features
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Voice;

    impl Speaker for Voice {
        fn speak(&self, _: &str, _: &str, _: SpeechHandler) -> Result<(), SpeechError> {
            Ok(())
        }

        fn stop(&self) {}
    }

    fn flags() -> Arc<dyn Features> {
        Arc::new(Flags::default())
    }

    #[test]
    fn the_speaker_is_unavailable_until_a_voice_is_picked_and_then_speaks_at_once() {
        let features = flags();
        let speaker = GatedSpeaker::wrap(Arc::new(Voice), &features);
        assert!(!speaker.available());
        assert_eq!(
            speaker.speak("x", "ru", Box::new(|_| {})),
            Err(SpeechError::NotAvailable)
        );
        features.set(Feature::Voice, true).unwrap();
        assert!(speaker.available());
        speaker.speak("x", "ru", Box::new(|_| {})).unwrap();
    }
}
