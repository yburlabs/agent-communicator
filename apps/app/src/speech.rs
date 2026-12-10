//! The offline voice that reads notes aloud and answers voice commands.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use speech_out_adapters::{
    AppleSpeaker, EngineSwitch, ExtraSpeaker, Pack, PackSpeaker, PackSpec, Packs, ProcessSpeaker,
    RemoteFile, Source, SpeakerConfig, load_voices,
};
use speech_out_contract::Speaker;

use crate::looks;

/// The Vosk voices: a ZIP file that the app downloads on request. It is 783 MB,
/// too big to ship. Apache-2.0, from Alpha Cephei. The checksum pins the file.
fn vosk_pack() -> Pack {
    Pack {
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
    const REVISION: &str = "52f4770fd9726457eae3d3b6aa92047a25a10776";
    const FILES: [(&str, u64, &str); 12] = [
        (
            "config.json",
            5853,
            "9c0f62abb48c432361fdcd54da1fd9fe00a993c0acccef5d45c2d3edd5932fb1",
        ),
        (
            "generation_config.json",
            245,
            "f1b90b4513f3b34c62851049e2492d7b4c5940daf1276f89c82b8ef04127f3aa",
        ),
        (
            "merges.txt",
            1_671_839,
            "599bab54075088774b1733fde865d5bd747cbcc7a547c5bc12610e874e26f5e3",
        ),
        (
            "model.safetensors",
            3_833_402_589,
            "3a791fb8250fc32ab0259b679d834159d3c8516af62f033ff2b9f42913e3fab6",
        ),
        (
            "model.safetensors.index.json",
            32458,
            "abf019e063dcc595d7aef7c9554d2806ffdc58746a7ac6238cb26177af8d431f",
        ),
        (
            "preprocessor_config.json",
            127,
            "efdde1022ea9d76928bf7a9cd53139138f5ba2e466e837f08f6105ab1af1c119",
        ),
        (
            "speech_tokenizer/config.json",
            2336,
            "ee65bb901c876664ab8707c487157aa1a6ee57c65969b28fb5ec9dc211e68167",
        ),
        (
            "speech_tokenizer/configuration.json",
            76,
            "6bc26d64eb5024b4d1dab5a52371958b429256d6c9d59787f1f5294a54e0cebd",
        ),
        (
            "speech_tokenizer/model.safetensors",
            682_293_092,
            "836b7b357f5ea43e889936a3709af68dfe3751881acefe4ecf0dbd30ba571258",
        ),
        (
            "speech_tokenizer/preprocessor_config.json",
            234,
            "fcb3805e597e786d4067706e602f6688524640f8d3396790e2e09b5942fcbdfb",
        ),
        (
            "tokenizer_config.json",
            7344,
            "dc3c31c3bdaedd5016382bb3cbe07323026775ad51f5a4fb564505992ae4a670",
        ),
        (
            "vocab.json",
            2_776_833,
            "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
        ),
    ];
    Pack {
        id: "qwen3-tts-1.7b-customvoice-bf16".to_owned(),
        size: FILES.iter().map(|(_, size, _)| size).sum(),
        source: Source::Files(
            FILES
                .iter()
                .map(|(path, size, sha256)| RemoteFile {
                    path: (*path).to_owned(),
                    url: format!(
                        "https://huggingface.co/mlx-community/Qwen3-TTS-12Hz-1.7B-CustomVoice-bf16/resolve/{REVISION}/{path}"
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

/// A voice engine whose files the app downloads on request.
#[derive(Clone)]
pub(crate) struct Downloaded {
    /// The name in `tts-voice` and in the ids of the menu.
    pub(crate) id: &'static str,
    /// The name in the menu.
    pub(crate) title: &'static str,
    /// The license, which the confirm alert shows.
    pub(crate) license: &'static str,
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
    pack: Pack,
    voices: &'static [(&'static str, &'static str)],
    languages: &'static [&'static str],
    worker: &'static str,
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

/// The downloaded voices. An engine whose worker is not in the bundle is left out.
/// The speaker is silent until a pack is on this Mac.
pub(crate) fn downloads(data_dir: &Path) -> Option<Downloads> {
    let exe = std::env::current_exe().ok()?;
    let macos = exe.parent()?;
    let runtime = find_runtime(&macos.parent()?.join("Frameworks"))?;
    let packs = Arc::new(Packs::new(data_dir.join("voices")));
    let mut engines = Vec::new();
    let mut add = |entry: Entry| {
        let worker = macos.join(entry.worker);
        if !worker.is_file() {
            return;
        }
        let speaker: Arc<dyn ExtraSpeaker> = Arc::new(PackSpeaker::new(
            PackSpec {
                engine: entry.id.to_owned(),
                pack: entry.pack.clone(),
                languages: entry.languages.iter().map(|l| (*l).to_owned()).collect(),
                voices: entry.voices.iter().map(|(v, _)| (*v).to_owned()).collect(),
                worker,
                runtime: runtime.clone(),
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
            pack: entry.pack,
            voices: entry.voices,
            languages: entry.languages,
            speaker,
        });
    };
    add(Entry {
        id: "vosk",
        title: "Vosk",
        license: "Apache-2.0",
        pack: vosk_pack(),
        voices: VOSK_VOICES,
        languages: &["ru"],
        worker: "tts-worker",
        arguments: &["vosk"],
        by_path: false,
        files: vosk_files,
    });
    add(Entry {
        id: "qwen",
        title: "Qwen",
        license: "Apache-2.0",
        pack: qwen_pack(),
        voices: QWEN_VOICES,
        languages: &["ru", "en"],
        worker: "qwen-worker",
        arguments: &[],
        by_path: true,
        files: qwen_files,
    });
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
