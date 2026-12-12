//! The speaker that picks an engine at each speech: a system voice or Piper.
//!
//! The choice of the user is read at each speech, so a change in the menu
//! works at once. The speakers behind it are the same objects for the whole run.

use std::sync::{Arc, Mutex, PoisonError};

use speech_out::{
    Engine, ExtraVoice, Plan, Preferences, ReadLanguage, SystemVoice, decide, language_base,
};
use speech_out_contract::{Speaker, SpeechError, SpeechHandler};

use crate::apple::AppleSpeaker;
use crate::extra::ExtraSpeaker;
use crate::speaker::{Done, WarmState};

/// Where the choice of the user is kept.
pub trait ChoiceStore: Send + Sync {
    /// The saved preferences. They are the defaults if nothing is saved.
    fn load(&self) -> Preferences;

    /// Save `preferences`.
    ///
    /// # Errors
    ///
    /// Returns a text if they cannot be saved.
    fn save(&self, preferences: &Preferences) -> Result<(), String>;
}

/// Gets one line for each speech.
type Logger = Box<dyn Fn(&str) + Send + Sync>;

/// Picks the engine for each speech from the choice, the language and the voices.
pub struct EngineSwitch {
    apple: Option<Arc<AppleSpeaker>>,
    piper: Option<Arc<dyn Speaker>>,
    /// The languages that Piper speaks.
    piper_languages: Vec<String>,
    /// Engines that download their voices.
    extras: Vec<Arc<dyn ExtraSpeaker>>,
    /// The language of the sample that plays next: it ignores a forced language, once.
    preview: Mutex<Option<String>>,
    store: Arc<dyn ChoiceStore>,
    /// The engine that speaks now, so `stop` reaches it.
    active: Mutex<Option<Engine>>,
    /// Tells which engine reads each speech, for a log.
    log: Option<Logger>,
}

impl std::fmt::Debug for EngineSwitch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EngineSwitch")
    }
}

impl EngineSwitch {
    /// A switch over the system voices (`apple`) and Piper (`piper`, with the
    /// language codes that its voices speak). Either can be missing.
    #[must_use]
    pub fn new(
        apple: Option<Arc<AppleSpeaker>>,
        piper: Option<(Arc<dyn Speaker>, Vec<String>)>,
        store: Arc<dyn ChoiceStore>,
    ) -> Self {
        let (piper, piper_languages) = match piper {
            Some((speaker, languages)) => (Some(speaker), languages),
            None => (None, Vec::new()),
        };
        Self {
            apple,
            piper,
            piper_languages,
            extras: Vec::new(),
            preview: Mutex::new(None),
            store,
            active: Mutex::new(None),
            log: None,
        }
    }

    /// Add engines that download their voices.
    #[must_use]
    pub fn with_extras(mut self, extras: Vec<Arc<dyn ExtraSpeaker>>) -> Self {
        self.extras = extras;
        self
    }

    /// The voices of the extra engines that can read now.
    #[must_use]
    pub fn extra_voices(&self) -> Vec<ExtraVoice> {
        self.extras
            .iter()
            .flat_map(|extra| extra.voices())
            .collect()
    }

    /// Call `log` with a line for each speech: the language and the engine.
    #[must_use]
    pub fn with_log(mut self, log: Logger) -> Self {
        self.log = Some(log);
        self
    }

    /// The system voices that are installed now.
    #[must_use]
    pub fn system_voices(&self) -> Vec<SystemVoice> {
        self.apple.as_ref().map_or_default(|apple| apple.voices())
    }

    /// Whether Piper is there to choose.
    #[must_use]
    pub const fn has_piper(&self) -> bool {
        self.piper.is_some()
    }

    /// The saved preferences.
    #[must_use]
    pub fn preferences(&self) -> Preferences {
        self.store.load()
    }

    /// Save new preferences. The next speech uses them.
    ///
    /// # Errors
    ///
    /// Returns a text if they cannot be saved.
    pub fn set_preferences(&self, preferences: &Preferences) -> Result<(), String> {
        self.store.save(preferences)
    }

    /// Whether Piper has a voice for `language`.
    #[must_use]
    pub fn piper_speaks(&self, language: &str) -> bool {
        self.piper.is_some() && self.piper_languages.contains(&language_base(language))
    }

    /// The next speech reads in `language`, even if the user forced another
    /// one. A sample of a voice uses it, so the user hears the voice they pick.
    pub fn read_next_in(&self, language: &str) {
        *self.preview.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(language_base(language));
    }

    /// How a text in `language` is read now.
    #[must_use]
    pub fn plan_for(&self, language: &str) -> Option<Plan> {
        let mut prefs = self.store.load();
        let once = self
            .preview
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let language = once.map_or_else(
            || language.to_owned(),
            |forced| {
                prefs.language = ReadLanguage::Auto;
                forced
            },
        );
        let piper = if self.piper.is_some() {
            self.piper_languages.as_slice()
        } else {
            &[]
        };
        decide(
            &prefs,
            &language,
            &self.system_voices(),
            piper,
            &self.extra_voices(),
        )
    }

    /// Start the worker of the chosen downloaded voice, so the first speech does
    /// not wait for the model. It warms one engine, the first that a language
    /// (`ru`, then `en`) picks. An engine that the choice does not name stays cold.
    pub fn warm(&self) {
        let prefs = self.store.load();
        for code in ["ru", "en"] {
            let planned = decide(
                &prefs,
                code,
                &self.system_voices(),
                &[],
                &self.extra_voices(),
            );
            if let Some(Plan {
                language,
                engine: Engine::Extra { engine, voice },
            }) = planned
            {
                if let Some(extra) = self.extras.iter().find(|e| e.engine() == engine) {
                    extra.warm(&voice, &language);
                }
                return;
            }
        }
    }

    /// How ready a downloaded voice is. A voice of macOS needs no warm-up.
    #[must_use]
    pub fn extra_warm_state(&self, engine: &str, voice: &str, language: &str) -> WarmState {
        self.extras
            .iter()
            .find(|extra| extra.engine() == engine)
            .map_or(WarmState::Ready, |extra| extra.warm_state(voice, language))
    }

    /// Load a downloaded voice now. `done` runs on another thread when it is
    /// ready (`true`) or cannot load (`false`). It loads only this voice.
    pub fn warm_extra(&self, engine: &str, voice: &str, language: &str, done: Done) {
        match self.extras.iter().find(|extra| extra.engine() == engine) {
            Some(extra) => extra.warm_then(voice, language, Some(done)),
            None => done(false),
        }
    }

    fn set_active(&self, engine: Option<Engine>) {
        *self.active.lock().unwrap_or_else(PoisonError::into_inner) = engine;
    }
}

impl Speaker for EngineSwitch {
    fn speak(&self, text: &str, language: &str, events: SpeechHandler) -> Result<(), SpeechError> {
        // One voice at a time: the earlier speech stops, whatever engine it used.
        self.stop();
        let Plan { language, engine } = self.plan_for(language).ok_or(SpeechError::NotAvailable)?;
        if let Some(log) = &self.log {
            log(&format!("speech engine for {language}: {engine:?}"));
        }
        match (&engine, &self.apple, &self.piper) {
            (Engine::System(id), Some(apple), _) => {
                apple.speak_with(id, text, events)?;
            }
            (Engine::Piper, _, Some(piper)) => piper.speak(text, &language, events)?,
            (Engine::Extra { engine, voice }, _, _) => {
                let extra = self
                    .extras
                    .iter()
                    .find(|extra| extra.engine() == engine)
                    .ok_or(SpeechError::NotAvailable)?;
                extra.speak(voice, text, &language, events)?;
            }
            _ => return Err(SpeechError::NotAvailable),
        }
        self.set_active(Some(engine));
        Ok(())
    }

    fn stop(&self) {
        let engine = self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        match engine {
            Some(Engine::System(_)) => {
                if let Some(apple) = &self.apple {
                    apple.stop();
                }
            }
            Some(Engine::Piper) => {
                if let Some(piper) = &self.piper {
                    piper.stop();
                }
            }
            Some(Engine::Extra { engine, .. }) => {
                for extra in self.extras.iter().filter(|extra| extra.engine() == engine) {
                    extra.stop();
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use speech_out::Choice;

    use super::*;

    struct Memory(Mutex<Preferences>);

    impl ChoiceStore for Memory {
        fn load(&self) -> Preferences {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }

        fn save(&self, preferences: &Preferences) -> Result<(), String> {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) = preferences.clone();
            Ok(())
        }
    }

    #[derive(Default)]
    struct Counting {
        spoken: AtomicUsize,
        stopped: AtomicUsize,
        last_language: Mutex<String>,
    }

    impl Speaker for Counting {
        fn speak(&self, _: &str, language: &str, _: SpeechHandler) -> Result<(), SpeechError> {
            self.spoken.fetch_add(1, Ordering::SeqCst);
            *self
                .last_language
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = language.to_owned();
            Ok(())
        }

        fn stop(&self) {
            self.stopped.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// The best voice for both languages: the old default.
    fn auto() -> Preferences {
        Preferences::default()
            .with_choice("ru", Choice::Auto)
            .with_choice("en", Choice::Auto)
    }

    fn switch(prefs: Preferences, piper: &Arc<Counting>) -> EngineSwitch {
        let speaker: Arc<dyn Speaker> = Arc::<Counting>::clone(piper);
        EngineSwitch::new(
            None,
            Some((speaker, vec!["ru".to_owned(), "en".to_owned()])),
            Arc::new(Memory(Mutex::new(prefs))),
        )
    }

    #[test]
    fn without_a_system_voice_piper_speaks() {
        let piper = Arc::new(Counting::default());
        let switch = switch(auto(), &piper);
        assert_eq!(
            switch.plan_for("ru-RU").map(|p| p.engine),
            Some(Engine::Piper)
        );
        switch.speak("Привет.", "ru", Box::new(|_| {})).unwrap();
        assert_eq!(piper.spoken.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_language_that_no_engine_speaks_is_not_available() {
        let piper = Arc::new(Counting::default());
        let switch = switch(auto(), &piper);
        assert_eq!(
            switch.speak("Hallo.", "de", Box::new(|_| {})),
            Err(SpeechError::NotAvailable)
        );
        assert_eq!(piper.spoken.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_forced_language_changes_the_language_that_piper_gets() {
        let piper = Arc::new(Counting::default());
        let prefs = Preferences {
            language: ReadLanguage::Ru,
            ..auto()
        };
        let switch = switch(prefs, &piper);
        switch.speak("Hello.", "en", Box::new(|_| {})).unwrap();
        assert_eq!(*piper.last_language.lock().unwrap(), "ru");
    }

    #[test]
    fn a_sample_ignores_the_forced_language_once() {
        let piper = Arc::new(Counting::default());
        let prefs = Preferences {
            language: ReadLanguage::Ru,
            ..auto()
        };
        let switch = switch(prefs, &piper);
        switch.read_next_in("en");
        switch.speak("Hello.", "en", Box::new(|_| {})).unwrap();
        assert_eq!(*piper.last_language.lock().unwrap(), "en", "the sample");
        switch.speak("Hello.", "en", Box::new(|_| {})).unwrap();
        assert_eq!(
            *piper.last_language.lock().unwrap(),
            "ru",
            "the next speech is forced again"
        );
    }

    #[test]
    fn a_new_choice_works_at_the_next_speech_and_stop_reaches_the_active_engine() {
        let piper = Arc::new(Counting::default());
        let switch = switch(
            Preferences::default().with_choice("ru", Choice::Piper),
            &piper,
        );
        switch.speak("Привет.", "ru", Box::new(|_| {})).unwrap();
        let gone = Preferences::default().with_choice("ru", Choice::System("gone".to_owned()));
        switch.set_preferences(&gone).unwrap();
        assert_eq!(switch.preferences(), gone);
        // The chosen voice is not installed, so Piper still reads.
        assert_eq!(switch.plan_for("ru").map(|p| p.engine), Some(Engine::Piper));
        switch.stop();
        assert_eq!(piper.stopped.load(Ordering::SeqCst), 1);
        switch.stop();
        assert_eq!(
            piper.stopped.load(Ordering::SeqCst),
            1,
            "nothing active, nothing to stop"
        );
    }

    #[test]
    fn a_second_speech_stops_the_first() {
        let piper = Arc::new(Counting::default());
        let switch = switch(auto(), &piper);
        switch.speak("Раз.", "ru", Box::new(|_| {})).unwrap();
        switch.speak("Два.", "ru", Box::new(|_| {})).unwrap();
        assert_eq!(piper.stopped.load(Ordering::SeqCst), 1);
        assert_eq!(piper.spoken.load(Ordering::SeqCst), 2);
    }

    #[derive(Default)]
    struct Fake {
        warmed: Mutex<Vec<(String, String)>>,
    }

    impl ExtraSpeaker for Fake {
        fn engine(&self) -> &'static str {
            "fake"
        }

        fn voices(&self) -> Vec<ExtraVoice> {
            ["ru", "en"]
                .iter()
                .map(|language| ExtraVoice {
                    engine: "fake".to_owned(),
                    voice: "v".to_owned(),
                    language: (*language).to_owned(),
                })
                .collect()
        }

        fn speak(&self, _: &str, _: &str, _: &str, _: SpeechHandler) -> Result<(), SpeechError> {
            Ok(())
        }

        fn warm_then(&self, voice: &str, language: &str, done: Option<Done>) {
            self.warmed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((voice.to_owned(), language.to_owned()));
            if let Some(done) = done {
                done(true);
            }
        }

        fn warm_state(&self, voice: &str, _: &str) -> WarmState {
            let warmed = self.warmed.lock().unwrap_or_else(PoisonError::into_inner);
            if warmed.iter().any(|(v, _)| v == voice) {
                WarmState::Ready
            } else {
                WarmState::Cold
            }
        }

        fn stop(&self) {}

        fn release(&self) {}
    }

    #[test]
    fn warm_loads_only_the_downloaded_voice_that_the_choice_names() {
        let fake = Arc::new(Fake::default());
        let extras: Vec<Arc<dyn ExtraSpeaker>> = vec![Arc::<Fake>::clone(&fake)];
        let chosen = Preferences {
            ru: Choice::Extra {
                engine: "fake".to_owned(),
                voice: "v".to_owned(),
            },
            ..auto()
        };
        let piper = Arc::new(Counting::default());
        switch(chosen, &piper).with_extras(extras.clone()).warm();
        assert_eq!(
            *fake.warmed.lock().unwrap(),
            vec![("v".to_owned(), "ru".to_owned())]
        );
        // Auto picks no downloaded voice, so nothing loads.
        let idle = Arc::new(Fake::default());
        let none: Vec<Arc<dyn ExtraSpeaker>> = vec![Arc::<Fake>::clone(&idle)];
        switch(auto(), &piper).with_extras(none).warm();
        assert!(idle.warmed.lock().unwrap().is_empty());
    }

    #[test]
    fn a_voice_is_cold_until_it_warms_and_a_system_voice_is_always_ready() {
        let fake = Arc::new(Fake::default());
        let extras: Vec<Arc<dyn ExtraSpeaker>> = vec![Arc::<Fake>::clone(&fake)];
        let piper = Arc::new(Counting::default());
        let switch = switch(auto(), &piper).with_extras(extras);
        assert_eq!(switch.extra_warm_state("fake", "v", "ru"), WarmState::Cold);
        let told = Arc::new(Mutex::new(None));
        let sink = Arc::clone(&told);
        switch.warm_extra(
            "fake",
            "v",
            "ru",
            Box::new(move |ok| *sink.lock().unwrap() = Some(ok)),
        );
        assert_eq!(*told.lock().unwrap(), Some(true));
        assert_eq!(switch.extra_warm_state("fake", "v", "ru"), WarmState::Ready);
        assert_eq!(
            switch.extra_warm_state("other", "v", "ru"),
            WarmState::Ready
        );
        let missing = Arc::new(Mutex::new(None));
        let absent = Arc::clone(&missing);
        switch.warm_extra(
            "nope",
            "v",
            "ru",
            Box::new(move |ok| *absent.lock().unwrap() = Some(ok)),
        );
        assert_eq!(*missing.lock().unwrap(), Some(false), "no such engine");
    }
}
