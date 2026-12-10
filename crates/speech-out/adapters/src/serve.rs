//! The worker side: serve speech requests with any [`Synthesizer`].

use std::io::{self, Read, Write};
use std::sync::mpsc;
use std::thread;

use speech_out::split_sentences;
use speech_out_contract::{SpeechError, Synthesizer};

use crate::framing::{Reply, Request, VoiceFiles, read_init, read_request, write_reply};

/// What the worker does after a sentence: go on, or drop the speech.
enum Next {
    Go,
    Stop,
    Replace(Request),
}

/// Serve speech on `input` and `output` until the app closes `input`.
/// `load` builds the engine from the voice files, as the app sent them.
///
/// # Errors
///
/// Returns an error if a pipe fails.
pub fn serve(
    mut input: impl Read + Send + 'static,
    output: &mut impl Write,
    load: impl FnOnce(Vec<VoiceFiles>) -> Result<Box<dyn Synthesizer>, String>,
) -> io::Result<()> {
    let voices = read_init(&mut input)?;
    let mut engine = match load(voices) {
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
        if let Request::Speak { id, language, text } = request {
            pending = speak(engine.as_mut(), &incoming, output, id, &language, &text)?;
        }
    }
    // The reader ends when the app closes the pipe.
    drop(reader);
    Ok(())
}

fn speak(
    engine: &mut dyn Synthesizer,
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
        Ok(request @ Request::Speak { .. }) => Next::Replace(request),
        Err(_) => Next::Go,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use speech_out_contract::Audio;

    use super::*;
    use crate::framing::{read_reply, write_init, write_request};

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

    fn run(requests: &[Request]) -> Vec<Reply> {
        let mut input = Vec::new();
        write_init(&mut input, &[]).unwrap();
        for request in requests {
            write_request(&mut input, request).unwrap();
        }
        let mut output = Vec::new();
        serve(Cursor::new(input), &mut output, |_| Ok(Box::new(Beep))).unwrap();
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
    fn a_load_failure_is_reported() {
        let mut input = Vec::new();
        write_init(&mut input, &[]).unwrap();
        let mut output = Vec::new();
        serve(Cursor::new(input), &mut output, |_| {
            Err("bad voice".to_owned())
        })
        .unwrap();
        assert_eq!(
            read_reply(&mut Cursor::new(output)).unwrap(),
            Reply::Failed("bad voice".to_owned())
        );
    }
}
