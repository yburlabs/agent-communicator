//! The app side of the protocol: a recognizer that runs in a worker process.

use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use dictation_contract::{
    DictationError, EngineInfo, RecognitionSession, Recognizer, TranscriptEvent,
};

use crate::framing::{read_reply, write_finish, write_frames, write_init};
use crate::wire::{Reply, reply_events};

/// The macOS tool that starts a program under a `QoS` clamp.
const TASKPOLICY: &str = "/usr/sbin/taskpolicy";

fn failed(error: &io::Error) -> DictationError {
    DictationError::Failed(error.to_string())
}

/// One session over a pair of pipes.
struct Link<R, W> {
    reader: R,
    writer: W,
}

impl<R: BufRead, W: Write> Link<R, W> {
    /// Send the init message and wait until the worker is ready.
    fn open(reader: R, mut writer: W, model: &[u8], vad: &[u8]) -> Result<Self, DictationError> {
        write_init(&mut writer, model, vad).map_err(|e| failed(&e))?;
        let mut link = Self { reader, writer };
        match link.read()? {
            Reply::Ready => Ok(link),
            Reply::Failed { reason } => Err(DictationError::Unavailable(reason)),
            Reply::Events { .. } => Err(DictationError::Failed(
                "the worker spoke out of turn".to_owned(),
            )),
        }
    }

    fn read(&mut self) -> Result<Reply, DictationError> {
        read_reply(&mut self.reader).map_err(|e| failed(&e))
    }

    fn events(&mut self) -> Result<Vec<TranscriptEvent>, DictationError> {
        match self.read()? {
            Reply::Events { events } => Ok(reply_events(events)),
            Reply::Failed { reason } => Err(DictationError::Failed(reason)),
            Reply::Ready => Err(DictationError::Failed(
                "the worker spoke out of turn".to_owned(),
            )),
        }
    }

    fn push(&mut self, frames: &[f32]) -> Result<Vec<TranscriptEvent>, DictationError> {
        write_frames(&mut self.writer, frames).map_err(|e| failed(&e))?;
        self.events()
    }

    fn finish(&mut self) -> Result<Vec<TranscriptEvent>, DictationError> {
        write_finish(&mut self.writer).map_err(|e| failed(&e))?;
        self.events()
    }
}

/// A session with a running worker. Dropping it ends the worker.
struct ProcessSession {
    link: Link<BufReader<ChildStdout>, ChildStdin>,
    child: Child,
}

impl RecognitionSession for ProcessSession {
    fn push(&mut self, frames: &[f32]) -> Result<Vec<TranscriptEvent>, DictationError> {
        self.link.push(frames)
    }

    fn finish(&mut self) -> Result<Vec<TranscriptEvent>, DictationError> {
        self.link.finish()
    }
}

impl Drop for ProcessSession {
    fn drop(&mut self) {
        // The worker may have ended by itself, so a failed kill is fine.
        drop(self.child.kill());
        drop(self.child.wait());
    }
}

/// A [`Recognizer`] that starts a worker process for each session. A crash
/// of the engine ends the session, not the app.
#[derive(Debug)]
pub struct ProcessRecognizer {
    worker: PathBuf,
    model: PathBuf,
    vad: PathBuf,
    info: EngineInfo,
}

impl ProcessRecognizer {
    /// `worker` is the executable. `model` and `vad` are the files that the
    /// worker gets over its stdin.
    #[must_use]
    pub const fn new(worker: PathBuf, model: PathBuf, vad: PathBuf, info: EngineInfo) -> Self {
        Self {
            worker,
            model,
            vad,
            info,
        }
    }
}

impl Recognizer for ProcessRecognizer {
    fn info(&self) -> EngineInfo {
        self.info.clone()
    }

    fn start_session(&mut self) -> Result<Box<dyn RecognitionSession>, DictationError> {
        let model = fs::read(&self.model)
            .map_err(|e| DictationError::Unavailable(format!("model: {e}")))?;
        let vad =
            fs::read(&self.vad).map_err(|e| DictationError::Unavailable(format!("vad: {e}")))?;
        // taskpolicy replaces itself with the worker, so the worker runs at the
        // utility QoS class and never slows the UI.
        let mut child = Command::new(TASKPOLICY)
            .args(["-c", "utility"])
            .arg(&self.worker)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| DictationError::Unavailable(format!("worker: {e}")))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            drop(child.kill());
            return Err(DictationError::Failed("the worker has no pipes".to_owned()));
        };
        match Link::open(BufReader::new(stdout), stdin, &model, &vad) {
            Ok(link) => Ok(Box::new(ProcessSession { link, child })),
            Err(error) => {
                drop(child.kill());
                drop(child.wait());
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::framing::write_reply;
    use crate::wire::events_reply;

    fn replies(list: &[Reply]) -> Cursor<Vec<u8>> {
        let mut bytes = Vec::new();
        for reply in list {
            write_reply(&mut bytes, reply).unwrap();
        }
        Cursor::new(bytes)
    }

    #[test]
    fn a_link_sends_audio_and_reads_events() {
        let partial = TranscriptEvent::Partial {
            text: "hi".to_owned(),
        };
        let reader = replies(&[
            Reply::Ready,
            events_reply(std::slice::from_ref(&partial)),
            events_reply(&[]),
        ]);
        let mut sent = Vec::new();
        let mut link = Link::open(reader, &mut sent, b"m", b"v").unwrap();
        assert_eq!(link.push(&[0.5]).unwrap(), vec![partial], "events");
        assert!(link.finish().unwrap().is_empty(), "no last events");
        assert!(!sent.is_empty(), "the link wrote to the worker");
    }

    #[test]
    fn a_load_failure_means_unavailable() {
        let reader = replies(&[Reply::Failed {
            reason: "bad model".to_owned(),
        }]);
        let result = Link::open(reader, Vec::new(), b"m", b"v");
        assert_eq!(
            result.err(),
            Some(DictationError::Unavailable("bad model".to_owned())),
            "unavailable"
        );
    }

    #[test]
    fn replies_out_of_turn_fail() {
        let early = replies(&[Reply::Events { events: Vec::new() }]);
        assert!(
            Link::open(early, Vec::new(), b"m", b"v").is_err(),
            "events before ready"
        );
        let wrong = replies(&[
            Reply::Ready,
            Reply::Ready,
            Reply::Failed {
                reason: "boom".to_owned(),
            },
        ]);
        let mut link = Link::open(wrong, Vec::new(), b"m", b"v").unwrap();
        assert!(link.push(&[0.0]).is_err(), "ready instead of events");
        assert_eq!(
            link.finish().err(),
            Some(DictationError::Failed("boom".to_owned())),
            "worker failure"
        );
        assert!(link.push(&[0.0]).is_err(), "closed pipe");
    }

    #[test]
    fn a_missing_file_or_worker_is_unavailable() {
        let info = EngineInfo {
            engine: "e".to_owned(),
            model: "m".to_owned(),
            model_sha256: "s".to_owned(),
        };
        let mut recognizer = ProcessRecognizer::new(
            PathBuf::from("/nonexistent/worker"),
            PathBuf::from("/nonexistent/model"),
            PathBuf::from("/nonexistent/vad"),
            info.clone(),
        );
        assert_eq!(recognizer.info(), info, "info");
        assert!(
            matches!(
                recognizer.start_session(),
                Err(DictationError::Unavailable(_))
            ),
            "no model"
        );
    }
}
