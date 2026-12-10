//! The public contract of the `voice-notes` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::fmt;

/// The id of a note: a ULID, 26 characters of Crockford base32. Ids sort by creation time.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NoteId(pub String);

impl fmt::Display for NoteId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

macro_rules! words {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $word:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $(#[doc = $word] $variant),+ }

        impl $name {
            /// Every value, in the order of the schema.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The word of the value in the schema and in the store.
            #[must_use]
            pub const fn word(self) -> &'static str {
                match self { $(Self::$variant => $word),+ }
            }

            /// The value of a word, or `None`.
            #[must_use]
            pub fn from_word(word: &str) -> Option<Self> {
                match word { $($word => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}

words! {
    /// What a note is.
    Kind {
        Fact => "fact", Idea => "idea", Insight => "insight", Decision => "decision",
        Task => "task", Question => "question", Person => "person", Event => "event",
        Quote => "quote", Resource => "resource",
    }
}

words! {
    /// What the material of a note is.
    SourceType {
        SelfSpoken => "self", Call => "call", Video => "video", Podcast => "podcast",
        Music => "music", Other => "other",
    }
}

words! {
    /// The state of a task or a question. Other kinds stay `active`.
    Status { Active => "active", Done => "done", Archived => "archived" }
}

words! {
    /// What a named entity is.
    EntityType {
        Person => "person", Org => "org", Place => "place", Product => "product",
        Topic => "topic",
    }
}

words! {
    /// What one note is to another.
    Relation {
        Extends => "extends", Supports => "supports", Contradicts => "contradicts",
        About => "about", Duplicates => "duplicates",
    }
}

/// A named thing in a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entity {
    /// What it is.
    pub kind: EntityType,
    /// Its name, as people say it.
    pub name: String,
}

/// The app that played the sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// The bundle id, such as `com.google.Chrome`.
    pub bundle_id: String,
    /// The plain name, such as `Chrome`.
    pub name: String,
}

/// Where a note comes from. The server fills it from the turns, so an agent cannot get it wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// What the material is.
    pub kind: SourceType,
    /// The app, or `None` for the user's own voice.
    pub app: Option<App>,
    /// The channel of the first turn, such as `output:com.google.Chrome`.
    pub channel: String,
    /// The first turn (`seq`) of the journal that the note comes from.
    pub from_seq: i64,
    /// The last turn (`seq`) of the journal that the note comes from.
    pub to_seq: i64,
    /// When the first turn started, in milliseconds since the Unix epoch.
    pub captured_start_ms: i64,
    /// When the last turn ended, in milliseconds since the Unix epoch.
    pub captured_end_ms: i64,
}

/// A link from a note to another note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// The note that the link points to.
    pub to: NoteId,
    /// What the note is to it.
    pub relation: Relation,
}

/// Who wrote or last changed a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Author {
    /// The user, in the app.
    User,
    /// An agent.
    Agent {
        /// The consumer name of the agent, such as `note-taker`.
        agent: String,
        /// The model, if known.
        model: Option<String>,
    },
}

/// The words of a note: what an agent writes and what an update replaces.
#[derive(Clone, Debug, PartialEq)]
pub struct Content {
    /// What the note is.
    pub kind: Kind,
    /// One line, up to 80 characters.
    pub title: String,
    /// One sentence for the feed.
    pub summary: String,
    /// The note: 1 to 5 sentences.
    pub body: String,
    /// The language of the text, a BCP-47 tag such as `ru` or `en`.
    pub language: String,
    /// The named things in the note.
    pub entities: Vec<Entity>,
    /// Up to 5 labels: lowercase words that hyphens join.
    pub tags: Vec<String>,
    /// A date `YYYY-MM-DD` or a time `YYYY-MM-DDTHH:MM` for a task or an event.
    pub when: Option<String>,
    /// 1 low, 2 normal, 3 high.
    pub importance: u8,
    /// How sure the author is, from 0.0 to 1.0.
    pub confidence: f64,
}

/// A note that an author wants to keep. The server adds the source, the id and the times.
#[derive(Clone, Debug, PartialEq)]
pub struct NewNote {
    /// The words.
    pub content: Content,
    /// The first turn (`seq`) that the note comes from.
    pub from_seq: i64,
    /// The last turn (`seq`) that the note comes from.
    pub to_seq: i64,
    /// Links to existing notes.
    pub links: Vec<Link>,
    /// Who writes it.
    pub author: Author,
    /// Where it comes from. Leave it `None`: the core of this module fills it from the journal.
    pub source: Option<Source>,
}

/// A change to a note. A field that is `None` stays as it is. Links and entities
/// that you give replace the old list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Patch {
    /// A new kind.
    pub kind: Option<Kind>,
    /// A new title.
    pub title: Option<String>,
    /// A new summary.
    pub summary: Option<String>,
    /// A new body.
    pub body: Option<String>,
    /// A new language.
    pub language: Option<String>,
    /// The new entities.
    pub entities: Option<Vec<Entity>>,
    /// The new tags.
    pub tags: Option<Vec<String>>,
    /// A new time. `Some(None)` clears it.
    pub when: Option<Option<String>>,
    /// A new importance.
    pub importance: Option<u8>,
    /// A new confidence.
    pub confidence: Option<f64>,
    /// A new state.
    pub status: Option<Status>,
    /// Pin or unpin.
    pub pinned: Option<bool>,
    /// Widen or move the range of turns: the first turn.
    pub from_seq: Option<i64>,
    /// Widen or move the range of turns: the last turn.
    pub to_seq: Option<i64>,
    /// The new links.
    pub links: Option<Vec<Link>>,
    /// The new source. Leave it `None`: the core of this module fills it when the range changes.
    pub source: Option<Source>,
}

impl Patch {
    /// Whether the patch changes the words, the range or the entities of a note.
    /// Tags, links, state and the pin are not words.
    #[must_use]
    pub const fn touches_words(&self) -> bool {
        self.kind.is_some()
            || self.title.is_some()
            || self.summary.is_some()
            || self.body.is_some()
            || self.language.is_some()
            || self.entities.is_some()
            || self.when.is_some()
            || self.importance.is_some()
            || self.confidence.is_some()
            || self.from_seq.is_some()
            || self.to_seq.is_some()
    }

    /// Apply the words of the patch to `content`.
    pub fn apply_to(&self, content: &mut Content) {
        let p = self.clone();
        if let Some(v) = p.kind {
            content.kind = v;
        }
        if let Some(v) = p.title {
            content.title = v;
        }
        if let Some(v) = p.summary {
            content.summary = v;
        }
        if let Some(v) = p.body {
            content.body = v;
        }
        if let Some(v) = p.language {
            content.language = v;
        }
        if let Some(v) = p.entities {
            content.entities = v;
        }
        if let Some(v) = p.tags {
            content.tags = v;
        }
        if let Some(v) = p.when {
            content.when = v;
        }
        if let Some(v) = p.importance {
            content.importance = v;
        }
        if let Some(v) = p.confidence {
            content.confidence = v;
        }
    }
}

/// A stored note.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// The id.
    pub id: NoteId,
    /// The words.
    pub content: Content,
    /// Where it comes from.
    pub source: Source,
    /// The links from this note.
    pub links: Vec<Link>,
    /// The state.
    pub status: Status,
    /// The user's flag.
    pub pinned: bool,
    /// The user edited it: an agent can change only its links and tags.
    pub locked: bool,
    /// Who wrote or last changed it.
    pub author: Author,
    /// When it was written, in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// When it last changed, in milliseconds since the Unix epoch.
    pub updated_at_ms: i64,
    /// 1 for a new note. Each change adds 1.
    pub revision: u32,
    /// The integer id that the note had before the ids became ULIDs.
    pub legacy_id: Option<i64>,
}

/// A note with the links that point to it.
#[derive(Clone, Debug, PartialEq)]
pub struct NoteView {
    /// The note.
    pub note: Note,
    /// The notes that link to it: the other note and what it is.
    pub linked_from: Vec<(NoteId, Relation)>,
}

/// What a feed or a search keeps. A field that is `None` keeps everything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// Only this kind.
    pub kind: Option<Kind>,
    /// Only this source type.
    pub source_type: Option<SourceType>,
    /// Only notes from this app (bundle id).
    pub app: Option<String>,
    /// Only notes that name this entity.
    pub entity: Option<String>,
    /// Only notes with this tag.
    pub tag: Option<String>,
    /// Only notes created at or after this time, in ms.
    pub since_ms: Option<i64>,
    /// Only notes created before this time, in ms.
    pub until_ms: Option<i64>,
    /// Only this state. `None` skips archived notes: ask for `Archived` to see them.
    pub status: Option<Status>,
    /// Only pinned (`true`) or unpinned (`false`) notes.
    pub pinned: Option<bool>,
}

/// One page of a feed, newest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// The notes.
    pub notes: Vec<Note>,
    /// Pass it as `after` to get the next page, or `None` at the end.
    pub next: Option<NoteId>,
}

/// Why a notes call failed.
#[derive(Clone, Debug, PartialEq)]
pub enum NotesError {
    /// The note does not follow the template. The text tells the agent what to fix.
    Invalid(String),
    /// There is no such note.
    Missing(NoteId),
    /// The note changed since the author read it. The note is the current one.
    Conflict(Box<Note>),
    /// The user edited the note, so an agent cannot change it.
    Locked(NoteId),
    /// The store failed.
    Store(String),
}

impl fmt::Display for NotesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => write!(f, "the note is invalid: {reason}"),
            Self::Missing(id) => write!(f, "there is no note {id}"),
            Self::Conflict(note) => write!(
                f,
                "note {} is at revision {}: read it again and redo the change",
                note.id, note.revision
            ),
            Self::Locked(id) => write!(
                f,
                "note {id} was edited by the user: only its links and tags can change"
            ),
            Self::Store(reason) => write!(f, "notes store: {reason}"),
        }
    }
}

impl std::error::Error for NotesError {}

/// A name and the number of notes that have it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Count {
    /// The name.
    pub name: String,
    /// How many notes have it.
    pub notes: u64,
}

/// The catalog of notes.
pub trait Notes: Send + Sync {
    /// Store a note. A catalog from the core of this module checks it and fills its source first.
    ///
    /// # Errors
    ///
    /// Returns an error if the note is invalid or the store fails.
    fn write(&self, note: NewNote, now_ms: i64) -> Result<Note, NotesError>;

    /// Change a note. `expected_revision` must be the revision that the author read.
    ///
    /// # Errors
    ///
    /// Returns [`NotesError::Missing`], [`NotesError::Conflict`], [`NotesError::Locked`],
    /// [`NotesError::Invalid`] or a store error.
    fn update(
        &self,
        id: &NoteId,
        patch: Patch,
        expected_revision: Option<u32>,
        author: Author,
        now_ms: i64,
    ) -> Result<Note, NotesError>;

    /// Add or change a link from `from` to `to`.
    ///
    /// # Errors
    ///
    /// Returns an error if a note does not exist or the store fails.
    fn link(
        &self,
        from: &NoteId,
        to: &NoteId,
        relation: Relation,
        now_ms: i64,
    ) -> Result<Note, NotesError>;

    /// A number that changes after every write, update or link, even from another
    /// process. A panel polls it to know when to read again.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn revision(&self) -> Result<i64, NotesError>;

    /// One note with the links that point to it, or `None`.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn read(&self, id: &NoteId) -> Result<Option<NoteView>, NotesError>;

    /// The newest notes that pass `filter`, `limit` at most, after the note `after`.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn feed(
        &self,
        filter: &Filter,
        after: Option<&NoteId>,
        limit: usize,
    ) -> Result<Page, NotesError>;

    /// The notes that pass `filter` and match the words in `query`, best first.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn search(&self, query: &str, filter: &Filter, limit: usize) -> Result<Vec<Note>, NotesError>;

    /// Every entity name with its number of notes, most used first.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn entities(&self, kind: Option<EntityType>) -> Result<Vec<Count>, NotesError>;

    /// Every tag with its number of notes, most used first.
    ///
    /// # Errors
    ///
    /// Returns an error if the store fails.
    fn tags(&self) -> Result<Vec<Count>, NotesError>;
}

/// The JSON Schema (2020-12) of a note as the MCP tools show it. A test in
/// `voice-notes-adapters` checks that it matches the serde types.
pub const NOTE_SCHEMA: &str = include_str!("note.schema.json");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_round_trip() {
        for kind in Kind::ALL {
            assert_eq!(Kind::from_word(kind.word()), Some(*kind), "{kind:?}");
        }
        assert_eq!(Kind::from_word("nope"), None, "unknown");
        assert_eq!(SourceType::SelfSpoken.word(), "self", "self");
    }

    #[test]
    fn errors_tell_what_to_fix() {
        assert_eq!(
            NotesError::Invalid("no title".to_owned()).to_string(),
            "the note is invalid: no title",
            "invalid"
        );
        assert_eq!(
            NotesError::Missing(NoteId("A".to_owned())).to_string(),
            "there is no note A",
            "missing"
        );
    }
}
