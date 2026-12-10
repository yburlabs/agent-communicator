//! The public contract of the `notes-feed` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.
//!
//! The *feed* is the daily reading view of the knowledge notes that the
//! note taker writes: newest first, grouped by day, with live search and
//! filters. The feed reads and changes notes only through [`FeedStore`].
//! Kinds and source kinds are the words of the `voice-notes` contract,
//! such as `task` or `call`.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::fmt;

/// One note as the feed shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedNote {
    /// The id of the note.
    pub id: String,
    /// When the note was written, in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// What the note is, such as `task`, `idea` or `fact`.
    pub kind: String,
    /// A title of one line.
    pub title: String,
    /// A summary of one line.
    pub summary: String,
    /// The full text.
    pub body: String,
    /// The language of the text, a code such as `ru`.
    pub language: String,
    /// Where the note comes from.
    pub source: Source,
    /// The people, places, products and topics that the note is about.
    pub entities: Vec<String>,
    /// Short labels.
    pub tags: Vec<String>,
    /// True if the user marked the note as done.
    pub done: bool,
    /// True if the user pinned the note.
    pub pinned: bool,
    /// The notes that this note links to, and the notes that link to it.
    pub links: Vec<FeedLink>,
}

/// Where a note comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// The kind of source, such as `self`, `call`, `video` or `music`.
    pub kind: String,
    /// The name of the app that played the sound, such as `Zoom`, if any.
    pub app: Option<String>,
    /// When the source was heard, in milliseconds since the Unix epoch.
    pub at_ms: i64,
}

/// A link between the note and another note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedLink {
    /// The id of the other note.
    pub note_id: String,
    /// The title of the other note.
    pub title: String,
    /// What the link says, such as `supports` or `contradicts`.
    pub relation: String,
    /// True if the other note links to this one.
    pub incoming: bool,
}

/// One journal turn that a note comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    /// The channel, such as `input:<device uid>` or `output:system`.
    pub channel: String,
    /// What was said.
    pub text: String,
    /// When the turn started, in milliseconds since the Unix epoch.
    pub at_ms: i64,
}

/// What the feed shows: the search text and the filter chips.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// The words to search for. Empty shows every note.
    pub text: String,
    /// The one kind to show, or `None` for every kind.
    pub kind: Option<String>,
    /// The one source kind to show, or `None` for every source.
    pub source: Option<String>,
    /// True to show only pinned notes.
    pub pinned_only: bool,
}

/// The notes of one day, newest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Day {
    /// The heading: «Сегодня», «Вчера» or a date such as «8 декабря».
    pub label: String,
    /// The notes of the day, newest first.
    pub notes: Vec<FeedNote>,
}

/// Why a feed call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeedError {
    /// There is no note with this id.
    NoNote(String),
    /// The store failed. The text is for a person.
    Store(String),
}

impl fmt::Display for FeedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoNote(id) => write!(f, "there is no note {id}"),
            Self::Store(reason) => write!(f, "notes store: {reason}"),
        }
    }
}

impl std::error::Error for FeedError {}

/// The notes as the feed reads and changes them.
pub trait FeedStore {
    /// The notes that match `filter`, newest first, at most `limit`. With
    /// search text, the best matches come first.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn notes(&self, filter: &Filter, limit: usize) -> Result<Vec<FeedNote>, FeedError>;

    /// The journal turns that note `id` comes from, oldest first.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no such note or the store fails.
    fn turns(&self, id: &str) -> Result<Vec<Turn>, FeedError>;

    /// Pins or unpins note `id`.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no such note or the store fails.
    fn set_pinned(&self, id: &str, pinned: bool) -> Result<(), FeedError>;

    /// Marks note `id` as done or as active again.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no such note or the store fails.
    fn set_done(&self, id: &str, done: bool) -> Result<(), FeedError>;

    /// A number that changes when any note changes. The feed reads it about
    /// once a second while it is on screen, and reads the notes again only
    /// when it changed.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn revision(&self) -> Result<i64, FeedError>;
}

#[cfg(test)]
mod tests {
    use super::FeedError;

    #[test]
    fn errors_tell_what_failed() {
        assert_eq!(
            FeedError::NoNote("01J".to_owned()).to_string(),
            "there is no note 01J"
        );
        assert_eq!(
            FeedError::Store("disk".to_owned()).to_string(),
            "notes store: disk"
        );
    }
}
