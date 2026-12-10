//! The voices that the app ships, as `models.toml` lists them.
//!
//! A voice is two entries with the same `voice` name: `role = "voice"` for
//! the model and `role = "voice-config"` for its config. The order of the
//! file is the choice when two voices speak one language.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use speech_out::Voice;

#[derive(Deserialize)]
struct Catalog {
    #[serde(default)]
    model: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    role: String,
    engine: String,
    file: String,
    #[serde(default)]
    voice: String,
    #[serde(default)]
    language: String,
}

/// A voice and where its files are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceSource {
    /// The engine, the name and the language of the voice.
    pub voice: Voice,
    /// The config file.
    pub config: PathBuf,
    /// The model file.
    pub model: PathBuf,
    /// More files of the voice, with the names that the engine knows them by.
    pub extra: Vec<(String, PathBuf)>,
    /// The engine reads the files from the disk itself, so the app sends the
    /// path of the folder of `config`, not the bytes of any file.
    pub by_path: bool,
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Read the voices from the text of `models.toml`. The files are in `models_dir`.
///
/// # Errors
///
/// Returns a text if the TOML is not valid.
pub fn parse_voices(text: &str, models_dir: &Path) -> Result<Vec<VoiceSource>, String> {
    let catalog: Catalog = toml::from_str(text).map_err(|e| e.to_string())?;
    let mut voices: Vec<VoiceSource> = Vec::new();
    for entry in catalog.model.iter().filter(|e| e.role == "voice") {
        let config = catalog
            .model
            .iter()
            .find(|c| c.role == "voice-config" && c.voice == entry.voice)
            .ok_or_else(|| format!("voice {} has no config entry", entry.voice))?;
        voices.push(VoiceSource {
            voice: Voice {
                engine: entry.engine.clone(),
                name: entry.voice.clone(),
                language: entry.language.clone(),
            },
            config: models_dir.join(file_name(&config.file)),
            model: models_dir.join(file_name(&entry.file)),
            extra: Vec::new(),
            by_path: false,
        });
    }
    Ok(voices)
}

/// Read the voices from `models.toml` in `models_dir`, and keep those whose
/// files exist. A missing file gives fewer voices, not an error, so a broken
/// bundle hides the play button and nothing else.
///
/// # Errors
///
/// Returns a text if the catalog cannot be read or parsed.
pub fn load_voices(models_dir: &Path) -> Result<Vec<VoiceSource>, String> {
    let path = models_dir.join("models.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(parse_voices(&text, models_dir)?
        .into_iter()
        .filter(|v| v.model.is_file() && v.config.is_file())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CATALOG: &str = r#"
[[model]]
engine = "tinyasr"
role = "recognizer"
file = "models/en-ru-uk.tzf.gz"

[[model]]
engine = "piper"
role = "voice"
voice = "ru_RU-dmitri-medium"
language = "ru"
file = "ru/ru_RU/dmitri/medium/ru_RU-dmitri-medium.onnx"

[[model]]
engine = "piper"
role = "voice-config"
voice = "ru_RU-dmitri-medium"
file = "ru/ru_RU/dmitri/medium/ru_RU-dmitri-medium.onnx.json"

[[model]]
engine = "piper"
role = "voice"
voice = "en_US-joe-medium"
language = "en"
file = "en/en_US/joe/medium/en_US-joe-medium.onnx"

[[model]]
engine = "piper"
role = "voice-config"
voice = "en_US-joe-medium"
file = "en/en_US/joe/medium/en_US-joe-medium.onnx.json"
"#;

    #[test]
    fn the_voices_come_in_file_order_with_their_files() {
        let voices = parse_voices(CATALOG, Path::new("/m")).unwrap();
        let names: Vec<&str> = voices.iter().map(|v| v.voice.name.as_str()).collect();
        assert_eq!(names, vec!["ru_RU-dmitri-medium", "en_US-joe-medium"]);
        let first = voices.first().unwrap();
        assert_eq!(first.voice.language, "ru");
        assert_eq!(first.model, Path::new("/m/ru_RU-dmitri-medium.onnx"));
        assert_eq!(first.config, Path::new("/m/ru_RU-dmitri-medium.onnx.json"));
    }

    #[test]
    fn a_voice_without_a_config_is_an_error() {
        let text =
            "[[model]]\nengine='piper'\nrole='voice'\nvoice='x'\nlanguage='ru'\nfile='x.onnx'\n";
        parse_voices(text, Path::new("/m")).unwrap_err();
    }

    #[test]
    fn a_catalog_with_no_voices_gives_none() {
        assert_eq!(parse_voices("", Path::new("/m")).unwrap(), vec![]);
    }

    #[test]
    fn voices_whose_files_are_missing_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("models.toml"), CATALOG).unwrap();
        assert_eq!(load_voices(dir.path()).unwrap(), vec![]);
    }
}
