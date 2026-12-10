//! The menu «Голос озвучки»: which voice reads aloud.
//!
//! The rules are in `speech-out` core. This file only turns them into menu
//! lines, keeps the choice in the file `tts-voice` and speaks a short sample
//! when the user picks a voice.

use std::path::PathBuf;
use std::sync::Arc;

use button_look_adapters::appkit::{ChoiceEntry, ChoiceMenu};
use speech_out::{Choice, Preferences, Quality, ReadLanguage, SystemVoice};
use speech_out_adapters::{ChoiceStore, EngineSwitch};
use speech_out_contract::Speaker;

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

/// The lines of the menu now. The list of voices is read again each time.
pub(crate) fn entries(switch: &EngineSwitch) -> Vec<ChoiceEntry> {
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
        });
    }
    for (code, title) in LANGUAGES {
        // A chosen voice that was removed counts as «Автоматически».
        let choice = match prefs.choice_for(code) {
            Choice::System(id) if !voices.iter().any(|v| v.id == id && v.language == code) => {
                Choice::Auto
            }
            saved @ (Choice::Auto | Choice::Piper | Choice::System(_)) => saved,
        };
        let item = |line: String, text: String, checked: bool| ChoiceEntry::Item {
            id: format!("voice:{code}:{line}"),
            title: text,
            checked,
        };
        lines.push(ChoiceEntry::Separator);
        lines.push(ChoiceEntry::Heading(format!("Голос: {title}")));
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
        if switch.piper_speaks(code) {
            lines.push(item(
                Choice::Piper.to_line(),
                "Piper (встроенный)".to_owned(),
                choice == Choice::Piper,
            ));
        }
    }
    lines.push(ChoiceEntry::Separator);
    lines.push(ChoiceEntry::Item {
        id: "download".to_owned(),
        title: "Скачать голоса…".to_owned(),
        checked: false,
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
}

fn parse_id(id: &str) -> Option<Picked> {
    if id == "download" {
        return Some(Picked::Download);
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

/// Save the pick and speak the sample with it, or open the settings.
fn pick(
    id: &str,
    switch: &EngineSwitch,
    speaker: &dyn Speaker,
    open_settings: &dyn Fn(&str) -> Result<(), String>,
) {
    let Some(picked) = parse_id(id) else {
        crate::looks::log(&format!("voice menu: unknown line {id}"));
        return;
    };
    let (prefs, language) = match picked {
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
            (switch.preferences().with_choice(language, choice), language)
        }
    };
    if let Err(error) = switch.set_preferences(&prefs) {
        crate::looks::log(&format!("voice choice: {error}"));
        return;
    }
    switch.read_next_in(language);
    if let Err(error) = speaker.speak(sample(language), language, Box::new(|_event| {})) {
        crate::looks::log(&format!("voice sample: {error}"));
    }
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
pub(crate) fn menu(switch: Arc<EngineSwitch>, speaker: Arc<dyn Speaker>) -> ChoiceMenu {
    let listed = Arc::clone(&switch);
    ChoiceMenu {
        title: "Голос озвучки".to_owned(),
        entries: Box::new(move || entries(&listed)),
        choose: Box::new(move |id| pick(id, &switch, speaker.as_ref(), &open_in_settings)),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use speech_out_contract::{SpeechError, SpeechHandler};

    use super::*;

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
        assert_eq!(parse_id("what"), None);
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

    fn switch_in(dir: &std::path::Path) -> EngineSwitch {
        EngineSwitch::new(None, None, Arc::new(FileChoice::new(dir.join("tts-voice"))))
    }

    #[test]
    fn a_voice_pick_is_saved_for_its_language_and_spoken_once() {
        let dir = tempfile::tempdir().unwrap();
        let switch = switch_in(dir.path());
        let quiet = Quiet(Mutex::new(Vec::new()));
        pick("voice:en:piper", &switch, &quiet, &|_| Ok(()));
        let prefs = switch.preferences();
        assert_eq!(prefs.en, Choice::Piper);
        assert_eq!(prefs.ru, Choice::Auto, "the other language is untouched");
        let said = quiet.0.lock().unwrap();
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].1, "en");
    }

    #[test]
    fn a_language_pick_keeps_the_voices() {
        let dir = tempfile::tempdir().unwrap();
        let switch = switch_in(dir.path());
        let quiet = Quiet(Mutex::new(Vec::new()));
        pick("voice:ru:piper", &switch, &quiet, &|_| Ok(()));
        pick("lang:en", &switch, &quiet, &|_| Ok(()));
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
        let quiet = Quiet(Mutex::new(Vec::new()));
        let opened = Mutex::new(Vec::new());
        pick("download", &switch, &quiet, &|url| {
            opened.lock().unwrap().push(url.to_owned());
            Ok(())
        });
        assert_eq!(*opened.lock().unwrap(), [SETTINGS_URL]);
        assert_eq!(switch.preferences(), Preferences::default());
        assert!(quiet.0.lock().unwrap().is_empty(), "no sample");
    }

    #[test]
    fn the_menu_with_no_voices_offers_the_languages_auto_and_the_download() {
        let dir = tempfile::tempdir().unwrap();
        let lines = entries(&switch_in(dir.path()));
        let checked: Vec<_> = lines
            .iter()
            .filter_map(|l| match l {
                ChoiceEntry::Item {
                    id, checked: true, ..
                } => Some(id.as_str()),
                ChoiceEntry::Item { .. } | ChoiceEntry::Heading(_) | ChoiceEntry::Separator => None,
            })
            .collect();
        assert_eq!(checked, ["lang:auto", "voice:ru:auto", "voice:en:auto"]);
        assert!(matches!(lines.last(), Some(ChoiceEntry::Item { id, .. }) if id == "download"));
    }
}
