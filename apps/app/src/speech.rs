//! The offline voice that reads notes aloud: the `speech-out` speaker in the
//! shape that the notes feed asks for.

use std::path::Path;
use std::sync::Arc;

use notes_feed_contract as feed;
use speech_out_adapters::{ProcessSpeaker, SpeakerConfig, load_voices};
use speech_out_contract::{Speaker, SpeechError, SpeechEvent};

use crate::looks;

/// Gives a speaker of `speech-out` to the notes feed.
struct FeedSpeaker(Arc<dyn Speaker>);

fn feed_event(event: SpeechEvent) -> feed::SpeechEvent {
    match event {
        SpeechEvent::Started => feed::SpeechEvent::Started,
        SpeechEvent::Sentence { index, count } => feed::SpeechEvent::Sentence { index, count },
        SpeechEvent::Finished => feed::SpeechEvent::Finished,
        SpeechEvent::Failed(reason) => feed::SpeechEvent::Failed(reason),
    }
}

fn feed_error(error: SpeechError) -> feed::SpeechError {
    match error {
        SpeechError::NotAvailable => feed::SpeechError::NotAvailable,
        SpeechError::Failed(reason) => feed::SpeechError::Failed(reason),
    }
}

impl feed::Speaker for FeedSpeaker {
    fn speak(
        &self,
        text: &str,
        language: &str,
        events: Box<dyn Fn(feed::SpeechEvent) + Send>,
    ) -> Result<(), feed::SpeechError> {
        self.0
            .speak(
                text,
                language,
                Box::new(move |event| events(feed_event(event))),
            )
            .map_err(feed_error)
    }

    fn stop(&self) {
        self.0.stop();
    }
}

/// The speaker of the running bundle. It is `None` outside a bundle, or if
/// the voices, the worker or the runtime are missing: the feed then shows no
/// play button.
pub(crate) fn bundle_speaker() -> Option<Arc<dyn feed::Speaker>> {
    let exe = std::env::current_exe().ok()?;
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    speaker_in(
        &macos.join("tts-worker"),
        &contents.join("Frameworks"),
        &contents.join("Resources/models"),
    )
}

fn speaker_in(worker: &Path, frameworks: &Path, models: &Path) -> Option<Arc<dyn feed::Speaker>> {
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
        Ok(speaker) => {
            let speaker: Arc<dyn Speaker> = Arc::new(speaker);
            Some(Arc::new(FeedSpeaker(speaker)))
        }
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

    #[test]
    fn events_and_errors_keep_their_meaning() {
        assert_eq!(
            feed_event(SpeechEvent::Sentence { index: 1, count: 3 }),
            feed::SpeechEvent::Sentence { index: 1, count: 3 }
        );
        assert_eq!(
            feed_error(SpeechError::Failed("x".to_owned())),
            feed::SpeechError::Failed("x".to_owned())
        );
    }
}
