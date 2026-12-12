//! The remote control of a test copy: `live-audio` drives the copy with files.
//!
//! Only a test copy has it, and only if `AGENT_COMMUNICATOR_REMOTE` names a
//! folder (see `test_copy`). Each command is a file in that folder. The copy
//! runs it, logs `remote <command> done` in `voice.log` and renames the file
//! to `.done`:
//!
//! - `listen`: start to listen, as the first click does.
//! - `stop`: stop to listen, and wait until every channel is closed.
//! - `say`: read the text of the file aloud with the app's speaker.
//! - `signal`: tell the satellite the happening that the file names, with
//!   no audio: `listening`, `quiet`, `heard`, `turn`, `busy`, `note`,
//!   `nothing` or `failed`. A profile of the motions uses it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use notes_feed_contract::{ActivitySink, Happening};
use speech_out_contract::{Speaker, SpeechEvent};

use crate::voice::Voice;
use crate::voice_log::trace;

/// How often the copy looks for a new command.
const STEP: Duration = Duration::from_millis(100);

/// A command of the remote control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    Listen,
    Stop,
    Say(String),
    Signal(Happening),
}

/// The happening that `name` names, for the `signal` command.
fn happening(name: &str) -> Option<Happening> {
    Some(match name {
        "listening" => Happening::ListeningStarted,
        "quiet" => Happening::ListeningStopped,
        "heard" => Happening::Heard,
        "turn" => Happening::Committed,
        "busy" => Happening::BatchSent,
        "note" => Happening::BatchWrote { notes: Vec::new() },
        "nothing" => Happening::BatchNothing,
        "failed" => Happening::BatchFailed,
        _ => return None,
    })
}

/// The command in the file `name` with the text `text`, if it is one.
pub(crate) fn command(name: &str, text: &str) -> Option<Command> {
    match name {
        "listen" => Some(Command::Listen),
        "stop" => Some(Command::Stop),
        "say" => Some(Command::Say(text.trim().to_owned())),
        "signal" => happening(text.trim()).map(Command::Signal),
        _ => None,
    }
}

/// What the copy can do for the remote control.
pub(crate) struct Parts {
    pub voice: Arc<Voice>,
    pub speaker: Option<Arc<dyn Speaker>>,
    pub sink: Arc<dyn ActivitySink>,
}

/// Run each command that appears in `dir`, on a thread of its own.
pub(crate) fn serve(dir: PathBuf, parts: Parts) {
    let spawned = thread::Builder::new()
        .name("remote".to_owned())
        .spawn(move || {
            trace(&format!("remote ready pid {}", std::process::id()));
            loop {
                for name in ["listen", "stop", "say", "signal"] {
                    run_file(&dir.join(name), name, &parts);
                }
                thread::sleep(STEP);
            }
        });
    if let Err(error) = spawned {
        trace(&format!("remote failed to start: {error}"));
    }
}

/// Run the command in `path`, if the file exists, and mark it done.
fn run_file(path: &Path, name: &str, parts: &Parts) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let mut done = path.as_os_str().to_owned();
    done.push(".done");
    if std::fs::rename(path, &done).is_err() {
        // A file that cannot be moved would run again and again.
        trace(&format!("remote cannot move {}", path.display()));
        return;
    }
    if let Some(command) = command(name, &text) {
        run(&command, parts);
        trace(&format!("remote {name} done"));
    }
}

fn run(command: &Command, parts: &Parts) {
    match command {
        Command::Listen => parts.voice.start(),
        Command::Signal(happening) => parts.sink.tell(happening.clone()),
        Command::Stop => parts.voice.shutdown(),
        Command::Say(text) => {
            let Some(speaker) = &parts.speaker else {
                trace("remote has no speaker");
                return;
            };
            let spoken = speaker.speak(
                text,
                "en",
                Box::new(|event| {
                    if matches!(event, SpeechEvent::Finished | SpeechEvent::Failed(_)) {
                        trace(&format!("remote speech ended: {event:?}"));
                    }
                }),
            );
            if let Err(error) = spoken {
                trace(&format!("remote speech failed: {error}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_name_is_the_command() {
        assert_eq!(command("listen", ""), Some(Command::Listen));
        assert_eq!(command("stop", "x"), Some(Command::Stop));
        assert_eq!(
            command("say", " hello there\n"),
            Some(Command::Say("hello there".to_owned()))
        );
        assert_eq!(command("quit", ""), None);
        assert_eq!(
            command("signal", "turn\n"),
            Some(Command::Signal(Happening::Committed))
        );
        assert_eq!(command("signal", "dance"), None);
    }
}
