//! The menu «Голос озвучки»: which voice reads aloud.
//!
//! The rules are in `speech-out` core. This file only turns them into menu
//! lines, keeps the choice in the file `tts-voice` and speaks a short sample
//! when the user picks a voice.

use std::path::PathBuf;
use std::sync::Arc;

use button_look_adapters::appkit::{ChoiceConfirm, ChoiceEntry, ChoiceMenu};
use features_contract::{Feature, Features};
use model_registry_contract::InstallState;
use speech_out::{Choice, Preferences, Quality, ReadLanguage, SystemVoice};
use speech_out_adapters::{ChoiceStore, EngineSwitch, WarmState};
use speech_out_contract::Speaker;

use crate::speech::{Downloaded, Downloads};

/// The pane of System Settings where the user downloads voices. If macOS does
/// not know the anchor, it opens the Accessibility pane.
const SETTINGS_URL: &str =
    "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?SpokenContent";

/// The languages of the menu, with the title of each group.
const LANGUAGES: [(&str, &str); 2] = [("ru", "Русский"), ("en", "English")];

/// The line that the user hears when they pick a voice.
fn sample(language: &str) -> &'static str {
    if language == "en" {
        "Hello! This is how this voice sounds."
    } else {
        "Здравствуйте! Так звучит этот голос."
    }
}

/// Keeps the preferences in one file of the data folder.
#[derive(Debug)]
pub(crate) struct FileChoice {
    file: PathBuf,
}

impl FileChoice {
    pub(crate) const fn new(file: PathBuf) -> Self {
        Self { file }
    }
}

impl ChoiceStore for FileChoice {
    fn load(&self) -> Preferences {
        // No file: a new install, with no voice.
        std::fs::read_to_string(&self.file)
            .map_or_else(|_| Preferences::default(), |t| Preferences::parse(&t))
    }

    fn save(&self, preferences: &Preferences) -> Result<(), String> {
        std::fs::write(&self.file, preferences.to_text())
            .map_err(|error| format!("{}: {error}", self.file.display()))
    }
}

const fn tag(quality: Quality) -> &'static str {
    match quality {
        Quality::Premium => "Premium",
        Quality::Enhanced => "Enhanced",
        Quality::Standard => "Compact",
    }
}

fn by_quality(a: &SystemVoice, b: &SystemVoice) -> std::cmp::Ordering {
    b.quality.cmp(&a.quality).then_with(|| a.name.cmp(&b.name))
}

const fn megabytes(bytes: u64) -> u64 {
    bytes.div_ceil(1_000_000)
}

/// The lines for the voices of one downloaded engine in the group of `code`:
/// the voices if they are on this Mac, else the state of the download.
fn download_lines(
    engine: &Downloaded,
    downloads: &Downloads,
    switch: &EngineSwitch,
    code: &str,
    choice: &Choice,
) -> Vec<ChoiceEntry> {
    let item = |action: &str, title: String| ChoiceEntry::Item {
        id: format!("pack:{action}:{}", engine.id),
        title,
        checked: false,
        enabled: true,
    };
    let title = engine.entry.title.as_str();
    match downloads.store.state(&engine.entry.id) {
        InstallState::Ready => {
            let mut lines: Vec<ChoiceEntry> = engine
                .entry
                .variants
                .iter()
                .filter(|variant| variant.language.is_empty() || variant.language == code)
                .map(|variant| {
                    let (voice, name) = (&variant.id, &variant.title);
                    let own = Choice::Extra {
                        engine: engine.id.clone(),
                        voice: voice.clone(),
                    };
                    // A voice that the worker loads is gray until it can speak.
                    let warming =
                        switch.extra_warm_state(&engine.id, voice, code) == WarmState::Warming;
                    ChoiceEntry::Item {
                        id: format!("voice:{code}:{}", own.to_line()),
                        title: if warming {
                            format!("{title}: {name} (готовится…)")
                        } else {
                            format!("{title}: {name}")
                        },
                        checked: *choice == own,
                        enabled: !warming,
                    }
                })
                .collect();
            lines.push(item("delete", format!("Удалить голоса {title}…")));
            lines
        }
        InstallState::Absent => vec![item(
            "get",
            format!(
                "Скачать голоса {title} ({} МБ)…",
                megabytes(engine.entry.size())
            ),
        )],
        InstallState::Downloading { done, total } => vec![item(
            "cancel",
            format!(
                "{title}: загрузка {} %. Отменить",
                done.saturating_mul(100) / total.max(1)
            ),
        )],
        InstallState::Unpacking => vec![ChoiceEntry::Heading(format!(
            "{title}: проверка и распаковка…"
        ))],
        InstallState::Failed(reason) => vec![item(
            "get",
            format!("{title}: не скачалось ({reason}). Повторить"),
        )],
    }
}

/// The lines of the menu now. The list of voices is read again each time.
pub(crate) fn entries(switch: &EngineSwitch, downloads: Option<&Downloads>) -> Vec<ChoiceEntry> {
    let voices = switch.system_voices();
    let prefs = switch.preferences();
    let mut lines = vec![ChoiceEntry::Heading("Язык озвучки".to_owned())];
    for (language, title) in [
        (ReadLanguage::Auto, "Авто: язык заметки"),
        (ReadLanguage::Ru, "Русский"),
        (ReadLanguage::En, "English"),
    ] {
        lines.push(ChoiceEntry::Item {
            id: format!("lang:{}", language.word()),
            title: title.to_owned(),
            checked: prefs.language == language,
            enabled: true,
        });
    }
    for (code, title) in LANGUAGES {
        // A chosen voice that was removed counts as «Автоматически».
        let choice = match prefs.choice_for(code) {
            Choice::System(id) if !voices.iter().any(|v| v.id == id && v.language == code) => {
                Choice::Auto
            }
            Choice::Extra { engine, voice }
                if !switch
                    .extra_voices()
                    .iter()
                    .any(|v| v.engine == engine && v.voice == voice && v.language == code) =>
            {
                Choice::Auto
            }
            saved @ (Choice::Off
            | Choice::Auto
            | Choice::Piper
            | Choice::System(_)
            | Choice::Extra { .. }) => saved,
        };
        let item = |line: String, text: String, checked: bool| ChoiceEntry::Item {
            id: format!("voice:{code}:{line}"),
            title: text,
            checked,
            enabled: true,
        };
        lines.push(ChoiceEntry::Separator);
        lines.push(ChoiceEntry::Heading(format!("Голос: {title}")));
        lines.push(item(
            Choice::Off.to_line(),
            "Выключен".to_owned(),
            choice == Choice::Off,
        ));
        lines.push(item(
            Choice::Auto.to_line(),
            "Автоматически: лучший голос".to_owned(),
            choice == Choice::Auto,
        ));
        let mut group: Vec<&SystemVoice> = voices.iter().filter(|v| v.language == code).collect();
        group.sort_by(|a, b| by_quality(a, b));
        for voice in group {
            let own = Choice::System(voice.id.clone());
            lines.push(item(
                own.to_line(),
                format!("{} ({})", voice.name, tag(voice.quality)),
                choice == own,
            ));
        }
        for engine in downloads.iter().flat_map(|d| &d.engines) {
            if engine.entry.languages.iter().any(|l| l == code)
                && let Some(downloads) = downloads
            {
                lines.extend(download_lines(engine, downloads, switch, code, &choice));
            }
        }
    }
    lines.push(ChoiceEntry::Separator);
    lines.push(ChoiceEntry::Item {
        id: "download".to_owned(),
        title: "Скачать голоса…".to_owned(),
        checked: false,
        enabled: true,
    });
    lines
}

/// What a menu line stands for.
#[derive(Debug, PartialEq, Eq)]
enum Picked {
    Language(ReadLanguage),
    Voice {
        language: &'static str,
        choice: Choice,
    },
    Download,
    /// Get, cancel or delete the downloaded voices of an engine.
    Pack {
        action: PackAction,
        engine: String,
    },
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum PackAction {
    Get,
    Cancel,
    Delete,
}

fn parse_id(id: &str) -> Option<Picked> {
    if id == "download" {
        return Some(Picked::Download);
    }
    if let Some((action, engine)) = id
        .strip_prefix("pack:")
        .and_then(|rest| rest.split_once(':'))
    {
        let action = match action {
            "get" => PackAction::Get,
            "cancel" => PackAction::Cancel,
            "delete" => PackAction::Delete,
            _ => return None,
        };
        return Some(Picked::Pack {
            action,
            engine: engine.to_owned(),
        });
    }
    if let Some(word) = id.strip_prefix("lang:") {
        return match word {
            "auto" => Some(Picked::Language(ReadLanguage::Auto)),
            "ru" => Some(Picked::Language(ReadLanguage::Ru)),
            "en" => Some(Picked::Language(ReadLanguage::En)),
            _ => None,
        };
    }
    let (code, line) = id.strip_prefix("voice:")?.split_once(':')?;
    let language = LANGUAGES.iter().map(|(c, _)| *c).find(|c| *c == code)?;
    Some(Picked::Voice {
        language,
        choice: Choice::parse(line),
    })
}

/// The alert to show before a line runs. A download and a delete ask first.
fn confirm(id: &str, downloads: Option<&Downloads>) -> Option<ChoiceConfirm> {
    let Picked::Pack { action, engine } = parse_id(id)? else {
        return None;
    };
    let engine = downloads?.engine(&engine)?;
    let size = megabytes(engine.entry.size());
    let title = engine.entry.title.as_str();
    match action {
        PackAction::Get => Some(ChoiceConfirm {
            text: format!(
                "Скачать голоса {title}? Скачивание идёт из интернета и весит {size} МБ. {} \
                 Лицензия: {}.",
                if engine.entry.notice.is_empty() {
                    "Файлы займут столько же места на диске."
                } else {
                    engine.entry.notice.as_str()
                },
                engine.entry.license
            ),
            agree: "Скачать".to_owned(),
            cancel: "Отмена".to_owned(),
        }),
        PackAction::Delete => Some(ChoiceConfirm {
            text: format!("Удалить голоса {title}? Они освободят {size} МБ."),
            agree: "Удалить".to_owned(),
            cancel: "Отмена".to_owned(),
        }),
        PackAction::Cancel => None,
    }
}

/// Run a pack action. A delete lets go of the worker first, so no file is open.
fn run_pack(action: PackAction, engine: &str, downloads: Option<&Downloads>) {
    let Some(downloads) = downloads else { return };
    let Some(engine) = downloads.engine(engine) else {
        return;
    };
    let result = match action {
        PackAction::Get => downloads.store.install(&engine.entry.id),
        PackAction::Cancel => {
            downloads.store.cancel(&engine.entry.id);
            Ok(())
        }
        PackAction::Delete => {
            engine.speaker.release();
            downloads.store.remove(&engine.entry.id)
        }
    };
    if let Err(error) = result {
        crate::looks::log(&format!("{} voices: {error}", engine.id));
    }
}

/// Save the pick and speak the sample with it, or open the settings.
fn pick(
    id: &str,
    switch: &Arc<EngineSwitch>,
    speaker: &Arc<dyn Speaker>,
    features: &dyn Features,
    downloads: Option<&Downloads>,
    open_settings: &dyn Fn(&str) -> Result<(), String>,
) {
    let Some(picked) = parse_id(id) else {
        crate::looks::log(&format!("voice menu: unknown line {id}"));
        return;
    };
    let (prefs, language) = match picked {
        Picked::Pack { action, engine } => {
            run_pack(action, &engine, downloads);
            return;
        }
        Picked::Download => {
            if let Err(error) = open_settings(SETTINGS_URL) {
                crate::looks::log(&format!("voice settings: {error}"));
            }
            return;
        }
        Picked::Language(language) => {
            let prefs = Preferences {
                language,
                ..switch.preferences()
            };
            // The sample is in the language that the user just picked, or Russian for «Авто».
            let sample_in = if language == ReadLanguage::En {
                "en"
            } else {
                "ru"
            };
            (prefs, sample_in)
        }
        Picked::Voice { language, choice } => {
            if let Choice::Extra { engine, voice } = &choice {
                match switch.extra_warm_state(engine, voice, language) {
                    // The line is gray, so a click here is a late one: do nothing.
                    WarmState::Warming => return,
                    // Load this voice only. The sample plays when it is ready.
                    WarmState::Cold => {
                        warm_then_sample(&choice, language, switch, speaker, features);
                        return;
                    }
                    WarmState::Ready => {}
                }
            }
            (switch.preferences().with_choice(language, choice), language)
        }
    };
    if !save(switch, features, &prefs) {
        return;
    }
    // No voice, no sample.
    if !prefs.is_off() {
        say_sample(language, switch.as_ref(), speaker.as_ref());
    }
}

/// Save the preferences, and turn the feature «Voice» on if a voice is picked
/// and off if none is. The play buttons and the sample follow at once.
pub(crate) fn save(switch: &EngineSwitch, features: &dyn Features, prefs: &Preferences) -> bool {
    features_follow(features, prefs);
    if let Err(error) = switch.set_preferences(prefs) {
        crate::looks::log(&format!("voice choice: {error}"));
        return false;
    }
    true
}

/// Set the feature «Voice» to match the preferences.
pub(crate) fn features_follow(features: &dyn Features, prefs: &Preferences) {
    if let Err(error) = features.set(Feature::Voice, !prefs.is_off()) {
        crate::looks::log(&format!("features: {error}"));
    }
}

fn say_sample(language: &str, switch: &EngineSwitch, speaker: &dyn Speaker) {
    switch.read_next_in(language);
    if let Err(error) = speaker.speak(sample(language), language, Box::new(|_event| {})) {
        crate::looks::log(&format!("voice sample: {error}"));
    }
}

/// Save the pick, load its voice and speak the sample when the voice is ready.
/// The menu shows the line gray in the meantime.
fn warm_then_sample(
    choice: &Choice,
    language: &'static str,
    switch: &Arc<EngineSwitch>,
    speaker: &Arc<dyn Speaker>,
    features: &dyn Features,
) {
    let Choice::Extra { engine, voice } = choice else {
        return;
    };
    let prefs = switch.preferences().with_choice(language, choice.clone());
    if !save(switch, features, &prefs) {
        return;
    }
    let (switch_now, speaker_now, picked) =
        (Arc::clone(switch), Arc::clone(speaker), choice.clone());
    switch.warm_extra(
        engine,
        voice,
        language,
        Box::new(move |loaded| {
            if !loaded {
                crate::looks::log(&format!("voice {picked:?} did not load"));
            } else if switch_now.preferences().choice_for(language) == picked {
                // The user may have picked another voice while this one loaded.
                say_sample(language, &switch_now, speaker_now.as_ref());
            }
        }),
    );
}

fn open_in_settings(url: &str) -> Result<(), String> {
    std::process::Command::new("/usr/bin/open")
        .arg(url)
        .spawn()
        .map(drop)
        .map_err(|error| error.to_string())
}

/// The submenu «Голос озвучки». `speaker` is the one that the feed and the
/// commands use, so a sample goes through the echo guard too.
pub(crate) fn menu(
    switch: Arc<EngineSwitch>,
    speaker: Arc<dyn Speaker>,
    features: Arc<dyn Features>,
    downloads: Option<&Downloads>,
) -> ChoiceMenu {
    features_follow(features.as_ref(), &switch.preferences());
    let listed = Arc::clone(&switch);
    let (shown, run, asked) = (downloads.cloned(), downloads.cloned(), downloads.cloned());
    ChoiceMenu {
        title: "Голос озвучки".to_owned(),
        entries: Box::new(move || entries(&listed, shown.as_ref())),
        confirm: Box::new(move |id| confirm(id, asked.as_ref())),
        choose: Box::new(move |id| {
            pick(
                id,
                &switch,
                &speaker,
                features.as_ref(),
                run.as_ref(),
                &open_in_settings,
            );
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use speech_out_contract::{SpeechError, SpeechHandler};

    use super::*;

    fn features() -> features::Flags {
        features::Flags::default()
    }

    #[test]
    fn menu_ids_parse() {
        assert_eq!(parse_id("download"), Some(Picked::Download));
        assert_eq!(
            parse_id("lang:en"),
            Some(Picked::Language(ReadLanguage::En))
        );
        assert_eq!(parse_id("lang:xx"), None);
        assert_eq!(
            parse_id("voice:ru:piper"),
            Some(Picked::Voice {
                language: "ru",
                choice: Choice::Piper
            })
        );
        assert_eq!(
            parse_id("voice:en:system:com.apple.voice.compact.en-US.Samantha"),
            Some(Picked::Voice {
                language: "en",
                choice: Choice::System("com.apple.voice.compact.en-US.Samantha".to_owned()),
            })
        );
        assert_eq!(
            parse_id("voice:de:piper"),
            None,
            "a language the menu does not list"
        );
        assert_eq!(
            parse_id("voice:ru:vosk:female_0"),
            Some(Picked::Voice {
                language: "ru",
                choice: Choice::Extra {
                    engine: "vosk".to_owned(),
                    voice: "female_0".to_owned()
                }
            })
        );
        assert_eq!(
            parse_id("pack:get:qwen"),
            Some(Picked::Pack {
                action: PackAction::Get,
                engine: "qwen".to_owned()
            })
        );
        assert_eq!(parse_id("pack:burn:vosk"), None);
        assert_eq!(parse_id("what"), None);
    }

    #[test]
    fn without_downloads_no_line_asks() {
        assert_eq!(confirm("pack:get:vosk", None), None);
        assert_eq!(confirm("voice:ru:piper", None), None);
    }

    #[test]
    fn the_preferences_are_kept_in_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileChoice::new(dir.path().join("tts-voice"));
        assert_eq!(store.load(), Preferences::default(), "no file");
        let prefs = Preferences {
            language: ReadLanguage::En,
            ru: Choice::Piper,
            en: Choice::System("com.apple.voice.premium.en-GB.Daniel".to_owned()),
        };
        store.save(&prefs).unwrap();
        assert_eq!(store.load(), prefs);
    }

    struct Quiet(Mutex<Vec<(String, String)>>);

    impl Speaker for Quiet {
        fn speak(&self, text: &str, language: &str, _: SpeechHandler) -> Result<(), SpeechError> {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((text.to_owned(), language.to_owned()));
            Ok(())
        }

        fn stop(&self) {}
    }

    fn switch_in(dir: &std::path::Path) -> Arc<EngineSwitch> {
        Arc::new(EngineSwitch::new(
            None,
            None,
            Arc::new(FileChoice::new(dir.join("tts-voice"))),
        ))
    }

    fn quiet() -> (Arc<Quiet>, Arc<dyn Speaker>) {
        let quiet = Arc::new(Quiet(Mutex::new(Vec::new())));
        let speaker: Arc<dyn Speaker> = Arc::<Quiet>::clone(&quiet);
        (quiet, speaker)
    }

    #[test]
    fn a_voice_pick_is_saved_for_its_language_and_spoken_once() {
        let dir = tempfile::tempdir().unwrap();
        let switch = switch_in(dir.path());
        let (quiet, speaker) = quiet();
        pick(
            "voice:en:piper",
            &switch,
            &speaker,
            &features(),
            None,
            &|_| Ok(()),
        );
        let prefs = switch.preferences();
        assert_eq!(prefs.en, Choice::Piper);
        assert_eq!(prefs.ru, Choice::Off, "the other language is untouched");
        let said = quiet.0.lock().unwrap();
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].1, "en");
    }

    #[test]
    fn a_new_install_has_no_voice_and_a_pick_turns_the_voice_on_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let switch = switch_in(dir.path());
        let (quiet, speaker) = quiet();
        let flags = features();
        assert!(switch.preferences().is_off());
        assert!(!flags.is_on(Feature::Voice));
        pick("voice:ru:piper", &switch, &speaker, &flags, None, &|_| {
            Ok(())
        });
        assert!(flags.is_on(Feature::Voice));
        assert_eq!(quiet.0.lock().unwrap().len(), 1, "the sample");
        pick("voice:ru:off", &switch, &speaker, &flags, None, &|_| Ok(()));
        assert!(!flags.is_on(Feature::Voice));
        assert_eq!(quiet.0.lock().unwrap().len(), 1, "no sample for no voice");
    }

    #[test]
    fn a_language_pick_keeps_the_voices() {
        let dir = tempfile::tempdir().unwrap();
        let switch = switch_in(dir.path());
        let (quiet, speaker) = quiet();
        pick(
            "voice:ru:piper",
            &switch,
            &speaker,
            &features(),
            None,
            &|_| Ok(()),
        );
        pick("lang:en", &switch, &speaker, &features(), None, &|_| Ok(()));
        let prefs = switch.preferences();
        assert_eq!(prefs.language, ReadLanguage::En);
        assert_eq!(prefs.ru, Choice::Piper);
        assert_eq!(
            quiet.0.lock().unwrap().last().map(|s| s.1.clone()),
            Some("en".to_owned())
        );
    }

    #[test]
    fn download_opens_the_settings_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let switch = switch_in(dir.path());
        let (quiet, speaker) = quiet();
        let opened = Mutex::new(Vec::new());
        pick("download", &switch, &speaker, &features(), None, &|url| {
            opened.lock().unwrap().push(url.to_owned());
            Ok(())
        });
        assert_eq!(*opened.lock().unwrap(), [SETTINGS_URL]);
        assert_eq!(switch.preferences(), Preferences::default());
        assert!(quiet.0.lock().unwrap().is_empty(), "no sample");
    }

    #[test]
    fn the_menu_with_no_voices_offers_the_languages_off_and_the_download() {
        let dir = tempfile::tempdir().unwrap();
        let lines = entries(&switch_in(dir.path()), None);
        let checked: Vec<_> = lines
            .iter()
            .filter_map(|l| match l {
                ChoiceEntry::Item {
                    id, checked: true, ..
                } => Some(id.as_str()),
                ChoiceEntry::Item { .. } | ChoiceEntry::Heading(_) | ChoiceEntry::Separator => None,
            })
            .collect();
        assert_eq!(checked, ["lang:auto", "voice:ru:off", "voice:en:off"]);
        assert!(matches!(lines.last(), Some(ChoiceEntry::Item { id, .. }) if id == "download"));
    }

    /// A downloaded engine that tells its state and loads at once.
    struct Loads {
        state: Mutex<WarmState>,
        warmed: Mutex<u32>,
    }

    impl speech_out_adapters::ExtraSpeaker for Loads {
        fn engine(&self) -> &'static str {
            "fake"
        }

        fn voices(&self) -> Vec<speech_out::ExtraVoice> {
            Vec::new()
        }

        fn speak(&self, _: &str, _: &str, _: &str, _: SpeechHandler) -> Result<(), SpeechError> {
            Ok(())
        }

        fn warm_then(&self, _: &str, _: &str, done: Option<speech_out_adapters::Done>) {
            *self.warmed.lock().unwrap() += 1;
            *self.state.lock().unwrap() = WarmState::Ready;
            if let Some(done) = done {
                done(true);
            }
        }

        fn warm_state(&self, _: &str, _: &str) -> WarmState {
            *self.state.lock().unwrap()
        }

        fn stop(&self) {}

        fn release(&self) {}
    }

    fn switch_with(dir: &std::path::Path, extra: &Arc<Loads>) -> Arc<EngineSwitch> {
        let extras: Vec<Arc<dyn speech_out_adapters::ExtraSpeaker>> =
            vec![Arc::<Loads>::clone(extra)];
        Arc::new(
            EngineSwitch::new(None, None, Arc::new(FileChoice::new(dir.join("tts-voice"))))
                .with_extras(extras),
        )
    }

    #[test]
    fn a_cold_voice_loads_first_and_its_sample_plays_when_it_is_ready() {
        let dir = tempfile::tempdir().unwrap();
        let extra = Arc::new(Loads {
            state: Mutex::new(WarmState::Cold),
            warmed: Mutex::new(0),
        });
        let switch = switch_with(dir.path(), &extra);
        let (quiet, speaker) = quiet();
        pick(
            "voice:ru:fake:v",
            &switch,
            &speaker,
            &features(),
            None,
            &|_| Ok(()),
        );
        assert_eq!(*extra.warmed.lock().unwrap(), 1);
        assert_eq!(quiet.0.lock().unwrap().len(), 1, "the sample played once");
        // Ready now: the next click only speaks.
        pick(
            "voice:ru:fake:v",
            &switch,
            &speaker,
            &features(),
            None,
            &|_| Ok(()),
        );
        assert_eq!(*extra.warmed.lock().unwrap(), 1, "no second load");
        assert_eq!(quiet.0.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_click_on_a_voice_that_loads_does_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let extra = Arc::new(Loads {
            state: Mutex::new(WarmState::Warming),
            warmed: Mutex::new(0),
        });
        let switch = switch_with(dir.path(), &extra);
        let (quiet, speaker) = quiet();
        pick(
            "voice:ru:fake:v",
            &switch,
            &speaker,
            &features(),
            None,
            &|_| Ok(()),
        );
        assert_eq!(*extra.warmed.lock().unwrap(), 0);
        assert!(quiet.0.lock().unwrap().is_empty());
        assert_eq!(switch.preferences(), Preferences::default());
    }
}
