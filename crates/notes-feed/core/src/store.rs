//! The feed store over the `voice-notes` contract: it reads and searches
//! the notes.

use std::sync::Arc;

use notes_feed_contract::{FeedError, FeedNote, FeedStore, Filter, Source};
use voice_notes_contract::{Filter as NotesFilter, Note, Notes};

/// The notes of the `voice-notes` module as a [`FeedStore`].
pub struct NotesFeed {
    notes: Arc<dyn Notes>,
}

impl core::fmt::Debug for NotesFeed {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NotesFeed").finish_non_exhaustive()
    }
}

impl NotesFeed {
    /// A feed of `notes`.
    #[must_use]
    pub fn new(notes: Arc<dyn Notes>) -> Self {
        Self { notes }
    }
}

/// The feed note of `note`.
fn feed_note(note: &Note) -> FeedNote {
    let content = &note.content;
    FeedNote {
        id: note.id.0.clone(),
        created_at_ms: note.created_at_ms,
        kind: content.kind.word().to_owned(),
        title: content.title.clone(),
        summary: content.summary.clone(),
        body: content.body.clone(),
        language: content.language.clone(),
        source: Source {
            kind: note.source.kind.word().to_owned(),
            app: note.source.app.as_ref().map(|app| app.name.clone()),
            at_ms: note.source.captured_start_ms,
        },
    }
}

impl FeedStore for NotesFeed {
    fn notes(&self, filter: &Filter, limit: usize) -> Result<Vec<FeedNote>, FeedError> {
        let every = NotesFilter::default();
        let text = filter.text.trim();
        let found = if text.is_empty() {
            self.notes.feed(&every, None, limit).map(|page| page.notes)
        } else {
            self.notes.search(text, &every, limit)
        }
        .map_err(|error| FeedError::Store(error.to_string()))?;
        Ok(found.iter().map(feed_note).collect())
    }

    fn revision(&self) -> Result<i64, FeedError> {
        self.notes
            .revision()
            .map_err(|error| FeedError::Store(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use notes_feed_contract::{FeedStore, Filter};
    use voice_notes_contract::{
        App, Author, Content, Count, EntityType, Filter as NotesFilter, Kind, NewNote, Note,
        NoteId, NoteView, Notes, NotesError, Page, Patch, Relation, Source, SourceType, Status,
    };

    use super::NotesFeed;

    fn note(id: &str, kind: Kind) -> Note {
        Note {
            id: NoteId(id.to_owned()),
            content: Content {
                kind,
                title: format!("title {id}"),
                summary: "summary".to_owned(),
                body: "body".to_owned(),
                language: "ru".to_owned(),
                entities: vec![],
                tags: vec![],
                when: None,
                importance: 3,
                confidence: 0.9,
            },
            source: Source {
                kind: SourceType::Call,
                app: Some(App {
                    bundle_id: "us.zoom.xos".to_owned(),
                    name: "Zoom".to_owned(),
                }),
                channel: "output:us.zoom.xos".to_owned(),
                from_seq: 2,
                to_seq: 3,
                captured_start_ms: 1_000,
                captured_end_ms: 2_000,
            },
            links: vec![],
            status: Status::Active,
            pinned: false,
            locked: false,
            author: Author::Agent {
                agent: "note-taker".to_owned(),
                model: None,
            },
            created_at_ms: 5_000,
            updated_at_ms: 5_000,
            revision: 1,
            legacy_id: None,
        }
    }

    /// Two notes, `b` the newer.
    struct FakeNotes;

    impl FakeNotes {
        fn all() -> Vec<Note> {
            vec![note("b", Kind::Task), note("a", Kind::Fact)]
        }
    }

    impl Notes for FakeNotes {
        fn write(&self, _note: NewNote, _now_ms: i64) -> Result<Note, NotesError> {
            Err(NotesError::Store("unused".to_owned()))
        }

        fn update(
            &self,
            _id: &NoteId,
            _patch: Patch,
            _expected: Option<u32>,
            _author: Author,
            _now_ms: i64,
        ) -> Result<Note, NotesError> {
            Err(NotesError::Store("unused".to_owned()))
        }

        fn link(
            &self,
            _f: &NoteId,
            _t: &NoteId,
            _r: Relation,
            _n: i64,
        ) -> Result<Note, NotesError> {
            Err(NotesError::Store("unused".to_owned()))
        }

        fn revision(&self) -> Result<i64, NotesError> {
            Ok(7)
        }

        fn read(&self, _id: &NoteId) -> Result<Option<NoteView>, NotesError> {
            Err(NotesError::Store("unused".to_owned()))
        }

        fn feed(
            &self,
            filter: &NotesFilter,
            _after: Option<&NoteId>,
            limit: usize,
        ) -> Result<Page, NotesError> {
            if *filter != NotesFilter::default() {
                return Err(NotesError::Invalid("the feed shows every note".to_owned()));
            }
            let notes = Self::all().into_iter().take(limit).collect();
            Ok(Page { notes, next: None })
        }

        fn search(
            &self,
            query: &str,
            filter: &NotesFilter,
            limit: usize,
        ) -> Result<Vec<Note>, NotesError> {
            if query != "title" {
                return Err(NotesError::Invalid(format!("unexpected query {query:?}")));
            }
            Ok(self
                .feed(filter, None, limit)?
                .notes
                .into_iter()
                .take(1)
                .collect())
        }

        fn entities(&self, _kind: Option<EntityType>) -> Result<Vec<Count>, NotesError> {
            Ok(vec![])
        }

        fn tags(&self) -> Result<Vec<Count>, NotesError> {
            Ok(vec![])
        }
    }

    fn feed() -> NotesFeed {
        NotesFeed::new(Arc::new(FakeNotes))
    }

    #[test]
    fn notes_map_to_feed_notes() {
        let store = feed();
        let notes = store.notes(&Filter::default(), 10).unwrap();
        let [b, a] = notes.as_slice() else {
            panic!("two notes expected");
        };
        assert_eq!((b.kind.as_str(), b.source.kind.as_str()), ("task", "call"));
        assert_eq!(b.source.app.as_deref(), Some("Zoom"));
        assert_eq!((a.id.as_str(), a.title.as_str()), ("a", "title a"));
        assert_eq!(store.revision().unwrap(), 7);
    }

    #[test]
    fn text_chooses_search() {
        let store = feed();
        assert_eq!(store.notes(&Filter::default(), 10).unwrap().len(), 2);
        let text = Filter {
            text: " title ".to_owned(),
        };
        assert_eq!(store.notes(&text, 10).unwrap().len(), 1);
    }
}
