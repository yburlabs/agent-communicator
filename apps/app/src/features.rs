//! The switches of the add-ons (`features` module) in the app: the gates that
//! hide a function and the menu items that turn it on.

use std::path::PathBuf;
use std::sync::Arc;

use button_look_adapters::appkit::ToggleMenu;
use features::Flags;
use features_adapters::FileFeatures;
use features_contract::{Feature, Features};
use speech_out_adapters::EngineSwitch;
use speech_out_contract::{Speaker, SpeechError, SpeechHandler};
use voice_commands_contract::Listener;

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

/// A listener that hears only while the feature «Commands» is on.
pub(crate) struct GatedListener {
    inner: Arc<dyn Listener>,
    features: Arc<dyn Features>,
}

impl GatedListener {
    pub(crate) fn wrap(
        inner: Arc<dyn Listener>,
        features: &Arc<dyn Features>,
    ) -> Arc<dyn Listener> {
        Arc::new(Self {
            inner,
            features: Arc::clone(features),
        })
    }

    fn on(&self) -> bool {
        self.features.is_on(Feature::Commands)
    }
}

impl Listener for GatedListener {
    fn partial(&self, channel: &str, text: &str, now_ms: i64) {
        if self.on() {
            self.inner.partial(channel, text, now_ms);
        }
    }

    fn turn(&self, channel: &str, text: &str, now_ms: i64) {
        if self.on() {
            self.inner.turn(channel, text, now_ms);
        }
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

/// The menu item «Голосовые команды».
pub(crate) fn commands_toggle(features: &Arc<dyn Features>) -> ToggleMenu {
    toggle(
        features,
        Feature::Commands,
        "Голосовые команды",
        "«Покажи погоду» и «стоп». Выключены, пока вы их не включите.",
    )
}

/// A menu item that turns `feature` on and off.
pub(crate) fn toggle(
    features: &Arc<dyn Features>,
    feature: Feature,
    title: &str,
    tooltip: &str,
) -> ToggleMenu {
    let (read, write) = (Arc::clone(features), Arc::clone(features));
    ToggleMenu {
        title: title.to_owned(),
        tooltip: tooltip.to_owned(),
        is_on: Box::new(move || read.is_on(feature)),
        set: Box::new(move |on| {
            if let Err(error) = write.set(feature, on) {
                crate::looks::log(&format!("features: {error}"));
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    struct Heard(Mutex<Vec<String>>);

    impl Listener for Heard {
        fn partial(&self, _: &str, text: &str, _: i64) {
            self.0.lock().unwrap().push(text.to_owned());
        }

        fn turn(&self, _: &str, text: &str, _: i64) {
            self.0.lock().unwrap().push(text.to_owned());
        }
    }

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
    fn the_commands_hear_nothing_until_the_user_turns_them_on() {
        let (features, heard) = (flags(), Arc::new(Heard(Mutex::default())));
        let inner: Arc<dyn Listener> = Arc::<Heard>::clone(&heard);
        let listener = GatedListener::wrap(inner, &features);
        listener.turn("input:mic", "стоп", 1);
        assert!(heard.0.lock().unwrap().is_empty());
        features.set(Feature::Commands, true).unwrap();
        listener.turn("input:mic", "стоп", 2);
        assert_eq!(heard.0.lock().unwrap().len(), 1);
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
