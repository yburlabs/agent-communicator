//! The feed store over the `voice-notes` and `transcript-journal`
//! contracts: it reads notes and turns, and pins or finishes notes as the
//! user.

use std::collections::HashMap;
use std::sync::Arc;

use notes_feed_contract::{FeedError, FeedLink, FeedNote, FeedStore, Filter, Source, Turn};
use transcript_journal_contract::{Cursor, Journal};
use voice_notes_contract::{
    Author, Filter as NotesFilter, Kind, Note, NoteId, Notes, NotesError, Patch, SourceType, Status,
};

/// The most source turns that the feed shows for one note.
const MAX_TURNS: usize = 40;

/// The notes of the `voice-notes` module as a [`FeedStore`].
pub struct NotesFeed {
    notes: Arc<dyn Notes>,
    journal: Arc<dyn Journal>,
    /// Gives the time now, in milliseconds since the Unix epoch.
    clock: Box<dyn Fn() -> i64>,
}

impl core::fmt::Debug for NotesFeed {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NotesFeed").finish_non_exhaustive()
    }
}

impl NotesFeed {
    /// A feed of `notes`, whose source turns come from `journal`. `clock`
    /// gives the time of the user's changes.
    #[must_use]
    pub fn new(
        notes: Arc<dyn Notes>,
        journal: Arc<dyn Journal>,
        clock: Box<dyn Fn() -> i64>,
    ) -> Self {
        Self {
            notes,
            journal,
            clock,
        }
    }

    fn change(&self, id: &str, patch: Patch) -> Result<(), FeedError> {
        self.notes
            .update(
                &NoteId(id.to_owned()),
                patch,
                None,
                Author::User,
                (self.clock)(),
            )
            .map(|_| ())
            .map_err(|error| feed_error(id, error))
    }

    /// The title of note `id`: from `known` if it is there, or from the store.
    fn title_of(&self, id: &NoteId, known: &HashMap<String, String>) -> String {
        known.get(&id.0).cloned().unwrap_or_else(|| {
            self.notes
                .read(id)
                .ok()
                .flatten()
                .map_or_else(|| id.0.clone(), |view| view.note.content.title)
        })
    }

    /// The links of `note`, out and in, with the titles of the other notes.
    fn links_of(&self, note: &Note, known: &HashMap<String, String>) -> Vec<FeedLink> {
        let mut links: Vec<FeedLink> = note
            .links
            .iter()
            .map(|link| FeedLink {
                note_id: link.to.0.clone(),
                title: self.title_of(&link.to, known),
                relation: link.relation.word().to_owned(),
                incoming: false,
            })
            .collect();
        if let Ok(Some(view)) = self.notes.read(&note.id) {
            links.extend(view.linked_from.iter().map(|(from, relation)| FeedLink {
                note_id: from.0.clone(),
                title: self.title_of(from, known),
                relation: relation.word().to_owned(),
                incoming: true,
            }));
        }
        links
    }
}

fn feed_error(id: &str, error: NotesError) -> FeedError {
    match error {
        NotesError::Missing(_) => FeedError::NoNote(id.to_owned()),
        other @ (NotesError::Invalid(_)
        | NotesError::Conflict(_)
        | NotesError::Locked(_)
        | NotesError::Store(_)) => FeedError::Store(other.to_string()),
    }
}

/// The `voice-notes` filter of the chips of `filter`.
fn notes_filter(filter: &Filter) -> NotesFilter {
    NotesFilter {
        kind: filter.kind.as_deref().and_then(Kind::from_word),
        source_type: filter.source.as_deref().and_then(SourceType::from_word),
        pinned: filter.pinned_only.then_some(true),
        ..NotesFilter::default()
    }
}

/// The feed note of `note`, with no links yet.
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
        entities: content
            .entities
            .iter()
            .map(|entity| entity.name.clone())
            .collect(),
        tags: content.tags.clone(),
        done: note.status == Status::Done,
        pinned: note.pinned,
        links: Vec::new(),
    }
}

impl FeedStore for NotesFeed {
    fn notes(&self, filter: &Filter, limit: usize) -> Result<Vec<FeedNote>, FeedError> {
        let chips = notes_filter(filter);
        let text = filter.text.trim();
        let found = if text.is_empty() {
            self.notes.feed(&chips, None, limit).map(|page| page.notes)
        } else {
            self.notes.search(text, &chips, limit)
        }
        .map_err(|error| FeedError::Store(error.to_string()))?;
        let known: HashMap<String, String> = found
            .iter()
            .map(|note| (note.id.0.clone(), note.content.title.clone()))
            .collect();
        Ok(found
            .iter()
            .map(|note| FeedNote {
                links: self.links_of(note, &known),
                ..feed_note(note)
            })
            .collect())
    }

    fn turns(&self, id: &str) -> Result<Vec<Turn>, FeedError> {
        let view = self
            .notes
            .read(&NoteId(id.to_owned()))
            .map_err(|error| feed_error(id, error))?
            .ok_or_else(|| FeedError::NoNote(id.to_owned()))?;
        let source = &view.note.source;
        let span = usize::try_from(source.to_seq - source.from_seq + 1).unwrap_or(0);
        let turns = self
            .journal
            .read_since(Cursor(source.from_seq - 1), span.min(MAX_TURNS))
            .map_err(|error| FeedError::Store(error.to_string()))?;
        Ok(turns
            .into_iter()
            .filter(|turn| turn.seq <= source.to_seq && !turn.is_music())
            .map(|turn| Turn {
                channel: turn.channel,
                text: turn.text,
                at_ms: turn.started_at_ms,
            })
            .collect())
    }

    fn set_pinned(&self, id: &str, pinned: bool) -> Result<(), FeedError> {
        self.change(
            id,
            Patch {
                pinned: Some(pinned),
                ..Patch::default()
            },
        )
    }

    fn set_done(&self, id: &str, done: bool) -> Result<(), FeedError> {
        let status = if done { Status::Done } else { Status::Active };
        self.change(
            id,
            Patch {
                status: Some(status),
                ..Patch::default()
            },
        )
    }

    fn revision(&self) -> Result<i64, FeedError> {
        self.notes
            .revision()
            .map_err(|error| FeedError::Store(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use notes_feed_contract::{FeedStore, Filter};
    use transcript_journal_contract::{Cursor, Journal, JournalError, NewUtterance, Utterance};
    use voice_notes_contract::{
        App, Author, Content, Count, Entity, EntityType, Filter as NotesFilter, Kind, Link,
        NewNote, Note, NoteId, NoteView, Notes, NotesError, Page, Patch, Relation, Source,
        SourceType, Status,
    };

    use super::NotesFeed;

    fn note(id: &str, kind: Kind, links: Vec<Link>) -> Note {
        Note {
            id: NoteId(id.to_owned()),
            content: Content {
                kind,
                title: format!("title {id}"),
                summary: "summary".to_owned(),
                body: "body".to_owned(),
                language: "ru".to_owned(),
                entities: vec![Entity {
                    kind: EntityType::Person,
                    name: "Анна".to_owned(),
                }],
                tags: vec!["release".to_owned()],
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
            links,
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

    /// Two notes: `b` links to `a`.
    #[derive(Default)]
    struct FakeNotes {
        patches: Mutex<Vec<(String, Patch)>>,
    }

    impl FakeNotes {
        fn all() -> Vec<Note> {
            let link = Link {
                to: NoteId("a".to_owned()),
                relation: Relation::Supports,
            };
            vec![
                note("b", Kind::Task, vec![link]),
                note("a", Kind::Fact, vec![]),
            ]
        }
    }

    impl Notes for FakeNotes {
        fn write(&self, _note: NewNote, _now_ms: i64) -> Result<Note, NotesError> {
            Err(NotesError::Store("unused".to_owned()))
        }

        fn update(
            &self,
            id: &NoteId,
            patch: Patch,
            _expected: Option<u32>,
            author: Author,
            _now_ms: i64,
        ) -> Result<Note, NotesError> {
            if author != Author::User {
                return Err(NotesError::Invalid(
                    "the feed must change notes as the user".to_owned(),
                ));
            }
            if id.0 == "none" {
                return Err(NotesError::Missing(id.clone()));
            }
            self.patches
                .lock()
                .map_err(|error| NotesError::Store(error.to_string()))?
                .push((id.0.clone(), patch));
            Ok(note(&id.0, Kind::Task, vec![]))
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

        fn read(&self, id: &NoteId) -> Result<Option<NoteView>, NotesError> {
            let found = Self::all().into_iter().find(|note| note.id == *id);
            Ok(found.map(|note| {
                let linked_from = if note.id.0 == "a" {
                    vec![(NoteId("b".to_owned()), Relation::Supports)]
                } else {
                    vec![]
                };
                NoteView { note, linked_from }
            }))
        }

        fn feed(
            &self,
            filter: &NotesFilter,
            _after: Option<&NoteId>,
            limit: usize,
        ) -> Result<Page, NotesError> {
            let notes = Self::all()
                .into_iter()
                .filter(|note| filter.kind.is_none_or(|kind| kind == note.content.kind))
                .take(limit)
                .collect();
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

    /// Turns 1 to 4; the note comes from turns 2 and 3.
    struct FakeJournal;

    fn turn(seq: i64) -> Utterance {
        Utterance {
            seq,
            session_id: "s".to_owned(),
            channel: "input:mic".to_owned(),
            started_at_ms: seq * 1_000,
            ended_at_ms: seq * 1_000 + 500,
            text: format!("turn {seq}"),
            language: None,
            engine: "test".to_owned(),
        }
    }

    impl Journal for FakeJournal {
        fn append(&self, _u: NewUtterance) -> Result<Utterance, JournalError> {
            Ok(turn(1))
        }

        fn read_since(&self, cursor: Cursor, limit: usize) -> Result<Vec<Utterance>, JournalError> {
            Ok((cursor.0 + 1..=4).map(turn).take(limit).collect())
        }

        fn search(&self, _q: &str, _l: usize) -> Result<Vec<Utterance>, JournalError> {
            Ok(vec![])
        }

        fn latest(&self) -> Result<Cursor, JournalError> {
            Ok(Cursor(4))
        }

        fn ack(&self, _c: &str, _cursor: Cursor) -> Result<(), JournalError> {
            Ok(())
        }

        fn cursor_of(&self, _c: &str) -> Result<Cursor, JournalError> {
            Ok(Cursor(0))
        }
    }

    fn feed(notes: &Arc<FakeNotes>) -> NotesFeed {
        let notes: Arc<dyn Notes> = Arc::<FakeNotes>::clone(notes);
        NotesFeed::new(notes, Arc::new(FakeJournal), Box::new(|| 9_000))
    }

    #[test]
    fn notes_map_to_feed_notes_with_links_both_ways() {
        let store = feed(&Arc::new(FakeNotes::default()));
        let notes = store.notes(&Filter::default(), 10).unwrap();
        let [b, a] = notes.as_slice() else {
            panic!("two notes expected");
        };
        assert_eq!((b.kind.as_str(), b.source.kind.as_str()), ("task", "call"));
        assert_eq!(b.source.app.as_deref(), Some("Zoom"));
        assert_eq!(b.entities, ["Анна"]);
        assert_eq!(b.links[0].title, "title a");
        assert!(!b.links[0].incoming);
        assert_eq!(a.links[0].note_id, "b");
        assert!(a.links[0].incoming && a.links[0].relation == "supports");
        assert_eq!(store.revision().unwrap(), 7);
    }

    #[test]
    fn chips_and_text_choose_feed_or_search() {
        let store = feed(&Arc::new(FakeNotes::default()));
        let facts = Filter {
            kind: Some("fact".to_owned()),
            ..Filter::default()
        };
        assert_eq!(store.notes(&facts, 10).unwrap().len(), 1);
        let text = Filter {
            text: " title ".to_owned(),
            ..Filter::default()
        };
        assert_eq!(store.notes(&text, 10).unwrap().len(), 1);
    }

    #[test]
    fn pin_and_done_patch_the_note_as_the_user() {
        let notes = Arc::new(FakeNotes::default());
        let store = feed(&notes);
        store.set_pinned("b", true).unwrap();
        store.set_done("b", true).unwrap();
        store.set_done("b", false).unwrap();
        let patches = notes.patches.lock().unwrap();
        assert_eq!(patches[0].1.pinned, Some(true));
        assert_eq!(patches[1].1.status, Some(Status::Done));
        assert_eq!(patches[2].1.status, Some(Status::Active));
        drop(patches);
        assert!(matches!(
            store.set_pinned("none", true),
            Err(notes_feed_contract::FeedError::NoNote(_))
        ));
    }

    #[test]
    fn the_source_is_the_turns_of_the_note() {
        let store = feed(&Arc::new(FakeNotes::default()));
        let turns = store.turns("b").unwrap();
        let texts: Vec<&str> = turns.iter().map(|turn| turn.text.as_str()).collect();
        assert_eq!(texts, ["turn 2", "turn 3"]);
        store.turns("zzz").unwrap_err();
    }
}
