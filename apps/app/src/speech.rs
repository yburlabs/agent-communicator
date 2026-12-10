//! The offline voice that reads notes aloud and answers voice commands.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use speech_out_adapters::{
    AppleSpeaker, EngineSwitch, ExtraSpeaker, Pack, PackSpeaker, PackSpec, Packs, ProcessSpeaker,
    RemoteFile, Source, SpeakerConfig, Unpack, load_voices,
};
use speech_out_contract::Speaker;

use crate::looks;
use crate::pins;

/// The Vosk voices: a ZIP file that the app downloads on request. It is 783 MB,
/// too big to ship. Apache-2.0, from Alpha Cephei. The checksum pins the file.
fn vosk_pack() -> Pack {
    Pack {
        finish: Vec::new(),
        id: "vosk-ru-0.9".to_owned(),
        size: 782_787_154,
        source: Source::Zip {
            url: "https://alphacephei.com/vosk/models/vosk-model-tts-ru-0.9-multi.zip".to_owned(),
            sha256: "0aa332451ce46bfdbd620e74765fc16a4087988067c299969121ed0f8ed5bdf2".to_owned(),
            inner: "vosk-model-tts-ru-0.9-multi".to_owned(),
        },
    }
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

/// The Qwen3-TTS 1.7B `CustomVoice` weights (bf16, Apache-2.0, converted for MLX by
/// `mlx-community`). Each file is pinned by its SHA-256 at one revision of the
/// repository. They are 4.5 GB, so the app downloads them on request.
fn qwen_pack() -> Pack {
    let revision = pins::QWEN_REVISION;
    Pack {
        finish: Vec::new(),
        id: "qwen3-tts-1.7b-customvoice-bf16".to_owned(),
        size: pins::QWEN_FILES.iter().map(|(_, size, _)| size).sum(),
        source: Source::Files(
            pins::QWEN_FILES
                .iter()
                .map(|(path, size, sha256)| RemoteFile {
                    unpack: Unpack::Keep,
                    path: (*path).to_owned(),
                    url: format!(
                        "https://huggingface.co/mlx-community/Qwen3-TTS-12Hz-1.7B-CustomVoice-bf16/resolve/{revision}/{path}"
                    ),
                    sha256: (*sha256).to_owned(),
                    size: *size,
                })
                .collect(),
        ),
    }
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

/// The Silero v5 Russian voices. The license is CC BY-NC-SA 4.0 (non-commercial), so
/// the app never ships the model: it downloads it from Silero on request. Silero
/// has no Rust runtime, so the pack also holds the official Python package
/// requirements: a pinned `python-build-standalone` and pinned wheels (about 1 GB
/// unpacked). Every file is pinned by its SHA-256. The wheels install with no index.
fn silero_pack() -> Pack {
    let site = "python/lib/python3.12/site-packages";
    let mut files = vec![
        RemoteFile {
            unpack: Unpack::Keep,
            path: "v5_ru.pt".to_owned(),
            url: "https://models.silero.ai/models/tts/ru/v5_ru.pt".to_owned(),
            sha256: "7ba04d42340fe0398042eed2e0d12d62e23096d626b1b9feff4dcb1309197ab4".to_owned(),
            size: 145_382_211,
        },
        RemoteFile {
            unpack: Unpack::Tar(String::new()),
            path: "python.tar.gz".to_owned(),
            url: "https://github.com/astral-sh/python-build-standalone/releases/download/20261210/cpython-3.12.16%2B20261210-aarch64-apple-darwin-install_only.tar.gz".to_owned(),
            sha256: "09bc5cc10372eb947395743c722b3521c6e9d951cacda831522029e2d9b1ace7".to_owned(),
            size: 22_862_819,
        },
    ];
    files.extend(
        pins::SILERO_WHEELS
            .iter()
            .map(|(name, url, size, sha256)| RemoteFile {
                unpack: Unpack::Zip(site.to_owned()),
                path: format!("wheels/{name}"),
                url: (*url).to_owned(),
                sha256: (*sha256).to_owned(),
                size: *size,
            }),
    );
    Pack {
        // Byte-compile the libraries once: the sandbox keeps the folder read-only.
        finish: vec![
            "@folder@/python/bin/python3".to_owned(),
            "-I".to_owned(),
            "-m".to_owned(),
            "compileall".to_owned(),
            "-q".to_owned(),
            "@folder@/python/lib/python3.12".to_owned(),
        ],
        id: "silero-v5-ru".to_owned(),
        size: files.iter().map(|file| file.size).sum(),
        source: Source::Files(files),
    }
}

/// Silero reads its folder itself: the app sends the path of the folder.
fn silero_files(folder: &Path) -> (PathBuf, PathBuf, Vec<(String, PathBuf)>) {
    (folder.join("v5_ru.pt"), folder.join("v5_ru.pt"), Vec::new())
}

/// A voice engine whose files the app downloads on request.
#[derive(Clone)]
pub(crate) struct Downloaded {
    /// The name in `tts-voice` and in the ids of the menu.
    pub(crate) id: &'static str,
    /// The name in the menu.
    pub(crate) title: &'static str,
    /// The license, which the confirm alert shows.
    pub(crate) license: &'static str,
    /// What the confirm alert adds to the size, such as the use that the license allows.
    pub(crate) notice: &'static str,
    pub(crate) pack: Pack,
    /// The voices, each with its title.
    pub(crate) voices: &'static [(&'static str, &'static str)],
    /// The languages that the voices speak.
    pub(crate) languages: &'static [&'static str],
    pub(crate) speaker: Arc<dyn ExtraSpeaker>,
}

const VOSK_VOICES: &[(&str, &str)] = &[
    ("female_0", "женский 1"),
    ("female_1", "женский 2"),
    ("female_2", "женский 3"),
    ("male_0", "мужской 1"),
    ("male_1", "мужской 2"),
];

const SILERO_VOICES: &[(&str, &str)] = &[
    ("kseniya", "Ксения"),
    ("xenia", "Ксения 2"),
    ("baya", "Бая"),
    ("aidar", "Айдар"),
    ("eugene", "Евгений"),
];

const QWEN_VOICES: &[(&str, &str)] = &[
    ("ryan", "Ryan"),
    ("aiden", "Aiden"),
    ("eric", "Eric"),
    ("dylan", "Dylan"),
    ("uncle_fu", "Uncle Fu"),
    ("vivian", "Vivian"),
    ("serena", "Serena"),
    ("one_anna", "One Anna"),
    ("sohee", "Sohee"),
];

/// What `downloads` needs to know about one engine.
struct Entry {
    id: &'static str,
    title: &'static str,
    license: &'static str,
    notice: &'static str,
    pack: Pack,
    voices: &'static [(&'static str, &'static str)],
    languages: &'static [&'static str],
    worker: &'static str,
    /// A script in `Contents/Resources` that `/bin/sh` runs in place of `worker`.
    /// The runtime argument is then the script, and the arguments follow it.
    script: Option<&'static str>,
    arguments: &'static [&'static str],
    by_path: bool,
    files: speech_out_adapters::Files,
}

/// The downloaded voices of the app.
#[derive(Clone)]
pub(crate) struct Downloads {
    pub(crate) packs: Arc<Packs>,
    pub(crate) engines: Vec<Downloaded>,
}

impl Downloads {
    pub(crate) fn engine(&self, id: &str) -> Option<&Downloaded> {
        self.engines.iter().find(|engine| engine.id == id)
    }
}

/// The engines that the app can download.
fn entries() -> [Entry; 3] {
    [
        Entry {
            id: "vosk",
            title: "Vosk",
            license: "Apache-2.0",
            notice: "",
            pack: vosk_pack(),
            voices: VOSK_VOICES,
            languages: &["ru"],
            worker: "tts-worker",
            script: None,
            arguments: &["vosk"],
            by_path: false,
            files: vosk_files,
        },
        Entry {
            id: "qwen",
            title: "Qwen",
            license: "Apache-2.0",
            notice: "",
            pack: qwen_pack(),
            voices: QWEN_VOICES,
            languages: &["ru", "en"],
            worker: "qwen-worker",
            script: None,
            arguments: &[],
            by_path: true,
            files: qwen_files,
        },
        // The model is CC BY-NC-SA 4.0: the app never ships it. It downloads the
        // model from Silero after the user reads the license in the alert.
        Entry {
            id: "silero",
            title: "Silero (только некоммерческое использование)",
            license: "CC BY-NC-SA 4.0, Silero Team, github.com/snakers4/silero-models. Коммерческое использование запрещено",
            notice: "Приложение не распространяет модель: она скачивается с сервера Silero. \
                 Вместе с ней скачиваются Python и библиотеки: после распаковки всё займёт около 1,1 ГБ.",
            pack: silero_pack(),
            voices: SILERO_VOICES,
            languages: &["ru"],
            worker: "",
            script: Some("silero/launch.sh"),
            arguments: &["@folder@"],
            by_path: true,
            files: silero_files,
        },
    ]
}

/// The downloaded voices. An engine whose worker is not in the bundle is left out.
/// The speaker is silent until a pack is on this Mac.
pub(crate) fn downloads(data_dir: &Path) -> Option<Downloads> {
    let exe = std::env::current_exe().ok()?;
    let macos = exe.parent()?;
    let runtime = find_runtime(&macos.parent()?.join("Frameworks"))?;
    let resources = macos.parent()?.join("Resources");
    let packs = Arc::new(Packs::new(data_dir.join("voices")));
    let mut engines = Vec::new();
    let mut add = |entry: Entry| {
        let (worker, runtime) = match entry.script {
            Some(script) => (PathBuf::from("/bin/sh"), resources.join(script)),
            None => (macos.join(entry.worker), runtime.clone()),
        };
        if !worker.is_file() || !runtime.is_file() {
            return;
        }
        let speaker: Arc<dyn ExtraSpeaker> = Arc::new(PackSpeaker::new(
            PackSpec {
                engine: entry.id.to_owned(),
                pack: entry.pack.clone(),
                languages: entry.languages.iter().map(|l| (*l).to_owned()).collect(),
                voices: entry.voices.iter().map(|(v, _)| (*v).to_owned()).collect(),
                worker,
                runtime,
                arguments: entry.arguments.iter().map(|a| (*a).to_owned()).collect(),
                by_path: entry.by_path,
                files: entry.files,
            },
            Arc::clone(&packs),
        ));
        engines.push(Downloaded {
            id: entry.id,
            title: entry.title,
            license: entry.license,
            notice: entry.notice,
            pack: entry.pack,
            voices: entry.voices,
            languages: entry.languages,
            speaker,
        });
    };
    for entry in entries() {
        add(entry);
    }
    (!engines.is_empty()).then_some(Downloads { packs, engines })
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
    speaker_in(
        &macos.join("tts-worker"),
        &contents.join("Frameworks"),
        &contents.join("Resources/models"),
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
) -> Option<(Arc<dyn Speaker>, Vec<String>)> {
    if !worker.is_file() {
        return None;
    }
    let runtime = find_runtime(frameworks)?;
    let voices = match load_voices(models) {
        Ok(voices) if !voices.is_empty() => voices,
        Ok(_) => return None,
        Err(error) => {
            looks::log(&format!("reading notes aloud is off: {error}"));
            return None;
        }
    };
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
        assert!(speaker_in(&dir.path().join("tts-worker"), dir.path(), dir.path()).is_none());
    }
}
