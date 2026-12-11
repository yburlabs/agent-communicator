//! The offline voice that reads notes aloud and answers voice commands.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use model_registry::Catalog;
use model_registry_adapters::{Registry, Tools};
use model_registry_contract::{Backend, Entry, Kind, ModelStore};
use speech_out::{Choice, Preferences};
use speech_out_adapters::{AppleSpeaker, EngineSwitch, ExtraSpeaker, PackSpeaker, PackSpec};

use crate::looks;

/// The catalog of the models: `models.toml`, built into the app.
fn catalog() -> Option<&'static Catalog> {
    static CATALOG: OnceLock<Option<Catalog>> = OnceLock::new();
    CATALOG
        .get_or_init(|| {
            match model_registry_adapters::parse(include_str!("../../../models.toml")) {
                Ok(catalog) => Some(catalog),
                Err(error) => {
                    looks::log(&format!("the model catalog is broken: {error}"));
                    None
                }
            }
        })
        .as_ref()
}

/// What the first run uses: the default `tts` entry of the catalog. The Apple
/// voice is `Auto`, the best voice of macOS for the language. A downloaded
/// default is its first voice, and it gives way to the best voice of macOS
/// until the files are on this Mac.
fn default_preferences() -> Preferences {
    let Some(entry) = catalog().and_then(|catalog| catalog.default_of(Kind::Tts)) else {
        return Preferences::default();
    };
    let Some(variant) = entry
        .variants
        .first()
        .filter(|_| entry.backend != Backend::System)
    else {
        return Preferences::default();
    };
    let own = Choice::Extra {
        engine: entry.engine.clone(),
        voice: variant.id.clone(),
    };
    Preferences {
        ru: own.clone(),
        en: own,
        ..Preferences::default()
    }
}

/// The models on this Mac: the catalog, the downloads in the data folder and
/// the files in the bundle.
pub(crate) fn model_store(data_dir: &Path) -> Option<Arc<dyn ModelStore>> {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.parent()?.join("Resources/models")));
    // uv is in the bundle. Python and the cache are shared by all `python` models.
    let tools = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("uv")))
        .filter(|uv| uv.is_file())
        .map(|uv| Tools {
            uv,
            python_dir: data_dir.join("python"),
            cache_dir: data_dir.join("uv-cache"),
        });
    Some(Arc::new(Registry::new(
        catalog()?.clone(),
        data_dir.join("voices"),
        bundled,
        tools,
    )))
}

/// How the app runs the voices of one engine that it downloads. The catalog
/// says what to download. This says which worker speaks it.
struct Runner {
    engine: &'static str,
    worker: &'static str,
    /// A script in `Contents/Resources` that `/bin/sh` runs in place of `worker`.
    /// The runtime argument is then the script, and the arguments follow it.
    script: Option<&'static str>,
    arguments: &'static [&'static str],
    by_path: bool,
    files: speech_out_adapters::Files,
    /// Each voice of the entry has its own files (Piper).
    per_voice: bool,
}

/// Where the files of the Vosk model are inside its folder.
fn vosk_files(folder: &Path) -> (PathBuf, PathBuf, Vec<(String, PathBuf)>) {
    (
        folder.join("config.json"),
        folder.join("model.onnx"),
        vec![
            ("bert".to_owned(), folder.join("bert/model.onnx")),
            ("vocab".to_owned(), folder.join("bert/vocab.txt")),
            ("dictionary".to_owned(), folder.join("dictionary")),
        ],
    )
}

/// Qwen reads its folder itself: the app sends the path, and the worker only
/// reads the config to know the folder.
fn qwen_files(folder: &Path) -> (PathBuf, PathBuf, Vec<(String, PathBuf)>) {
    (
        folder.join("config.json"),
        folder.join("config.json"),
        Vec::new(),
    )
}

/// Silero reads its folder itself: the app sends the path of the folder.
fn silero_files(folder: &Path) -> (PathBuf, PathBuf, Vec<(String, PathBuf)>) {
    (folder.join("v5_ru.pt"), folder.join("v5_ru.pt"), Vec::new())
}

/// Piper has a model and a config for each voice: `voice_files` finds them.
fn piper_files(folder: &Path) -> (PathBuf, PathBuf, Vec<(String, PathBuf)>) {
    (folder.to_owned(), folder.to_owned(), Vec::new())
}

/// The engines that the app can run from a download. The menu line of an
/// engine comes from its catalog entry.
const RUNNERS: [Runner; 4] = [
    Runner {
        engine: "vosk",
        worker: "tts-worker",
        script: None,
        arguments: &["vosk"],
        by_path: false,
        files: vosk_files,
        per_voice: false,
    },
    Runner {
        engine: "qwen",
        worker: "qwen-worker",
        script: None,
        arguments: &[],
        by_path: true,
        files: qwen_files,
        per_voice: false,
    },
    // The model is CC BY-NC-SA 4.0: the app never ships it. It downloads the
    // model from Silero after the user reads the license in the alert.
    Runner {
        engine: "silero",
        worker: "",
        script: Some("silero/launch.sh"),
        arguments: &["@folder@"],
        by_path: true,
        files: silero_files,
        per_voice: false,
    },
    // Piper: one worker, with the model and the config of each voice.
    Runner {
        engine: "piper",
        worker: "tts-worker",
        script: None,
        arguments: &[],
        by_path: false,
        files: piper_files,
        per_voice: true,
    },
];

/// A voice engine whose files the app downloads on request.
#[derive(Clone)]
pub(crate) struct Downloaded {
    /// The name in `tts-voice` and in the ids of the menu.
    pub(crate) id: String,
    /// The catalog entry: the title, the license, the size and the files.
    pub(crate) entry: Entry,
    pub(crate) speaker: Arc<dyn ExtraSpeaker>,
}

/// The downloaded voices of the app.
#[derive(Clone)]
pub(crate) struct Downloads {
    pub(crate) store: Arc<dyn ModelStore>,
    pub(crate) engines: Vec<Downloaded>,
}

impl Downloads {
    pub(crate) fn engine(&self, id: &str) -> Option<&Downloaded> {
        self.engines.iter().find(|engine| engine.id == id)
    }
}

/// The downloaded voices. An engine whose worker is not in the bundle is left out.
/// The speaker is silent until the files are on this Mac.
pub(crate) fn downloads(data_dir: &Path) -> Option<Downloads> {
    let exe = std::env::current_exe().ok()?;
    downloads_in(exe.parent()?, data_dir)
}

/// As [`downloads`], for the bundle whose programs are in `macos`.
fn downloads_in(macos: &Path, data_dir: &Path) -> Option<Downloads> {
    let runtime = find_runtime(&macos.parent()?.join("Frameworks"))?;
    let resources = macos.parent()?.join("Resources");
    let store = model_store(data_dir)?;
    let mut engines = Vec::new();
    for entry in store.entries() {
        if entry.kind != Kind::Tts || !matches!(entry.backend, Backend::Download | Backend::Python)
        {
            continue;
        }
        let Some(runner) = RUNNERS.iter().find(|r| r.engine == entry.engine) else {
            continue;
        };
        let (worker, runtime) = runner.script.map_or_else(
            || (macos.join(runner.worker), runtime.clone()),
            |script| (PathBuf::from("/bin/sh"), resources.join(script)),
        );
        if !worker.is_file() || !runtime.is_file() {
            continue;
        }
        let speaker: Arc<dyn ExtraSpeaker> = Arc::new(PackSpeaker::new(
            PackSpec {
                engine: entry.engine.clone(),
                model: entry.id.clone(),
                languages: entry.languages.clone(),
                voices: entry
                    .variants
                    .iter()
                    .map(|v| (v.id.clone(), v.language.clone()))
                    .collect(),
                worker,
                runtime,
                arguments: runner.arguments.iter().map(|a| (*a).to_owned()).collect(),
                by_path: runner.by_path,
                files: runner.files,
                voice_files: runner.per_voice.then(|| entry.clone()),
            },
            Arc::clone(&store),
        ));
        engines.push(Downloaded {
            id: entry.engine.clone(),
            entry,
            speaker,
        });
    }
    (!engines.is_empty()).then_some(Downloads { store, engines })
}

/// The speaker of the app: it picks the voices of macOS or a downloaded engine at
/// each speech, by the choice in the file `tts-voice` of `data_dir`.
pub(crate) fn engine_switch(data_dir: &Path, downloads: Option<&Downloads>) -> Arc<EngineSwitch> {
    // The dev app with the file `dev-silent` plays no sound, so a test can run while nobody listens.
    let apple = if crate::voice_log::is_dev(data_dir) && data_dir.join("dev-silent").exists() {
        AppleSpeaker::silent(Arc::new(crate::voice_log::trace))
    } else {
        AppleSpeaker::system()
    };
    Arc::new(
        EngineSwitch::new(
            Some(Arc::new(apple)),
            None,
            Arc::new(crate::voice_menu::FileChoice::new(
                data_dir.join("tts-voice"),
                default_preferences(),
            )),
        )
        .with_extras(
            downloads
                .into_iter()
                .flat_map(|d| d.engines.iter().map(|e| Arc::clone(&e.speaker)))
                .collect(),
        )
        .with_log(Box::new(crate::voice_log::trace)),
    )
}

fn find_runtime(frameworks: &Path) -> Option<PathBuf> {
    std::fs::read_dir(frameworks)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("dylib"))
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("libonnxruntime"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_run_uses_the_apple_voice() {
        assert_eq!(default_preferences(), Preferences::default());
    }

    #[test]
    fn the_catalog_parses_and_each_runner_has_an_entry() {
        let catalog = catalog().unwrap();
        for runner in &RUNNERS {
            let entry = catalog
                .of_kind(Kind::Tts)
                .find(|e| e.engine == runner.engine)
                .unwrap();
            assert!(matches!(entry.backend, Backend::Download | Backend::Python));
        }
        assert_eq!(
            catalog.default_of(Kind::Tts).unwrap().backend,
            Backend::System
        );
    }
}
