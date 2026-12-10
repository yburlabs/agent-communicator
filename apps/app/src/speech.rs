//! The offline voice that reads notes aloud and answers voice commands.

use std::path::Path;
use std::sync::Arc;

use speech_out_adapters::{
    AppleSpeaker, EngineSwitch, ExtraSpeaker, Pack, PackSpeaker, PackSpec, Packs, ProcessSpeaker,
    SpeakerConfig, load_voices,
};
use speech_out_contract::Speaker;

use crate::looks;

/// The Vosk voices: a ZIP file that the app downloads on request. It is 783 MB,
/// too big to ship. Apache-2.0, from Alpha Cephei. The checksum pins the file.
pub(crate) fn vosk_pack() -> Pack {
    Pack {
        id: "vosk-ru-0.9".to_owned(),
        url: "https://alphacephei.com/vosk/models/vosk-model-tts-ru-0.9-multi.zip".to_owned(),
        sha256: "0aa332451ce46bfdbd620e74765fc16a4087988067c299969121ed0f8ed5bdf2".to_owned(),
        size: 782_787_154,
        inner: "vosk-model-tts-ru-0.9-multi".to_owned(),
    }
}

/// The voices of the Vosk model, with the title of each in the menu.
pub(crate) const VOSK_VOICES: [(&str, &str); 5] = [
    ("female_0", "женский 1"),
    ("female_1", "женский 2"),
    ("female_2", "женский 3"),
    ("male_0", "мужской 1"),
    ("male_1", "мужской 2"),
];

/// Where the files of the Vosk model are inside its folder.
fn vosk_files(
    folder: &Path,
) -> (
    std::path::PathBuf,
    std::path::PathBuf,
    Vec<(String, std::path::PathBuf)>,
) {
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

/// The downloaded voices of the app.
pub(crate) struct Downloads {
    pub(crate) packs: Arc<Packs>,
    pub(crate) vosk: Arc<dyn ExtraSpeaker>,
}

/// The worker and the runtime of the running bundle.
fn bundle_paths() -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let exe = std::env::current_exe().ok()?;
    let macos = exe.parent()?;
    let frameworks = macos.parent()?.join("Frameworks");
    let runtime = find_runtime(&frameworks)?;
    let worker = macos.join("tts-worker");
    worker.is_file().then_some((worker, runtime))
}

/// The downloaded voices. The speaker is silent until a pack is on this Mac.
pub(crate) fn downloads(data_dir: &Path) -> Option<Downloads> {
    let (worker, runtime) = bundle_paths()?;
    let packs = Arc::new(Packs::new(data_dir.join("voices")));
    let vosk: Arc<dyn ExtraSpeaker> = Arc::new(PackSpeaker::new(
        PackSpec {
            engine: "vosk".to_owned(),
            pack: vosk_pack(),
            language: "ru".to_owned(),
            voices: VOSK_VOICES.iter().map(|(id, _)| (*id).to_owned()).collect(),
            worker,
            runtime,
            argument: "vosk".to_owned(),
            files: vosk_files,
        },
        Arc::clone(&packs),
    ));
    Some(Downloads { packs, vosk })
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
        .with_extras(downloads.map(|d| Arc::clone(&d.vosk)).into_iter().collect())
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

fn find_runtime(frameworks: &Path) -> Option<std::path::PathBuf> {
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
