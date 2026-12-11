//! The voices of an entry of the catalog, with the files of each on this Mac.
//!
//! A voice is a variant of the entry. Its files have `role = "model"` and
//! `role = "config"`, and the variant name in `variant`. The order of the
//! variants is the choice when two voices speak one language.

use std::path::{Path, PathBuf};

use model_registry_contract::{Entry, Source};
use speech_out::Voice;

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

/// The voices of `entry` whose files exist in `folder`. A missing file gives
/// fewer voices, not an error, so a broken bundle hides the play button and
/// nothing else.
#[must_use]
pub fn voices_of(entry: &Entry, folder: &Path) -> Vec<VoiceSource> {
    let Source::Files(files) = &entry.source else {
        return Vec::new();
    };
    let file_of = |variant: &str, role: &str| {
        files
            .iter()
            .find(|file| file.variant == variant && file.role == role)
            .map(|file| folder.join(&file.path))
    };
    entry
        .variants
        .iter()
        .filter_map(|variant| {
            let model = file_of(&variant.id, "model")?;
            let config = file_of(&variant.id, "config")?;
            (model.is_file() && config.is_file()).then(|| VoiceSource {
                voice: Voice {
                    engine: entry.engine.clone(),
                    name: variant.id.clone(),
                    language: variant.language.clone(),
                },
                config,
                model,
                extra: Vec::new(),
                by_path: false,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use model_registry_contract::{Backend, Kind, RemoteFile, Unpack, Variant};

    use super::*;

    fn file(path: &str, variant: &str, role: &str) -> RemoteFile {
        RemoteFile {
            unpack: Unpack::Keep,
            path: path.to_owned(),
            url: String::new(),
            sha256: String::new(),
            size: 0,
            variant: variant.to_owned(),
            role: role.to_owned(),
        }
    }

    fn piper() -> Entry {
        let variant = |id: &str, language: &str| Variant {
            id: id.to_owned(),
            title: id.to_owned(),
            language: language.to_owned(),
        };
        Entry {
            id: "piper".to_owned(),
            python: None,
            engine: "piper".to_owned(),
            kind: Kind::Tts,
            title: "Piper".to_owned(),
            languages: vec!["ru".to_owned(), "en".to_owned()],
            license: String::new(),
            notice: String::new(),
            default: false,
            offer: false,
            backend: Backend::Bundled,
            source: Source::Files(vec![
                file("ru.onnx", "ru-v", "model"),
                file("ru.json", "ru-v", "config"),
                file("en.onnx", "en-v", "model"),
                file("en.json", "en-v", "config"),
            ]),
            finish: Vec::new(),
            variants: vec![variant("ru-v", "ru"), variant("en-v", "en")],
        }
    }

    #[test]
    fn the_voices_come_in_catalog_order_with_their_files() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["ru.onnx", "ru.json", "en.onnx", "en.json"] {
            std::fs::write(dir.path().join(name), "x").unwrap();
        }
        let voices = voices_of(&piper(), dir.path());
        let names: Vec<&str> = voices.iter().map(|v| v.voice.name.as_str()).collect();
        assert_eq!(names, vec!["ru-v", "en-v"]);
        let first = voices.first().unwrap();
        assert_eq!(first.voice.language, "ru");
        assert_eq!(first.model, dir.path().join("ru.onnx"));
        assert_eq!(first.config, dir.path().join("ru.json"));
    }

    #[test]
    fn voices_whose_files_are_missing_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("en.onnx"), "x").unwrap();
        std::fs::write(dir.path().join("en.json"), "x").unwrap();
        let voices = voices_of(&piper(), dir.path());
        assert_eq!(voices.len(), 1);
        assert_eq!(voices.first().unwrap().voice.name, "en-v");
    }
}
