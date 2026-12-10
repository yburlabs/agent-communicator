//! The worker side of the protocol, for any speech engine.

use std::io::{self, Read, Write};

use dictation_contract::TranscriptEvent;

use crate::framing::{Message, read_init, read_message, write_reply};
use crate::wire::{Reply, events_reply};

/// A speech engine, as the worker runs it.
pub trait Engine {
    /// Give audio and get the events that follow.
    fn push(&mut self, frames: &[f32]) -> Vec<TranscriptEvent>;

    /// End the session and get the last events.
    fn finish(&mut self) -> Vec<TranscriptEvent>;
}

/// Serve one session. `load` builds the engine from the model bytes and the
/// VAD bytes, as the app sent them.
///
/// # Errors
///
/// Returns an error if a pipe fails.
pub fn serve(
    input: &mut impl Read,
    output: &mut impl Write,
    load: impl FnOnce(&[u8], &[u8]) -> Result<Box<dyn Engine>, String>,
) -> io::Result<()> {
    let (model, vad) = read_init(input)?;
    let mut engine = match load(&model, &vad) {
        Ok(engine) => engine,
        Err(reason) => return write_reply(output, &Reply::Failed { reason }),
    };
    drop((model, vad));
    write_reply(output, &Reply::Ready)?;
    loop {
        match read_message(input)? {
            Message::Frames(frames) => {
                write_reply(output, &events_reply(&engine.push(&frames)))?;
            }
            Message::Finish => return write_reply(output, &events_reply(&engine.finish())),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::framing::{read_reply, write_finish, write_frames, write_init};
    use crate::wire::reply_events;

    struct Echo;

    impl Engine for Echo {
        fn push(&mut self, frames: &[f32]) -> Vec<TranscriptEvent> {
            vec![TranscriptEvent::Partial {
                text: format!("{} samples", frames.len()),
            }]
        }

        fn finish(&mut self) -> Vec<TranscriptEvent> {
            vec![TranscriptEvent::Language {
                code: "en".to_owned(),
            }]
        }
    }

    #[test]
    fn serve_answers_each_message() {
        let mut input = Vec::new();
        write_init(&mut input, b"m", b"v").unwrap();
        write_frames(&mut input, &[0.0; 3]).unwrap();
        write_finish(&mut input).unwrap();
        let mut output = Vec::new();
        serve(&mut Cursor::new(input), &mut output, |m, v| {
            assert_eq!((m, v), (&b"m"[..], &b"v"[..]), "init bytes");
            Ok(Box::new(Echo))
        })
        .unwrap();
        let mut replies = Cursor::new(output);
        assert_eq!(read_reply(&mut replies).unwrap(), Reply::Ready, "ready");
        let Reply::Events { events } = read_reply(&mut replies).unwrap() else {
            panic!("events")
        };
        assert_eq!(
            reply_events(events),
            vec![TranscriptEvent::Partial {
                text: "3 samples".to_owned()
            }],
            "push events"
        );
        let Reply::Events { events: last } = read_reply(&mut replies).unwrap() else {
            panic!("events")
        };
        assert_eq!(
            reply_events(last),
            vec![TranscriptEvent::Language {
                code: "en".to_owned()
            }],
            "finish events"
        );
    }

    #[test]
    fn serve_reports_a_load_failure() {
        let mut input = Vec::new();
        write_init(&mut input, b"m", b"v").unwrap();
        let mut output = Vec::new();
        serve(&mut Cursor::new(input), &mut output, |_, _| {
            Err("bad model".to_owned())
        })
        .unwrap();
        assert_eq!(
            read_reply(&mut Cursor::new(output)).unwrap(),
            Reply::Failed {
                reason: "bad model".to_owned()
            },
            "failed"
        );
    }
}
