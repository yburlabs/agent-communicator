//! The offline voice that reads notes aloud and answers voice commands.

use std::path::Path;
use std::sync::Arc;

use speech_out_adapters::{AppleSpeaker, EngineSwitch, ProcessSpeaker, SpeakerConfig, load_voices};
use speech_out_contract::Speaker;

use crate::looks;

/// The speaker of the app: it picks the voices of macOS or Piper at each speech,
/// by the choice in the file `tts-voice` of `data_dir`. Piper is missing outside
/// a bundle, or if the voices, the worker or the runtime are missing.
pub(crate) fn engine_switch(data_dir: &Path) -> Arc<EngineSwitch> {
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

fn speaker_in(
    worker: &Path,
    frameworks: &Path,
    models: &Path,
) -> Option<(Arc<dyn Speaker>, Vec<String>)> {
    if !worker.is_file() {
        return None;
    }
    let runtime = std::fs::read_dir(frameworks)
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
        })?;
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
