//! The worker must turn text into sound in each shipped language.

#[cfg(test)]
mod tests {
    use std::io::BufReader;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::Instant;

    use speech_out_adapters::framing::{Reply, Request, VoiceFiles, read_reply, write_request};

    fn models(file: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/fixtures")
            .join(file)
    }

    fn voice(language: &str, name: &str) -> VoiceFiles {
        VoiceFiles {
            language: language.to_owned(),
            config: std::fs::read(models(&format!("{name}.onnx.json"))).unwrap(),
            model: std::fs::read(models(&format!("{name}.onnx"))).unwrap(),
            voice: String::new(),
            extra: Vec::new(),
        }
    }

    /// Speak `text` through the real worker: the sentence count, the seconds of
    /// sound and the seconds that the worker took.
    fn speak(language: &str, text: &str) -> (usize, f64, f64) {
        let mut child = Command::new(
            // TTS_WORKER_BIN points at the signed, sandboxed worker in an app bundle.
            std::env::var_os("TTS_WORKER_BIN").map_or_else(
                || PathBuf::from(env!("CARGO_BIN_EXE_tts-worker")),
                PathBuf::from,
            ),
        )
        .arg(std::env::var_os("ORT_DYLIB_PATH").map_or_else(
            || {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target/runtime/libonnxruntime.1.32.0.dylib")
            },
            PathBuf::from,
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("worker starts");
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        assert_eq!(read_reply(&mut stdout).unwrap(), Reply::Ready, "loads");
        let name = if language == "ru" {
            "ru_RU-dmitri-medium"
        } else {
            "en_US-joe-medium"
        };
        write_request(&mut stdin, &Request::Load(voice(language, name))).unwrap();
        let start = Instant::now();
        write_request(
            &mut stdin,
            &Request::Speak {
                id: 1,
                language: language.to_owned(),
                text: text.to_owned(),
            },
        )
        .unwrap();
        let (mut sentences, mut seconds) = (0, 0.0);
        loop {
            match read_reply(&mut stdout).unwrap() {
                Reply::Sentence { .. } => sentences += 1,
                Reply::Audio { rate, samples, .. } => {
                    let peak = samples.iter().fold(0.0_f32, |p, s| p.max(s.abs()));
                    assert!(peak > 0.05, "the sound is not silent: peak {peak}");
                    seconds += f64::from(u32::try_from(samples.len()).unwrap()) / f64::from(rate);
                }
                Reply::Done { id } => {
                    assert_eq!(id, 1, "done");
                    break;
                }
                // The worker confirms the load with `Ready`.
                Reply::Ready => {}
                other @ Reply::Failed(_) => panic!("unexpected reply {other:?}"),
            }
        }
        let took = start.elapsed().as_secs_f64();
        drop(stdin);
        child.wait().unwrap();
        (sentences, seconds, took)
    }

    #[test]
    #[ignore = "needs the models: mise run check:asr"]
    fn speaks_russian() {
        let (sentences, seconds, took) = speak(
            "ru",
            "Сегодня облачно, около пяти градусов. Не забудьте взять зонт.",
        );
        assert_eq!(sentences, 2, "two sentences");
        assert!(seconds > 3.0, "{seconds} s of sound");
        eprintln!(
            "ru: {seconds:.2} s of sound in {took:.2} s, RTF {:.3}",
            took / seconds
        );
    }

    #[test]
    #[ignore = "needs the models: mise run check:asr"]
    fn speaks_english() {
        let (sentences, seconds, took) = speak(
            "en",
            "Today it is cloudy, about five degrees. Do not forget your umbrella.",
        );
        assert_eq!(sentences, 2, "two sentences");
        assert!(seconds > 3.0, "{seconds} s of sound");
        eprintln!(
            "en: {seconds:.2} s of sound in {took:.2} s, RTF {:.3}",
            took / seconds
        );
    }
}
