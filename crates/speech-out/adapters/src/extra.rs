//! Voices of other engines, which the app downloads on request.
//!
//! [`PackSpeaker`] runs the speech worker on the files of a model of the
//! registry once they are on this Mac. [`EngineSwitch`](crate::EngineSwitch) sees only the
//! [`ExtraSpeaker`] trait, so a new downloaded engine is a new implementation.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use model_registry_contract::{Entry, ModelStore};
use speech_out::{ExtraVoice, Voice};
use speech_out_contract::{SpeechError, SpeechHandler};

use crate::catalog::{VoiceSource, voices_of};
use crate::speaker::{Done, WarmState};
use crate::speaker::{ProcessSpeaker, SpeakerConfig};

/// An engine whose voices can be missing from this Mac.
pub trait ExtraSpeaker: Send + Sync {
    /// The name of the engine, such as `vosk`.
    fn engine(&self) -> &str;

    /// The voices that can read now. It is empty until the files are on this Mac.
    fn voices(&self) -> Vec<ExtraVoice>;

    /// Read `text` with `voice`.
    ///
    /// # Errors
    ///
    /// Returns [`SpeechError::NotAvailable`] if the files are not there.
    fn speak(
        &self,
        voice: &str,
        text: &str,
        language: &str,
        events: SpeechHandler,
    ) -> Result<(), SpeechError>;

    /// Start the worker and load `voice` now, so the next speech starts at once.
    /// It does nothing if the files are not there.
    fn warm(&self, voice: &str, language: &str) {
        self.warm_then(voice, language, None);
    }

    /// As [`Self::warm`], and `done` runs on another thread when the worker
    /// holds the voice (`true`) or cannot load it (`false`).
    fn warm_then(&self, voice: &str, language: &str, done: Option<Done>);

    /// How ready the worker is to speak `voice`. It is `Cold` until the worker
    /// starts, and again after it ends.
    fn warm_state(&self, voice: &str, language: &str) -> WarmState;

    /// Stop the speech now.
    fn stop(&self);

    /// Let go of the worker, for example before the files are removed.
    fn release(&self);
}

/// Names the files of a ready pack: the config, the model and more.
pub type Files = fn(&Path) -> (PathBuf, PathBuf, Vec<(String, PathBuf)>);

/// What a [`PackSpeaker`] needs.
#[derive(Debug)]
pub struct PackSpec {
    /// The name of the engine.
    pub engine: String,
    /// The id of the entry in the model store that holds the files.
    pub model: String,
    /// The languages that the voices speak.
    pub languages: Vec<String>,
    /// The voices, each with its language, or empty for all `languages`.
    pub voices: Vec<(String, String)>,
    /// The speech worker executable.
    pub worker: PathBuf,
    /// The ONNX Runtime library.
    pub runtime: PathBuf,
    /// The arguments after the runtime, which tell the worker which engine to run.
    pub arguments: Vec<String>,
    /// The worker reads the files itself, so the app sends it a path.
    pub by_path: bool,
    /// Where the files are inside the folder of the pack.
    pub files: Files,
    /// If set, each voice of this entry has its own files, as `voices_of` finds them.
    pub voice_files: Option<Entry>,
}

/// Runs the speech worker on the files of a downloaded pack. The worker starts
/// at the first speech, after the pack is ready.
pub struct PackSpeaker {
    spec: PackSpec,
    store: Arc<dyn ModelStore>,
    speaker: Mutex<Option<Arc<ProcessSpeaker>>>,
}

impl std::fmt::Debug for PackSpeaker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PackSpeaker")
            .field("engine", &self.spec.engine)
            .finish_non_exhaustive()
    }
}

impl PackSpeaker {
    /// A speaker for `spec`. Nothing runs until the first speech.
    #[must_use]
    pub const fn new(spec: PackSpec, store: Arc<dyn ModelStore>) -> Self {
        Self {
            spec,
            store,
            speaker: Mutex::new(None),
        }
    }

    fn speaker(&self) -> Result<Arc<ProcessSpeaker>, SpeechError> {
        let running = self
            .speaker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(running) = running {
            return Ok(running);
        }
        let folder = self
            .store
            .folder(&self.spec.model)
            .ok_or(SpeechError::NotAvailable)?;
        let sources = self.spec.voice_files.as_ref().map_or_else(
            || {
                let (config, model, extra) = (self.spec.files)(&folder);
                self.spec
                    .languages
                    .iter()
                    .map(|language| VoiceSource {
                        voice: Voice {
                            engine: self.spec.engine.clone(),
                            name: self.spec.engine.clone(),
                            language: language.clone(),
                        },
                        config: config.clone(),
                        model: model.clone(),
                        extra: extra.clone(),
                        by_path: self.spec.by_path,
                    })
                    .collect()
            },
            |entry| voices_of(entry, &folder),
        );
        let speaker = Arc::new(
            ProcessSpeaker::new(SpeakerConfig {
                worker: self.spec.worker.clone(),
                runtime: self.spec.runtime.clone(),
                voices: sources,
                args: self
                    .spec
                    .arguments
                    .iter()
                    .map(|argument| {
                        if argument == "@folder@" {
                            folder.clone().into_os_string()
                        } else {
                            OsString::from(argument)
                        }
                    })
                    .collect(),
            })
            .map_err(SpeechError::Failed)?,
        );
        let mut held = self.speaker.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(Arc::clone(held.get_or_insert(speaker)))
    }
}

impl ExtraSpeaker for PackSpeaker {
    fn engine(&self) -> &str {
        &self.spec.engine
    }

    fn voices(&self) -> Vec<ExtraVoice> {
        if self.store.folder(&self.spec.model).is_none() {
            return Vec::new();
        }
        self.spec
            .voices
            .iter()
            .flat_map(|(voice, own)| {
                let own = std::slice::from_ref(own);
                let languages = if own.iter().all(String::is_empty) {
                    self.spec.languages.as_slice()
                } else {
                    own
                };
                languages.iter().map(|language| ExtraVoice {
                    engine: self.spec.engine.clone(),
                    voice: voice.clone(),
                    language: language.clone(),
                })
            })
            .collect()
    }

    fn speak(
        &self,
        voice: &str,
        text: &str,
        language: &str,
        events: SpeechHandler,
    ) -> Result<(), SpeechError> {
        self.speaker()?.speak_as(voice, text, language, events)
    }

    fn warm_then(&self, voice: &str, language: &str, done: Option<Done>) {
        match self.speaker() {
            Ok(speaker) => speaker.warm_then(voice, language, done),
            Err(_) => {
                if let Some(done) = done {
                    done(false);
                }
            }
        }
    }

    fn warm_state(&self, voice: &str, language: &str) -> WarmState {
        // No worker is built until the first warm-up: that is cold.
        self.speaker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(WarmState::Cold, |speaker| {
                speaker.warm_state(voice, language)
            })
    }

    fn stop(&self) {
        let speaker = self
            .speaker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(speaker) = speaker {
            speech_out_contract::Speaker::stop(speaker.as_ref());
        }
    }

    fn release(&self) {
        // Dropping the speaker ends its worker and its memory.
        drop(
            self.speaker
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
    }
}
