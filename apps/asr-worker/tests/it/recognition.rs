//! The model must recognize speech that `say` makes. A pull request that
//! changes the model or the engine must keep these tests green.

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::{Arc, Mutex, PoisonError};

    use dictation::TurnAssembler;
    use dictation_adapters::{FileAudioSource, ProcessRecognizer};
    use dictation_contract::{AudioSource, Channel, EngineInfo, Recognizer};

    fn models(file: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/models")
            .join(file)
    }

    /// Make a 16 kHz mono WAV with a macOS voice.
    fn say(voice: &str, text: &str, wav: &Path) {
        let status = Command::new("say")
            .args(["-v", voice, "-o"])
            .arg(wav)
            .args(["--data-format=LEF32@16000", text])
            .status()
            .unwrap();
        assert!(status.success(), "say failed for voice {voice}");
    }

    /// Recognize the file through the real worker process and return the text.
    fn recognize(wav: &Path) -> String {
        let info = EngineInfo {
            engine: "tinyasr".to_owned(),
            model: "en-ru-uk".to_owned(),
            model_sha256: String::new(),
        };
        let mut recognizer = ProcessRecognizer::new(
            // ASR_WORKER_BIN points at the signed, sandboxed worker in an app bundle.
            std::env::var_os("ASR_WORKER_BIN").map_or_else(
                || PathBuf::from(env!("CARGO_BIN_EXE_asr-worker")),
                PathBuf::from,
            ),
            models("en-ru-uk.tzf.gz"),
            models("silero_vad.onnx.gz"),
            info,
        );
        let session = Arc::new(Mutex::new(
            recognizer.start_session().expect("worker starts"),
        ));
        let assembler = Arc::new(Mutex::new(TurnAssembler::new(Channel::Input {
            device: "file".to_owned(),
        })));
        let turns = Arc::new(Mutex::new(Vec::new()));
        let (s, a, t) = (
            Arc::clone(&session),
            Arc::clone(&assembler),
            Arc::clone(&turns),
        );
        FileAudioSource::new(wav)
            .start(Box::new(move |frames| {
                let events = s
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(frames)
                    .expect("push");
                for event in events {
                    let turn = a.lock().unwrap_or_else(PoisonError::into_inner).push(event);
                    t.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend(turn);
                }
            }))
            .expect("file plays");
        let events = {
            let mut session = session.lock().unwrap();
            session.finish().expect("finish")
        };
        let mut tail: Vec<_> = {
            let mut assembler = assembler.lock().unwrap();
            let mut tail: Vec<_> = events
                .into_iter()
                .filter_map(|e| assembler.push(e))
                .collect();
            tail.extend(assembler.finish());
            tail
        };
        let mut all = std::mem::take(&mut *turns.lock().unwrap());
        all.append(&mut tail);
        all.iter()
            .map(|turn| turn.text.clone())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }

    #[test]
    #[ignore = "needs the models and the say command: mise run check:asr"]
    fn recognizes_russian() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("ru.wav");
        say(
            "Milena",
            "[[slnc 600]] Привет, это проверка распознавания речи.",
            &wav,
        );
        let text = recognize(&wav);
        for word in ["привет", "проверка", "речи"] {
            assert!(text.contains(word), "expected {word:?} in {text:?}");
        }
    }

    #[test]
    #[ignore = "needs the models and the say command: mise run check:asr"]
    fn recognizes_english() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("en.wav");
        say(
            "Samantha",
            "[[slnc 600]] Hello, this is a speech recognition test.",
            &wav,
        );
        let text = recognize(&wav);
        for word in ["hello", "speech", "test"] {
            assert!(text.contains(word), "expected {word:?} in {text:?}");
        }
    }
}
