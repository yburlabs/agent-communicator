//! The public contract of the `transcript-journal` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::fmt;

/// The `engine` of an event that the user listened to music.
///
/// Such a row is not speech: the app never recognizes the words of a song.
/// It records only the fact. `channel` names the app, `text` says what
/// happened, and `started_at_ms` and `ended_at_ms` tell how long it lasted.
pub const MUSIC_ENGINE: &str = "event:music";

/// One thing that the user said, as the journal keeps it. Only text: the
/// journal never holds audio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Utterance {
    /// The number of the utterance. It grows by one for each utterance, and
    /// agents use it as a cursor.
    pub seq: i64,
    /// The run of dictation that this utterance belongs to.
    pub session_id: String,
    /// Where the sound came from: `input:<device uid>` or `output:<bundle id>`.
    pub channel: String,
    /// When the utterance starts, in milliseconds since the Unix epoch.
    pub started_at_ms: i64,
    /// When the utterance ends, in milliseconds since the Unix epoch.
    pub ended_at_ms: i64,
    /// The words.
    pub text: String,
    /// The language code, such as `ru`, if the engine reported one.
    pub language: Option<String>,
    /// The engine and model that made the text, such as `tinyasr en-ru-uk`.
    pub engine: String,
}

impl Utterance {
    /// True for a row that records that music played, and not speech.
    #[must_use]
    pub fn is_music(&self) -> bool {
        self.engine == MUSIC_ENGINE
    }
}

/// An utterance that the journal has not numbered yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewUtterance {
    /// The run of dictation that this utterance belongs to.
    pub session_id: String,
    /// Where the sound came from: `input:<device uid>` or `output:<bundle id>`.
    pub channel: String,
    /// When the utterance starts, in milliseconds since the Unix epoch.
    pub started_at_ms: i64,
    /// When the utterance ends, in milliseconds since the Unix epoch.
    pub ended_at_ms: i64,
    /// The words.
    pub text: String,
    /// The language code, such as `ru`, if the engine reported one.
    pub language: Option<String>,
    /// The engine and model that made the text.
    pub engine: String,
}

/// A place in the journal: the `seq` of the last utterance that a reader has seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cursor(pub i64);

/// Why a journal call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalError {
    /// What went wrong, for a log or for the agent.
    pub reason: String,
}

impl fmt::Display for JournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "journal: {}", self.reason)
    }
}

impl std::error::Error for JournalError {}

/// The journal of what the user said. The app writes it. Agents read it
/// and move their own cursor forward with `ack`.
pub trait Journal: Send + Sync {
    /// Add an utterance and return it with its number.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn append(&self, utterance: NewUtterance) -> Result<Utterance, JournalError>;

    /// The utterances after `cursor`, oldest first, at most `limit`.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn read_since(&self, cursor: Cursor, limit: usize) -> Result<Vec<Utterance>, JournalError>;

    /// The utterances that match the words in `query`, best first, at most `limit`.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn search(&self, query: &str, limit: usize) -> Result<Vec<Utterance>, JournalError>;

    /// The cursor of the newest utterance, or `Cursor(0)` if the journal is empty.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn latest(&self) -> Result<Cursor, JournalError>;

    /// Remember that `consumer` has handled everything up to `cursor`. The
    /// cursor of a consumer never moves back.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn ack(&self, consumer: &str, cursor: Cursor) -> Result<(), JournalError>;

    /// The cursor that `consumer` acknowledged, or `Cursor(0)` for a new consumer.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn cursor_of(&self, consumer: &str) -> Result<Cursor, JournalError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_starts_at_zero_and_orders_by_seq() {
        assert_eq!(Cursor::default(), Cursor(0), "start");
        assert!(Cursor(2) > Cursor(1), "order");
    }

    #[test]
    fn a_music_event_is_told_by_its_engine() {
        let mut row = Utterance {
            seq: 1,
            session_id: "s".to_owned(),
            channel: "output:com.spotify.client".to_owned(),
            started_at_ms: 0,
            ended_at_ms: 60_000,
            text: "Listened to music in com.spotify.client.".to_owned(),
            language: None,
            engine: MUSIC_ENGINE.to_owned(),
        };
        assert!(row.is_music(), "music");
        row.engine = "tinyasr en-ru-uk".to_owned();
        assert!(!row.is_music(), "speech");
    }

    #[test]
    fn the_error_names_the_journal() {
        let error = JournalError {
            reason: "disk full".to_owned(),
        };
        assert_eq!(error.to_string(), "journal: disk full", "message");
    }
}
