//! The worker runs the speech engine in its own process, with no network
//! and no files (see `worker.entitlements`). The app writes the model bytes
//! and the audio to its stdin and reads the events from its stdout, as
//! `dictation_adapters::framing` says. A new engine is a new worker with
//! the same protocol.

use std::io::{self, Read};
use std::process::ExitCode;
use std::time::Instant;

use dictation_adapters::{Engine, serve};
use dictation_contract::{TranscriptEvent, Word};
use flate2::read::GzDecoder;
use tinyasr::{Event, Files, Models, Options, Session};

/// The languages to recognize. With more than one, every full pass runs in
/// each language, so the list stays short.
const LANGUAGES: [&str; 2] = ["ru", "en"];

fn words(words: &[tinyasr::Word]) -> Vec<Word> {
    words
        .iter()
        .map(|w| Word {
            text: w.text.clone(),
            start: f64::from(w.start),
            end: f64::from(w.end),
        })
        .collect()
}

fn text(words: &[tinyasr::Word]) -> String {
    words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Turn an event of the engine into an event of the contract.
fn map_event(event: Event) -> TranscriptEvent {
    match event {
        Event::Commit(list) => TranscriptEvent::Commit {
            words: words(&list),
        },
        Event::Replace(list) => TranscriptEvent::Replace {
            words: words(&list),
        },
        Event::Partial { open, tail } => TranscriptEvent::Partial {
            text: text(&[open, tail].concat()),
        },
        Event::Language(code) => TranscriptEvent::Language { code },
        Event::Eou { at, p } => TranscriptEvent::EndOfTurn {
            at: f64::from(at),
            probability: p,
        },
    }
}

struct Tiny {
    session: Session<'static>,
}

impl Engine for Tiny {
    fn push(&mut self, frames: &[f32]) -> Vec<TranscriptEvent> {
        self.session
            .push(frames)
            .into_iter()
            .map(map_event)
            .collect()
    }

    fn finish(&mut self) -> Vec<TranscriptEvent> {
        self.session.finish().into_iter().map(map_event).collect()
    }
}

fn gunzip(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    GzDecoder::new(bytes)
        .read_to_end(&mut out)
        .map_err(|e| format!("gzip: {e}"))?;
    Ok(out)
}

fn load(model_gz: &[u8], vad_gz: &[u8]) -> Result<Box<dyn Engine>, String> {
    let asr = gunzip(model_gz)?;
    let vad = gunzip(vad_gz)?;
    let models = Models::load(Files {
        asr: &asr,
        vad: &vad,
    })
    .map_err(str::to_owned)?;
    // The worker serves one session and exits, so the models live as long as the process.
    let models: &'static Models = Box::leak(Box::new(models));
    let start = Instant::now();
    let options = Options {
        start_lang: LANGUAGES[0].to_owned(),
        clock: Some(Box::new(move || start.elapsed().as_secs_f64())),
        ..Options::default()
    };
    Ok(Box::new(Tiny {
        session: Session::new(models, &LANGUAGES, options),
    }))
}

/// Serve one session on stdin and stdout.
pub fn run() -> ExitCode {
    let served = serve(&mut io::stdin().lock(), &mut io::stdout().lock(), load);
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, start: f32, end: f32) -> tinyasr::Word {
        tinyasr::Word {
            text: text.to_owned(),
            start,
            end,
            join: false,
        }
    }

    #[test]
    fn engine_events_map_to_contract_events() {
        assert_eq!(
            map_event(Event::Commit(vec![word("Hi.", 0.5, 1.0)])),
            TranscriptEvent::Commit {
                words: vec![Word {
                    text: "Hi.".to_owned(),
                    start: 0.5,
                    end: 1.0
                }]
            },
            "commit"
        );
        assert_eq!(
            map_event(Event::Replace(vec![word("Yo.", 0.0, 0.5)])),
            TranscriptEvent::Replace {
                words: vec![Word {
                    text: "Yo.".to_owned(),
                    start: 0.0,
                    end: 0.5
                }]
            },
            "replace"
        );
        assert_eq!(
            map_event(Event::Partial {
                open: vec![word("a", 0.0, 0.1)],
                tail: vec![word("b", 0.1, 0.2)]
            }),
            TranscriptEvent::Partial {
                text: "a b".to_owned()
            },
            "partial"
        );
        assert_eq!(
            map_event(Event::Language("ru".to_owned())),
            TranscriptEvent::Language {
                code: "ru".to_owned()
            },
            "language"
        );
        assert_eq!(
            map_event(Event::Eou { at: 2.0, p: 0.75 }),
            TranscriptEvent::EndOfTurn {
                at: 2.0,
                probability: 0.75
            },
            "end of turn"
        );
    }

    #[test]
    fn a_bad_model_fails_to_load() {
        assert!(load(b"not gzip", b"not gzip").is_err(), "not gzip");
        let empty = {
            use flate2::{Compression, write::GzEncoder};
            use std::io::Write;
            let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
            enc.write_all(b"junk").unwrap();
            enc.finish().unwrap()
        };
        assert!(load(&empty, &empty).is_err(), "not a model");
    }
}
