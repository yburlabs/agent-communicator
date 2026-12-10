//! The offline voice that reads notes aloud and answers voice commands.

use std::path::Path;
use std::sync::Arc;

use speech_out_adapters::{ProcessSpeaker, SpeakerConfig, load_voices};
use speech_out_contract::Speaker;

use crate::looks;

/// The speaker of the running bundle. It is `None` outside a bundle, or if
/// the voices, the worker or the runtime are missing: the feed then shows no
/// play button.
pub(crate) fn bundle_speaker() -> Option<Arc<dyn Speaker>> {
    let exe = std::env::current_exe().ok()?;
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    speaker_in(
        &macos.join("tts-worker"),
        &contents.join("Frameworks"),
        &contents.join("Resources/models"),
    )
}

fn speaker_in(worker: &Path, frameworks: &Path, models: &Path) -> Option<Arc<dyn Speaker>> {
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
    match ProcessSpeaker::new(SpeakerConfig {
        worker: worker.to_owned(),
        runtime,
        voices,
    }) {
        Ok(speaker) => Some(Arc::new(speaker)),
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
