//! The public contract of the `note-taker` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::fmt;
use std::time::Duration;

/// The name under which the note taker reads the journal. Its cursor has this name.
pub const CONSUMER: &str = "note-taker";

/// What the note taker needs from the machine before it can run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    /// The agent program is not on this Mac.
    NotInstalled,
    /// The agent program has no login.
    NotLoggedIn,
    /// The agent program can start.
    Ready,
}

/// Why the note taker waits before it works again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PauseReason {
    /// The account hit a limit, or the service is busy.
    RateLimited,
    /// The agent stopped and the app waits before it starts it again.
    Restarting,
}

/// What the note taker does now. The menu shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentState {
    /// The user did not turn it on.
    Off,
    /// The user turned it on, and has not agreed to the terms yet.
    NeedsConsent,
    /// The agent program is not on this Mac.
    NotInstalled,
    /// The agent program has no login.
    NotLoggedIn,
    /// The agent program works on the turns.
    Running,
    /// The agent program waits.
    Paused {
        /// Why it waits.
        reason: PauseReason,
    },
}

/// How a batch ended, as the agent reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportStatus {
    /// The agent handled the turns, and may have written notes.
    Ok,
    /// The turns held nothing to note.
    Nothing,
    /// The agent could not handle the turns.
    Error,
}

/// The reply that the agent gives at the end of each batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchReport {
    /// How the batch ended.
    pub status: ReportStatus,
    /// The first turn (`seq`) of the batch.
    pub from_seq: i64,
    /// The last turn (`seq`) of the batch.
    pub to_seq: i64,
    /// The numbers of the notes the agent wrote.
    pub note_ids: Vec<String>,
    /// A short text for the log.
    pub message: String,
}

/// How the writes of one batch ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Writes {
    /// The calls that the server accepted.
    pub done: u32,
    /// The calls that the server refused.
    pub refused: u32,
}

/// What happens in a running session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// The agent ended a batch.
    Report(BatchReport),
    /// The service refused a call, and the agent will try again later.
    Retry {
        /// The category of the failure, such as `rate_limit`.
        error: String,
        /// How long the agent waits, in milliseconds.
        delay_ms: u64,
    },
    /// A note write ended: `write_note`, `update_note` or `link_notes`.
    Write {
        /// True if the server refused the call.
        refused: bool,
    },
    /// The context of the agent grew. The app starts a new run when it is large.
    Usage {
        /// The tokens in the context of the session now.
        tokens: u64,
    },
    /// The agent ended its turn. Claude Code can put a refusal of the
    /// service, such as a limit notice, in this text instead of an error.
    Answer {
        /// The final text of the turn.
        text: String,
        /// True if Claude Code marked the turn as failed.
        error: bool,
    },
    /// The service refuses calls until the limit resets.
    Limited {
        /// When the limit resets, in milliseconds since the Unix epoch, if known.
        resets_at_ms: Option<u64>,
    },
    /// The agent program ended.
    Exited {
        /// What it said, or how it ended.
        reason: String,
    },
    /// Nothing happened in the wait time.
    Quiet,
}

/// Why the note taker failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteTakerError {
    /// What went wrong.
    pub reason: String,
}

impl fmt::Display for NoteTakerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for NoteTakerError {}

/// One run of the agent program, from its start to its end.
pub trait NoteTakerSession: Send {
    /// Give the agent a message. It starts a batch.
    ///
    /// # Errors
    ///
    /// Returns an error if the agent program cannot take the message.
    fn submit(&mut self, text: &str) -> Result<(), NoteTakerError>;

    /// Wait for the next event, at most `timeout`.
    fn wait(&mut self, timeout: Duration) -> SessionEvent;

    /// End the run. It is safe to call more than once.
    fn stop(&mut self);
}

/// The agent program on this Mac.
pub trait NoteTaker: Send + Sync {
    /// Find out if the program is installed and has a login.
    fn probe(&self) -> Availability;

    /// Start a new run.
    ///
    /// # Errors
    ///
    /// Returns an error if the program cannot start.
    fn start(&self) -> Result<Box<dyn NoteTakerSession>, NoteTakerError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_error_shows_its_reason() {
        let error = NoteTakerError {
            reason: "no program".to_owned(),
        };
        assert_eq!(error.to_string(), "no program", "reason");
    }
}
