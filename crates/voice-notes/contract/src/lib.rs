//! The public contract of the `voice-notes` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::fmt;

/// A note that an agent wants to keep. Every field follows the template: the
/// core checks it before the note is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewNote {
    /// The catalog the note belongs to: lowercase words with hyphens, such as `shopping`.
    pub category: String,
    /// Up to 5 short labels, in the same form as the category.
    pub tags: Vec<String>,
    /// A title of one line, up to 80 characters.
    pub title: String,
    /// The note itself: 1 to 5 sentences.
    pub body: String,
    /// The first utterance (`seq`) of the journal that the note comes from.
    pub from_seq: i64,
    /// The last utterance (`seq`) of the journal that the note comes from.
    pub to_seq: i64,
}

/// A stored note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// The number of the note.
    pub id: i64,
    /// When the note was written, in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// What the note says.
    pub content: NewNote,
}

/// Why a notes call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotesError {
    /// The note does not follow the template. The text tells the agent what to fix.
    Invalid(String),
    /// The store failed.
    Store(String),
}

impl fmt::Display for NotesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => write!(f, "the note is invalid: {reason}"),
            Self::Store(reason) => write!(f, "notes store: {reason}"),
        }
    }
}

impl std::error::Error for NotesError {}

/// A category and the number of notes in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CategoryCount {
    /// The name of the category.
    pub name: String,
    /// How many notes it has.
    pub notes: u64,
}

/// The catalog of notes.
pub trait Notes: Send + Sync {
    /// Store a note. A catalog from the core of this module checks it against the template first.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn write(&self, note: NewNote, now_ms: i64) -> Result<Note, NotesError>;

    /// The newest notes, optionally of one category, at most `limit`.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn list(&self, category: Option<&str>, limit: usize) -> Result<Vec<Note>, NotesError>;

    /// One note by its number, or `None`.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn read(&self, id: i64) -> Result<Option<Note>, NotesError>;

    /// The notes that match the words in `query`, best first, at most `limit`.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn search(&self, query: &str, limit: usize) -> Result<Vec<Note>, NotesError>;

    /// Every category with its number of notes.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn categories(&self) -> Result<Vec<CategoryCount>, NotesError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_tell_what_to_fix() {
        assert_eq!(
            NotesError::Invalid("no title".to_owned()).to_string(),
            "the note is invalid: no title",
            "invalid"
        );
        assert_eq!(
            NotesError::Store("disk".to_owned()).to_string(),
            "notes store: disk",
            "store"
        );
    }
}
