//! The worker side: serve speech requests with any [`Synthesizer`].

use std::io::{self, Read, Write};
use std::sync::mpsc;
use std::thread;

use speech_out::split_sentences;
use speech_out_contract::{SpeechError, Synthesizer};

use crate::framing::{Reply, Request, VoiceFiles, read_request, write_reply};

/// What the worker does after a sentence: go on, or drop the speech.
enum Next {
    Go,
    Stop,
    Replace(Request),
}

/// An engine that can take voices while it runs.
pub trait VoiceHost: Synthesizer {
    /// Load a voice. It replaces the voice of the same language.
    ///
    /// # Errors
    ///
    /// Returns a text for a person if the voice does not load.
    fn add_voice(&mut self, voice: VoiceFiles) -> Result<(), String>;
}

/// Serve speech on `input` and `output` until the app closes `input`.
/// `start` builds the engine with no voice. The app sends each voice with a
/// load request before the first speech in its language.
///
/// # Errors
///
/// Returns an error if a pipe fails.
pub fn serve(
    mut input: impl Read + Send + 'static,
    output: &mut impl Write,
    start: impl FnOnce() -> Result<Box<dyn VoiceHost>, String>,
) -> io::Result<()> {
    let mut engine = match start() {
        Ok(engine) => engine,
        Err(reason) => return write_reply(output, &Reply::Failed(reason)),
    };
    write_reply(output, &Reply::Ready)?;
    // A reader thread lets the worker see a cancel between two sentences.
    let (requests, incoming) = mpsc::channel();
    let reader = thread::Builder::new()
        .name("speech-worker-input".to_owned())
        .spawn(move || {
            while let Ok(Some(request)) = read_request(&mut input) {
                if requests.send(request).is_err() {
                    return;
                }
            }
        })?;
    let mut pending: Option<Request> = None;
    loop {
        let request = match pending.take() {
            Some(request) => request,
            None => match incoming.recv() {
                Ok(request) => request,
                Err(_) => break,
            },
        };
        match request {
            Request::Speak { id, language, text } => {
                pending = speak(engine.as_mut(), &incoming, output, id, &language, &text)?;
            }
            Request::Load(voice) => {
                if let Err(reason) = engine.add_voice(voice) {
                    write_reply(output, &Reply::Failed(reason))?;
                    break;
                }
                // The app waits for this reply to know that the voice is loaded.
                write_reply(output, &Reply::Ready)?;
            }
            Request::Cancel => {}
        }
    }
    // The reader ends when the app closes the pipe.
    drop(reader);
    Ok(())
}

fn speak(
    engine: &mut dyn VoiceHost,
    incoming: &mpsc::Receiver<Request>,
    output: &mut impl Write,
    id: u64,
    language: &str,
    text: &str,
) -> io::Result<Option<Request>> {
    let sentences = split_sentences(text);
    let count = u32::try_from(sentences.len()).unwrap_or(u32::MAX);
    for (index, sentence) in sentences.iter().enumerate() {
        match check(incoming) {
            Next::Go => {}
            Next::Stop => break,
            Next::Replace(request) => return Ok(Some(request)),
        }
        let audio = match engine.synthesize(sentence, language) {
            Ok(audio) => audio,
            Err(error) => {
                let reason = match error {
                    SpeechError::NotAvailable => format!("no voice for {language}"),
                    SpeechError::Failed(reason) => reason,
                };
                write_reply(output, &Reply::Failed(reason))?;
                break;
            }
        };
        write_reply(
            output,
            &Reply::Sentence {
                id,
                index: u32::try_from(index).unwrap_or(u32::MAX),
                count,
            },
        )?;
        write_reply(
            output,
            &Reply::Audio {
                id,
                rate: audio.sample_rate,
                samples: audio.samples,
            },
        )?;
    }
    write_reply(output, &Reply::Done { id })?;
    Ok(None)
}

fn check(incoming: &mpsc::Receiver<Request>) -> Next {
    match incoming.try_recv() {
        Ok(Request::Cancel) => Next::Stop,
        Ok(request @ (Request::Speak { .. } | Request::Load(_))) => Next::Replace(request),
        Err(_) => Next::Go,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use speech_out_contract::Audio;

    use super::*;
    use crate::framing::{read_reply, write_request};

    struct Beep;

    impl Synthesizer for Beep {
        fn languages(&self) -> Vec<String> {
            vec!["en".to_owned()]
        }

        fn synthesize(&mut self, sentence: &str, language: &str) -> Result<Audio, SpeechError> {
            if language != "en" {
                return Err(SpeechError::NotAvailable);
            }
            Ok(Audio {
                sample_rate: 8_000,
                samples: vec![0.5; sentence.len()],
            })
        }
    }

    impl VoiceHost for Beep {
        fn add_voice(&mut self, voice: VoiceFiles) -> Result<(), String> {
            if voice.model.is_empty() {
                return Err("bad voice".to_owned());
            }
            Ok(())
        }
    }

    fn run(requests: &[Request]) -> Vec<Reply> {
        let mut input = Vec::new();
        for request in requests {
            write_request(&mut input, request).unwrap();
        }
        let mut output = Vec::new();
        serve(Cursor::new(input), &mut output, || Ok(Box::new(Beep))).unwrap();
        let mut replies = Vec::new();
        let mut cursor = Cursor::new(output);
        while let Ok(reply) = read_reply(&mut cursor) {
            replies.push(reply);
        }
        replies
    }

    fn speak(id: u64, language: &str, text: &str) -> Request {
        Request::Speak {
            id,
            language: language.to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn a_speech_gives_each_sentence_then_done() {
        let replies = run(&[speak(1, "en", "One. Two.")]);
        assert_eq!(
            replies,
            vec![
                Reply::Ready,
                Reply::Sentence {
                    id: 1,
                    index: 0,
                    count: 2
                },
                Reply::Audio {
                    id: 1,
                    rate: 8_000,
                    samples: vec![0.5; 4]
                },
                Reply::Sentence {
                    id: 1,
                    index: 1,
                    count: 2
                },
                Reply::Audio {
                    id: 1,
                    rate: 8_000,
                    samples: vec![0.5; 4]
                },
                Reply::Done { id: 1 },
            ]
        );
    }

    #[test]
    fn a_language_with_no_voice_fails_the_speech() {
        let replies = run(&[speak(2, "xx", "Hello.")]);
        assert_eq!(
            replies,
            vec![
                Reply::Ready,
                Reply::Failed("no voice for xx".to_owned()),
                Reply::Done { id: 2 },
            ]
        );
    }

    #[test]
    fn each_load_is_confirmed_when_the_voice_is_ready() {
        let good = Request::Load(VoiceFiles {
            language: "en".to_owned(),
            config: Vec::new(),
            model: vec![1],
            voice: "v".to_owned(),
            extra: Vec::new(),
        });
        let replies = run(&[good, speak(1, "en", "One.")]);
        assert_eq!(replies[..2], [Reply::Ready, Reply::Ready]);
    }

    #[test]
    fn a_load_failure_is_reported_and_ends_the_worker() {
        let bad = Request::Load(VoiceFiles {
            language: "en".to_owned(),
            config: Vec::new(),
            model: Vec::new(),
            voice: String::new(),
            extra: Vec::new(),
        });
        let replies = run(&[bad, speak(1, "en", "Hello.")]);
        assert_eq!(
            replies,
            vec![Reply::Ready, Reply::Failed("bad voice".to_owned())]
        );
    }

    #[test]
    fn a_start_failure_is_reported() {
        let mut input = Vec::new();
        write_request(&mut input, &Request::Cancel).unwrap();
        let mut output = Vec::new();
        serve(Cursor::new(input), &mut output, || {
            Err("no runtime".to_owned())
        })
        .unwrap();
        assert_eq!(
            read_reply(&mut Cursor::new(output)).unwrap(),
            Reply::Failed("no runtime".to_owned())
        );
    }
}
