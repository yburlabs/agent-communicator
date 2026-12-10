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

/// Something that the voice input or the note taker did. The satellite
/// shows it as a light motion, with no text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Happening {
    /// The user started to listen.
    ListeningStarted,
    /// The user stopped listening.
    ListeningStopped,
    /// The recognizer gave new words that are not final yet, on any channel.
    Heard,
    /// A turn went to the journal.
    Committed,
    /// The note taker sent a batch of turns to the agent.
    BatchSent,
    /// The agent wrote or updated these notes, and the batch is done.
    BatchWrote {
        /// The ids of the notes.
        notes: Vec<String>,
    },
    /// The agent read the turns and found nothing to keep.
    BatchNothing,
    /// The batch failed, and the turns wait for the next try.
    BatchFailed,
    /// A limit of the account pauses the note taker.
    AgentPaused,
    /// The note taker is off, or it cannot run on this Mac.
    AgentOff,
}

/// Hears what the app does. Any thread can call it.
pub trait ActivitySink: Send + Sync {
    /// Tell that `happening` happened now.
    fn tell(&self, happening: Happening);
}

/// The figure of the satellite in each of its states, as closed curves.
///
/// Each shape is a list of points inside the unit circle, with y up. Every
/// shape has the same number of points, so one can morph into another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MoonFigure {
    /// The calm figure, at rest.
    pub calm: Vec<(f64, f64)>,
    /// The calm figure a little further on: the rest drifts to it and back.
    pub calm_drift: Vec<(f64, f64)>,
    /// The figure with more petals or loops, while the agent thinks.
    pub busy: Vec<(f64, f64)>,
    /// The busy figure a little further on.
    pub busy_drift: Vec<(f64, f64)>,
    /// The open figure that blooms when a note lands.
    pub bloom: Vec<(f64, f64)>,
    /// The button's own figure at rest. Snapshots draw it in the stand-in
    /// of the button, so the two show side by side.
    pub planet: Vec<(f64, f64)>,
    /// The color of the line, as sRGB from 0 to 1.
    pub line: (f64, f64, f64),
    /// The line width, as a share of the figure radius.
    pub line_width: f64,
    /// The button's own line width, as a share of its radius.
    pub planet_line_width: f64,
    /// The soft shadow under the line: its sRGB color, its opacity, and its
    /// blur as a share of the radius.
    pub shadow: ((f64, f64, f64), f64, f64),
    /// The tint over the glass: its sRGB color and its alpha.
    pub tint: ((f64, f64, f64), f64),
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
