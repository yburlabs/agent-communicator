//! The offline voice that reads notes aloud and answers voice commands.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use model_registry::Catalog;
use model_registry_adapters::Registry;
use model_registry_contract::{Backend, Entry, Kind, ModelStore};
use speech_out_adapters::{
    AppleSpeaker, EngineSwitch, ExtraSpeaker, PackSpeaker, PackSpec, ProcessSpeaker, SpeakerConfig,
    voices_of,
};
use speech_out_contract::Speaker;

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

/// The models on this Mac: the catalog, the downloads in the data folder and
/// the files in the bundle.
pub(crate) fn model_store(data_dir: &Path) -> Option<Arc<dyn ModelStore>> {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.parent()?.join("Resources/models")));
    Some(Arc::new(Registry::new(
        catalog()?.clone(),
        data_dir.join("voices"),
        bundled,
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

/// The engines that the app can run from a download. The menu line of an
/// engine comes from its catalog entry.
const RUNNERS: [Runner; 3] = [
    Runner {
        engine: "vosk",
        worker: "tts-worker",
        script: None,
        arguments: &["vosk"],
        by_path: false,
        files: vosk_files,
    },
    Runner {
        engine: "qwen",
        worker: "qwen-worker",
        script: None,
        arguments: &[],
        by_path: true,
        files: qwen_files,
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
    let macos = exe.parent()?;
    let runtime = find_runtime(&macos.parent()?.join("Frameworks"))?;
    let resources = macos.parent()?.join("Resources");
    let store = model_store(data_dir)?;
    let mut engines = Vec::new();
    for entry in store.entries() {
        if entry.kind != Kind::Tts || entry.backend != Backend::Download {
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
                voices: entry.variants.iter().map(|v| v.id.clone()).collect(),
                worker,
                runtime,
                arguments: runner.arguments.iter().map(|a| (*a).to_owned()).collect(),
                by_path: runner.by_path,
                files: runner.files,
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

/// The speaker of the app: it picks the voices of macOS or Piper at each speech,
/// by the choice in the file `tts-voice` of `data_dir`. Piper is missing outside
/// a bundle, or if the voices, the worker or the runtime are missing.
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
            bundle_piper(),
            Arc::new(crate::voice_menu::FileChoice::new(
                data_dir.join("tts-voice"),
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

/// Piper and the languages of its voices, from the running bundle.
fn bundle_piper() -> Option<(Arc<dyn Speaker>, Vec<String>)> {
    let exe = std::env::current_exe().ok()?;
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let piper = catalog()?.get("piper")?;
    speaker_in(
        &macos.join("tts-worker"),
        &contents.join("Frameworks"),
        &contents.join("Resources/models"),
        piper,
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

fn speaker_in(
    worker: &Path,
    frameworks: &Path,
    models: &Path,
    piper: &Entry,
) -> Option<(Arc<dyn Speaker>, Vec<String>)> {
    if !worker.is_file() {
        return None;
    }
    let runtime = find_runtime(frameworks)?;
    let voices = voices_of(piper, models);
    if voices.is_empty() {
        return None;
    }
    let languages = voices.iter().map(|v| v.voice.language.clone()).collect();
    match ProcessSpeaker::new(SpeakerConfig {
        worker: worker.to_owned(),
        runtime,
        voices,
        args: Vec::new(),
    }) {
        Ok(speaker) => Some((Arc::new(speaker), languages)),
        Err(error) => {
            looks::log(&format!("reading notes aloud is off: {error}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_a_bundle_there_is_no_speaker() {
        let dir = tempfile::tempdir().unwrap();
        let piper = catalog().unwrap().get("piper").unwrap();
        assert!(
            speaker_in(
                &dir.path().join("tts-worker"),
                dir.path(),
                dir.path(),
                piper
            )
            .is_none()
        );
    }

    #[test]
    fn the_catalog_parses_and_each_runner_has_an_entry() {
        let catalog = catalog().unwrap();
        for runner in &RUNNERS {
            let entry = catalog
                .of_kind(Kind::Tts)
                .find(|e| e.engine == runner.engine)
                .unwrap();
            assert_eq!(entry.backend, Backend::Download);
        }
        assert_eq!(catalog.get("piper").unwrap().backend, Backend::Bundled);
    }
}
