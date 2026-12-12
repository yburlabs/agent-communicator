//! The public contract of the `notes-feed` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.
//!
//! The *feed* is the daily reading view of the knowledge notes that the
//! note taker writes: newest first, grouped by day, with live search. The
//! feed reads notes only through [`FeedStore`]. Kinds and source kinds are
//! the words of the `voice-notes` contract, such as `task` or `call`.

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

/// What the feed shows: the search text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// The words to search for. Empty shows every note.
    pub text: String,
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
    /// The store failed. The text is for a person.
    Store(String),
}

impl fmt::Display for FeedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(reason) => write!(f, "notes store: {reason}"),
        }
    }
}

impl std::error::Error for FeedError {}

/// The notes as the feed reads them.
pub trait FeedStore {
    /// The notes that match `filter`, newest first, at most `limit`. With
    /// search text, the best matches come first.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn notes(&self, filter: &Filter, limit: usize) -> Result<Vec<FeedNote>, FeedError>;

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

/// What the satellite takes from the button's look: its colors, its line
/// and its tempo. The satellite's own mark never changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SatelliteLook {
    /// The stops of the button's gradient at rest, as sRGB from 0 to 1, in
    /// gradient order. The satellite's glass takes them as its tint.
    pub colors: Vec<(f64, f64, f64)>,
    /// The stops of the button's lit gradient, as sRGB: a pulse leaves the
    /// button in the first and lands in the satellite in the last.
    pub pulse_colors: Vec<(f64, f64, f64)>,
    /// The direction of the gradient, in degrees.
    pub angle_deg: f64,
    /// The alpha of the tint over the glass.
    pub tint_alpha: f64,
    /// The color of the button's line, as sRGB from 0 to 1: the mark's.
    pub line: (f64, f64, f64),
    /// The soft shadow under the line: its sRGB color, its opacity, and its
    /// blur as a share of the radius.
    pub shadow: ((f64, f64, f64), f64, f64),
    /// The seconds of one cycle of the button's own loop: the satellite
    /// beats in step with it.
    pub loop_seconds: f64,
    /// The button's own figure at rest, as a closed curve in the unit
    /// circle. Snapshots draw it in the stand-in of the button.
    pub planet: Vec<(f64, f64)>,
    /// The button's own line width, as a share of its radius.
    pub planet_line_width: f64,
    /// How far out the button's figure reaches, as a share of its radius:
    /// a pulse peels off the figure there.
    pub figure_reach: f64,
    /// The frames of one loop of the button's living edge, each a closed
    /// curve in the unit circle: the satellite's glass wobbles with them,
    /// in step with the button. Empty for a perfect circle.
    pub edge: Vec<Vec<(f64, f64)>>,
    /// The seconds of one loop of the edge.
    pub edge_seconds: f64,
}

/// A shed of the button's figure, which the satellite asks of the button
/// so the figure throbs as a pulse leaves it. Times are on the clock of
/// Core Animation (`CACurrentMediaTime`), so both play in step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shed {
    /// The figure sheds at each beat from `begin`, every `every` seconds,
    /// until the next `Beat` or `Stop`.
    Beat {
        /// The time of the first shed's start.
        begin: f64,
        /// The seconds from one shed to the next.
        every: f64,
        /// The seconds to the throb's peak.
        rise: f64,
        /// The seconds from the peak back to rest.
        fall: f64,
        /// How hard the figure throbs, 0 to 1.
        strength: f64,
    },
    /// One shed from `begin`, over the beat.
    Once {
        /// The time of its start.
        begin: f64,
        /// The seconds to the throb's peak.
        rise: f64,
        /// The seconds from the peak back to rest.
        fall: f64,
        /// How hard the figure throbs, 0 to 1.
        strength: f64,
    },
    /// The beat stops: the satellite hides or holds still.
    Stop,
}

#[cfg(test)]
mod tests {
    use super::FeedError;

    #[test]
    fn errors_tell_what_failed() {
        assert_eq!(
            FeedError::Store("disk".to_owned()).to_string(),
            "notes store: disk"
        );
    }
}
