//! The I/O of the `voice-notes` module.
//!
//! [`SqliteNotes`] keeps each note as one JSON document in the same `SQLite`
//! file as the transcript journal. The document is the source of truth.
//! Generated columns and small tables index it, and full-text search (FTS5)
//! covers the words.

mod doc;
mod legacy;
mod ulid;

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use voice_notes_contract::{
    Author, Count, EntityType, Filter, Link, NewNote, Note, NoteId, NoteView, Notes, NotesError,
    Page, Patch, Relation, Source, Status,
};

use crate::doc::{NoteDoc, from_doc, to_doc};

/// How long a call waits for another process that holds the write lock.
const BUSY_TIMEOUT_MS: u64 = 5_000;

/// The schema. The journal owns `PRAGMA user_version` in the same file, so
/// this module keeps its own version in `schema_versions`. Every statement is
/// idempotent. Version 3 keeps each note as JSON; [`legacy::migrate`] moves
/// the notes of versions 1 and 2 into it.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS schema_versions (module TEXT PRIMARY KEY, version INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS note_docs (
    rid INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    doc TEXT NOT NULL CHECK (json_valid(doc)),
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL,
    kind TEXT GENERATED ALWAYS AS (json_extract(doc, '$.kind')) VIRTUAL,
    status TEXT GENERATED ALWAYS AS (json_extract(doc, '$.status')) VIRTUAL,
    source_type TEXT GENERATED ALWAYS AS (json_extract(doc, '$.source.type')) VIRTUAL,
    app TEXT GENERATED ALWAYS AS (json_extract(doc, '$.source.app.bundle_id')) VIRTUAL,
    pinned INTEGER GENERATED ALWAYS AS (json_extract(doc, '$.pinned')) VIRTUAL
);
CREATE INDEX IF NOT EXISTS note_docs_kind ON note_docs (kind, id);
CREATE INDEX IF NOT EXISTS note_docs_status ON note_docs (status, id);
CREATE INDEX IF NOT EXISTS note_docs_source_type ON note_docs (source_type, id);
CREATE INDEX IF NOT EXISTS note_docs_app ON note_docs (app, id);
CREATE INDEX IF NOT EXISTS note_docs_created ON note_docs (created_ms);
CREATE TABLE IF NOT EXISTS note_entities (
    rid INTEGER NOT NULL, kind TEXT NOT NULL, name TEXT NOT NULL COLLATE NOCASE
);
CREATE INDEX IF NOT EXISTS note_entities_by_name ON note_entities (name, rid);
CREATE INDEX IF NOT EXISTS note_entities_by_note ON note_entities (rid);
CREATE TABLE IF NOT EXISTS note_tags (rid INTEGER NOT NULL, tag TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS note_tags_by_tag ON note_tags (tag, rid);
CREATE INDEX IF NOT EXISTS note_tags_by_note ON note_tags (rid);
CREATE TABLE IF NOT EXISTS note_links (
    from_id TEXT NOT NULL, to_id TEXT NOT NULL, relation TEXT NOT NULL,
    PRIMARY KEY (from_id, to_id)
);
CREATE INDEX IF NOT EXISTS note_links_by_target ON note_links (to_id);
CREATE VIRTUAL TABLE IF NOT EXISTS note_fts USING fts5(
    title, summary, body, entities, tags, tokenize='unicode61 remove_diacritics 2'
);
CREATE TABLE IF NOT EXISTS note_changes (id INTEGER PRIMARY KEY CHECK (id = 1), n INTEGER NOT NULL);
INSERT OR IGNORE INTO note_changes (id, n) VALUES (1, 0);
";

/// The version that [`SCHEMA`] and [`legacy::migrate`] bring a file to.
const VERSION: i64 = 3;

fn fail(error: &rusqlite::Error) -> NotesError {
    NotesError::Store(error.to_string())
}

fn broken(error: &serde_json::Error) -> NotesError {
    NotesError::Store(format!("a stored note is not valid JSON: {error}"))
}

fn to_i64(limit: usize) -> i64 {
    i64::try_from(limit).unwrap_or(i64::MAX)
}

/// Make a safe FTS5 query from the words of a person: each word is quoted,
/// so no word can act as an operator, and the last word matches by prefix.
fn match_query(query: &str) -> Option<String> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(|word| format!("\"{}\"", word.replace('"', "\"\"")))
        .collect();
    let (last, rest) = words.split_last()?;
    let mut parts = rest.to_vec();
    parts.push(format!("{last}*"));
    Some(parts.join(" "))
}

/// The `WHERE` terms and the arguments of a filter. A filter with no state skips archived notes.
fn conditions(filter: &Filter) -> (Vec<String>, Vec<Value>) {
    let mut terms: Vec<String> = Vec::new();
    let mut args: Vec<Value> = Vec::new();
    let mut add = |term: &str, value: Value| {
        terms.push(term.to_owned());
        args.push(value);
    };
    if let Some(kind) = filter.kind {
        add("d.kind = ?", Value::Text(kind.word().to_owned()));
    }
    if let Some(kind) = filter.source_type {
        add("d.source_type = ?", Value::Text(kind.word().to_owned()));
    }
    if let Some(app) = &filter.app {
        add("d.app = ?", Value::Text(app.clone()));
    }
    if let Some(name) = &filter.entity {
        add(
            "EXISTS (SELECT 1 FROM note_entities e WHERE e.rid = d.rid AND e.name = ?)",
            Value::Text(name.clone()),
        );
    }
    if let Some(tag) = &filter.tag {
        add(
            "EXISTS (SELECT 1 FROM note_tags t WHERE t.rid = d.rid AND t.tag = ?)",
            Value::Text(tag.clone()),
        );
    }
    if let Some(ms) = filter.since_ms {
        add("d.created_ms >= ?", Value::Integer(ms));
    }
    if let Some(ms) = filter.until_ms {
        add("d.created_ms < ?", Value::Integer(ms));
    }
    match filter.status {
        Some(status) => add("d.status = ?", Value::Text(status.word().to_owned())),
        None => add(
            "d.status != ?",
            Value::Text(Status::Archived.word().to_owned()),
        ),
    }
    if let Some(pinned) = filter.pinned {
        add("d.pinned = ?", Value::Integer(i64::from(pinned)));
    }
    (terms, args)
}

/// A [`Notes`] catalog in a `SQLite` file.
#[derive(Debug)]
pub struct SqliteNotes {
    connection: Mutex<Connection>,
    ids: ulid::Generator,
}

impl SqliteNotes {
    /// Open the catalog in the file at `path`, and make or migrate its tables.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be opened.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, NotesError> {
        Self::prepare(Connection::open(path).map_err(|e| fail(&e))?)
    }

    /// A catalog in memory, for tests.
    ///
    /// # Errors
    ///
    /// Returns an error if `SQLite` fails.
    pub fn open_in_memory() -> Result<Self, NotesError> {
        Self::prepare(Connection::open_in_memory().map_err(|e| fail(&e))?)
    }

    fn prepare(connection: Connection) -> Result<Self, NotesError> {
        connection
            .busy_timeout(std::time::Duration::from_millis(BUSY_TIMEOUT_MS))
            .map_err(|e| fail(&e))?;
        connection
            .query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
            .map_err(|e| fail(&e))?;
        connection
            .execute_batch(&format!("BEGIN IMMEDIATE;{SCHEMA}"))
            .map_err(|e| fail(&e))?;
        let done = (|| {
            legacy::migrate(&connection)?;
            connection
                .execute(
                    "INSERT INTO schema_versions (module, version) VALUES ('voice-notes', ?1)
                     ON CONFLICT (module) DO UPDATE SET version = MAX(version, excluded.version)",
                    [VERSION],
                )
                .map_err(|e| fail(&e))?;
            connection.execute_batch("COMMIT").map_err(|e| fail(&e))
        })();
        if let Err(error) = done {
            drop(connection.execute_batch("ROLLBACK"));
            return Err(error);
        }
        Ok(Self {
            connection: Mutex::new(connection),
            ids: ulid::Generator::default(),
        })
    }

    fn connection(&self) -> MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn with_connection<T>(&self, work: impl FnOnce(&Connection) -> T) -> T {
        work(&self.connection())
    }

    /// Run `work` in a write transaction and count the change.
    fn change<T>(
        &self,
        work: impl FnOnce(&Transaction<'_>) -> Result<T, NotesError>,
    ) -> Result<T, NotesError> {
        self.with_connection(|connection| {
            let tx =
                Transaction::new_unchecked(connection, rusqlite::TransactionBehavior::Immediate)
                    .map_err(|e| fail(&e))?;
            let value = work(&tx)?;
            tx.execute("UPDATE note_changes SET n = n + 1", [])
                .map_err(|e| fail(&e))?;
            tx.commit().map_err(|e| fail(&e))?;
            Ok(value)
        })
    }

    fn counts(&self, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Count>, NotesError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare_cached(sql)?;
            let rows = statement.query_map(args, |row| {
                let n: i64 = row.get(1)?;
                Ok(Count {
                    name: row.get(0)?,
                    notes: u64::try_from(n).unwrap_or(0),
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| fail(&e))
    }

    fn query_notes(&self, sql: &str, args: Vec<Value>) -> Result<Vec<Note>, NotesError> {
        let docs = self.with_connection(|connection| {
            let mut statement = connection.prepare_cached(sql)?;
            let rows =
                statement.query_map(params_from_iter(args), |row| row.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()
        });
        docs.map_err(|e| fail(&e))?
            .iter()
            .map(|text| parse(text))
            .collect()
    }
}

fn parse(text: &str) -> Result<Note, NotesError> {
    serde_json::from_str::<NoteDoc>(text)
        .map(from_doc)
        .map_err(|e| broken(&e))
}

/// Read a note by id inside a transaction, with its row id.
fn load(tx: &Connection, id: &NoteId) -> Result<Option<(i64, Note)>, NotesError> {
    let row: Option<(i64, String)> = tx
        .query_row(
            "SELECT rid, doc FROM note_docs WHERE id = ?1",
            [&id.0],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| fail(&e))?;
    row.map(|(rid, text)| parse(&text).map(|note| (rid, note)))
        .transpose()
}

/// Rewrite the index rows of a note after its document changed.
pub(crate) fn reindex(tx: &Connection, rid: i64, note: &Note) -> Result<(), NotesError> {
    let run = || -> rusqlite::Result<()> {
        tx.execute("DELETE FROM note_entities WHERE rid = ?1", [rid])?;
        tx.execute("DELETE FROM note_tags WHERE rid = ?1", [rid])?;
        tx.execute("DELETE FROM note_fts WHERE rowid = ?1", [rid])?;
        tx.execute("DELETE FROM note_links WHERE from_id = ?1", [&note.id.0])?;
        for entity in &note.content.entities {
            tx.execute(
                "INSERT INTO note_entities (rid, kind, name) VALUES (?1, ?2, ?3)",
                params![rid, entity.kind.word(), entity.name],
            )?;
        }
        for tag in &note.content.tags {
            tx.execute(
                "INSERT INTO note_tags (rid, tag) VALUES (?1, ?2)",
                params![rid, tag],
            )?;
        }
        for link in &note.links {
            tx.execute(
                "INSERT OR REPLACE INTO note_links (from_id, to_id, relation) VALUES (?1, ?2, ?3)",
                params![note.id.0, link.to.0, link.relation.word()],
            )?;
        }
        let names: Vec<&str> = note
            .content
            .entities
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        tx.execute(
            "INSERT INTO note_fts (rowid, title, summary, body, entities, tags)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                rid,
                note.content.title,
                note.content.summary,
                note.content.body,
                names.join(" "),
                note.content.tags.join(" ")
            ],
        )?;
        Ok(())
    };
    run().map_err(|e| fail(&e))
}

/// Store a new note and index it. Used by writes and by the migration.
pub(crate) fn insert(tx: &Connection, note: &Note) -> Result<(), NotesError> {
    let text = serde_json::to_string(&to_doc(note)).map_err(|e| broken(&e))?;
    tx.execute(
        "INSERT INTO note_docs (id, doc, created_ms, updated_ms) VALUES (?1, ?2, ?3, ?4)",
        params![note.id.0, text, note.created_at_ms, note.updated_at_ms],
    )
    .map_err(|e| fail(&e))?;
    reindex(tx, tx.last_insert_rowid(), note)
}

fn save(tx: &Connection, rid: i64, note: &Note) -> Result<(), NotesError> {
    let text = serde_json::to_string(&to_doc(note)).map_err(|e| broken(&e))?;
    tx.execute(
        "UPDATE note_docs SET doc = ?2, updated_ms = ?3 WHERE rid = ?1",
        params![rid, text, note.updated_at_ms],
    )
    .map_err(|e| fail(&e))?;
    reindex(tx, rid, note)
}

fn apply(note: &mut Note, patch: Patch, author: Author, now_ms: i64) {
    let words = patch.touches_words();
    let others = patch.tags.is_some() || patch.links.is_some();
    patch.apply_to(&mut note.content);
    if let Some(status) = patch.status {
        note.status = status;
    }
    if let Some(pinned) = patch.pinned {
        note.pinned = pinned;
    }
    if let Some(links) = patch.links {
        note.links = links;
    }
    if let Some(source) = patch.source {
        note.source = source;
    }
    if words || others {
        if words && matches!(author, Author::User) {
            note.locked = true;
        }
        note.author = author;
    }
    note.revision += 1;
    note.updated_at_ms = now_ms;
}

impl Notes for SqliteNotes {
    fn write(&self, note: NewNote, now_ms: i64) -> Result<Note, NotesError> {
        let source: Source = note
            .source
            .ok_or_else(|| NotesError::Invalid("the note has no source".to_owned()))?;
        let stored = Note {
            id: NoteId(self.ids.next(now_ms)),
            content: note.content,
            source,
            links: note.links,
            status: Status::Active,
            pinned: false,
            locked: false,
            author: note.author,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
            revision: 1,
            legacy_id: None,
        };
        self.change(|tx| insert(tx, &stored))?;
        Ok(stored)
    }

    fn update(
        &self,
        id: &NoteId,
        patch: Patch,
        expected_revision: Option<u32>,
        author: Author,
        now_ms: i64,
    ) -> Result<Note, NotesError> {
        self.change(|tx| {
            let (rid, mut note) = load(tx, id)?.ok_or_else(|| NotesError::Missing(id.clone()))?;
            if expected_revision.is_some_and(|r| r != note.revision) {
                return Err(NotesError::Conflict(Box::new(note)));
            }
            apply(&mut note, patch, author, now_ms);
            save(tx, rid, &note)?;
            Ok(note)
        })
    }

    fn link(
        &self,
        from: &NoteId,
        to: &NoteId,
        relation: Relation,
        now_ms: i64,
    ) -> Result<Note, NotesError> {
        self.change(|tx| {
            let (rid, mut note) =
                load(tx, from)?.ok_or_else(|| NotesError::Missing(from.clone()))?;
            if let Some(same) = note.links.iter_mut().find(|l| &l.to == to) {
                same.relation = relation;
            } else {
                note.links.push(Link {
                    to: to.clone(),
                    relation,
                });
            }
            note.revision += 1;
            note.updated_at_ms = now_ms;
            save(tx, rid, &note)?;
            Ok(note)
        })
    }

    fn revision(&self) -> Result<i64, NotesError> {
        self.with_connection(|connection| {
            connection.query_row("SELECT n FROM note_changes", [], |row| row.get(0))
        })
        .map_err(|e| fail(&e))
    }

    fn read(&self, id: &NoteId) -> Result<Option<NoteView>, NotesError> {
        self.with_connection(|connection| {
            let Some((_, note)) = load(connection, id)? else {
                return Ok(None);
            };
            let mut statement = connection
                .prepare_cached(
                    "SELECT from_id, relation FROM note_links WHERE to_id = ?1 ORDER BY from_id",
                )
                .map_err(|e| fail(&e))?;
            let linked_from = statement
                .query_map([&id.0], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                .map_err(|e| fail(&e))?
                .into_iter()
                .filter_map(|(from, word)| Relation::from_word(&word).map(|r| (NoteId(from), r)))
                .collect();
            Ok(Some(NoteView { note, linked_from }))
        })
    }

    fn feed(
        &self,
        filter: &Filter,
        after: Option<&NoteId>,
        limit: usize,
    ) -> Result<Page, NotesError> {
        let (mut terms, mut args) = conditions(filter);
        if let Some(after) = after {
            terms.push("d.id < ?".to_owned());
            args.push(Value::Text(after.0.clone()));
        }
        let wanted = limit.max(1);
        args.push(Value::Integer(to_i64(wanted + 1)));
        let clause = if terms.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", terms.join(" AND "))
        };
        let mut notes = self.query_notes(
            &format!("SELECT d.doc FROM note_docs d {clause} ORDER BY d.id DESC LIMIT ?"),
            args,
        )?;
        let next = (notes.len() > wanted).then(|| {
            notes.truncate(wanted);
            notes.last().map(|n| n.id.clone())
        });
        Ok(Page {
            notes,
            next: next.flatten(),
        })
    }

    fn search(&self, query: &str, filter: &Filter, limit: usize) -> Result<Vec<Note>, NotesError> {
        let Some(expression) = match_query(query) else {
            return Ok(Vec::new());
        };
        let (mut terms, mut args) = conditions(filter);
        terms.insert(0, "note_fts MATCH ?".to_owned());
        args.insert(0, Value::Text(expression));
        args.push(Value::Integer(to_i64(limit.max(1))));
        self.query_notes(
            &format!(
                "SELECT d.doc FROM note_fts f JOIN note_docs d ON d.rid = f.rowid
                 WHERE {} ORDER BY bm25(note_fts), d.id DESC LIMIT ?",
                terms.join(" AND ")
            ),
            args,
        )
    }

    fn entities(&self, kind: Option<EntityType>) -> Result<Vec<Count>, NotesError> {
        self.counts(
            "SELECT name, COUNT(DISTINCT rid) AS n FROM note_entities
             WHERE ?1 IS NULL OR kind = ?1 GROUP BY name ORDER BY n DESC, name",
            params![kind.map(EntityType::word)],
        )
    }

    fn tags(&self) -> Result<Vec<Count>, NotesError> {
        self.counts(
            "SELECT tag, COUNT(*) AS n FROM note_tags GROUP BY tag ORDER BY n DESC, tag",
            [],
        )
    }
}

#[cfg(test)]
mod tests {
    use voice_notes_contract::{Content, Entity, Kind, SourceType};

    use super::*;

    fn source() -> Source {
        Source {
            kind: SourceType::Call,
            app: Some(voice_notes_contract::App {
                bundle_id: "us.zoom.xos".to_owned(),
                name: "Zoom".to_owned(),
            }),
            channel: "output:us.zoom.xos".to_owned(),
            from_seq: 1,
            to_seq: 2,
            captured_start_ms: 1_000,
            captured_end_ms: 2_000,
        }
    }

    fn agent() -> Author {
        Author::Agent {
            agent: "note-taker".to_owned(),
            model: Some("haiku".to_owned()),
        }
    }

    fn new(kind: Kind, title: &str, body: &str) -> NewNote {
        NewNote {
            content: Content {
                kind,
                title: title.to_owned(),
                summary: format!("About {title}."),
                body: body.to_owned(),
                language: "en".to_owned(),
                entities: vec![Entity {
                    kind: EntityType::Person,
                    name: "Ana".to_owned(),
                }],
                tags: vec!["launch".to_owned()],
                when: None,
                importance: 2,
                confidence: 0.8,
            },
            from_seq: 1,
            to_seq: 2,
            links: Vec::new(),
            author: agent(),
            source: Some(source()),
        }
    }

    fn id(note: &Note) -> NoteId {
        note.id.clone()
    }

    fn all() -> Filter {
        Filter::default()
    }

    #[test]
    fn a_note_round_trips_through_its_document() {
        let notes = SqliteNotes::open_in_memory().unwrap();
        let written = notes
            .write(new(Kind::Fact, "Launch", "It is in April."), 5_000)
            .unwrap();
        assert_eq!(written.id.0.len(), 26, "ULID");
        let view = notes.read(&id(&written)).unwrap().unwrap();
        assert_eq!(view.note, written, "read is what was written");
        assert_eq!(
            notes.read(&NoteId("x".to_owned())).unwrap(),
            None,
            "missing"
        );
    }

    #[test]
    fn the_feed_is_newest_first_in_pages_and_hides_archived_notes() {
        let notes = SqliteNotes::open_in_memory().unwrap();
        let mut ids = Vec::new();
        for (n, kind) in [Kind::Fact, Kind::Task, Kind::Idea].into_iter().enumerate() {
            let at = i64::try_from(n).unwrap();
            ids.push(id(&notes
                .write(new(kind, &format!("n{n}"), "Text."), 1_000 + at)
                .unwrap()));
        }
        let first = notes.feed(&all(), None, 2).unwrap();
        assert_eq!(
            first.notes.iter().map(id).collect::<Vec<_>>(),
            vec![ids[2].clone(), ids[1].clone()],
            "newest first"
        );
        let rest = notes.feed(&all(), first.next.as_ref(), 2).unwrap();
        assert_eq!(
            (rest.notes.iter().map(id).collect::<Vec<_>>(), rest.next),
            (vec![ids[0].clone()], None),
            "last page"
        );
        let patch = Patch {
            status: Some(Status::Archived),
            ..Patch::default()
        };
        notes
            .update(&ids[1], patch, None, Author::User, 2_000)
            .unwrap();
        assert_eq!(
            notes.feed(&all(), None, 10).unwrap().notes.len(),
            2,
            "archived is hidden"
        );
        let archived = Filter {
            status: Some(Status::Archived),
            ..all()
        };
        assert_eq!(
            notes.feed(&archived, None, 10).unwrap().notes.len(),
            1,
            "unless asked for"
        );
    }

    fn filter_with(change: impl FnOnce(&mut Filter)) -> Filter {
        let mut filter = all();
        change(&mut filter);
        filter
    }

    #[test]
    fn filters_cover_kind_source_app_entity_tag_date_and_pin() {
        let notes = SqliteNotes::open_in_memory().unwrap();
        let first = notes.write(new(Kind::Fact, "A", "Text."), 1_000).unwrap();
        let mut other = new(Kind::Idea, "B", "Text.");
        other.content.tags = vec!["other".to_owned()];
        other.content.entities = vec![Entity {
            kind: EntityType::Org,
            name: "Acme".to_owned(),
        }];
        other.source = Some(Source {
            kind: SourceType::SelfSpoken,
            app: None,
            channel: "input:mic".to_owned(),
            ..source()
        });
        let second = notes.write(other, 9_000).unwrap();
        let count = |f: &Filter| notes.feed(f, None, 10).unwrap().notes.len();
        let cases = [
            ("kind", filter_with(|f| f.kind = Some(Kind::Idea))),
            (
                "source type",
                filter_with(|f| f.source_type = Some(SourceType::Call)),
            ),
            (
                "app",
                filter_with(|f| f.app = Some("us.zoom.xos".to_owned())),
            ),
            (
                "entity, any case",
                filter_with(|f| f.entity = Some("acme".to_owned())),
            ),
            ("tag", filter_with(|f| f.tag = Some("launch".to_owned()))),
            ("since", filter_with(|f| f.since_ms = Some(5_000))),
            ("until", filter_with(|f| f.until_ms = Some(5_000))),
        ];
        for (what, filter) in &cases {
            assert_eq!(count(filter), 1, "{what}");
        }
        let pinned = filter_with(|f| f.pinned = Some(true));
        assert_eq!(count(&pinned), 0, "no pins yet");
        let pin = Patch {
            pinned: Some(true),
            ..Patch::default()
        };
        notes
            .update(&id(&first), pin, None, Author::User, 10_000)
            .unwrap();
        assert_eq!(count(&pinned), 1, "pinned");
        let ideas = filter_with(|f| f.kind = Some(Kind::Idea));
        assert_eq!(
            notes.search("B", &ideas, 10).unwrap()[0].id,
            second.id,
            "search with a filter"
        );
    }

    #[test]
    fn search_covers_every_word_field_and_follows_updates() {
        let notes = SqliteNotes::open_in_memory().unwrap();
        let mut n = new(Kind::Fact, "Купить молоко", "В субботу, большую бутылку.");
        n.content.language = "ru".to_owned();
        let ru = notes.write(n, 1).unwrap();
        notes
            .write(new(Kind::Idea, "Dentist", "Call the dentist tomorrow."), 2)
            .unwrap();
        let find = |q: &str| notes.search(q, &all(), 10).unwrap().len();
        assert_eq!(find("молок"), 1, "title, prefix");
        assert_eq!(find("TOMORROW"), 1, "body, case");
        assert_eq!(find("launch"), 2, "tags");
        assert_eq!(find("ana"), 2, "entities");
        assert_eq!(find("about dentist"), 1, "summary");
        assert_eq!(find("\""), 0, "a quote is plain text");
        assert_eq!(find("  "), 0, "blank");
        let patch = Patch {
            title: Some("Купить хлеб".to_owned()),
            summary: Some("Хлеб.".to_owned()),
            ..Patch::default()
        };
        notes.update(&id(&ru), patch, None, agent(), 3).unwrap();
        assert_eq!(find("хлеб"), 1, "the new title is found");
        assert_eq!(find("молоко"), 0, "the old title is gone from the index");
    }

    #[test]
    fn an_update_counts_revisions_checks_them_and_locks_user_edits() {
        let notes = SqliteNotes::open_in_memory().unwrap();
        let note = notes.write(new(Kind::Fact, "A", "Text."), 10).unwrap();
        let body = Patch {
            body: Some("User text.".to_owned()),
            ..Patch::default()
        };
        let edited = notes
            .update(&note.id, body, Some(1), Author::User, 20)
            .unwrap();
        assert_eq!(
            (
                edited.revision,
                edited.locked,
                edited.updated_at_ms,
                edited.created_at_ms
            ),
            (2, true, 20, 10),
            "user edit"
        );
        assert_eq!(edited.author, Author::User, "author");
        let stale = Patch {
            title: Some("B".to_owned()),
            ..Patch::default()
        };
        assert!(
            matches!(notes.update(&note.id, stale, Some(1), agent(), 30), Err(NotesError::Conflict(c)) if c.revision == 2),
            "conflict"
        );
        let pin = Patch {
            pinned: Some(true),
            ..Patch::default()
        };
        let pinned = notes.update(&note.id, pin, None, agent(), 40).unwrap();
        assert_eq!(
            pinned.author,
            Author::User,
            "a pin does not change the author"
        );
        assert!(
            matches!(
                notes.update(&NoteId("x".to_owned()), Patch::default(), None, agent(), 1),
                Err(NotesError::Missing(_))
            ),
            "missing"
        );
    }

    #[test]
    fn links_show_in_both_directions_and_the_revision_counts_changes() {
        let notes = SqliteNotes::open_in_memory().unwrap();
        let start = notes.revision().unwrap();
        let a = notes.write(new(Kind::Fact, "A", "Text."), 1).unwrap();
        let b = notes.write(new(Kind::Fact, "B", "Text."), 2).unwrap();
        notes.link(&b.id, &a.id, Relation::Supports, 3).unwrap();
        notes.link(&b.id, &a.id, Relation::Contradicts, 4).unwrap();
        let of_a = notes.read(&a.id).unwrap().unwrap();
        assert_eq!(
            of_a.linked_from,
            vec![(b.id.clone(), Relation::Contradicts)],
            "in"
        );
        let of_b = notes.read(&b.id).unwrap().unwrap().note;
        assert_eq!(
            of_b.links,
            vec![Link {
                to: a.id,
                relation: Relation::Contradicts
            }],
            "out, no duplicate"
        );
        assert_eq!(notes.revision().unwrap(), start + 4, "every change counts");
    }

    #[test]
    fn entities_and_tags_are_counted() {
        let notes = SqliteNotes::open_in_memory().unwrap();
        notes.write(new(Kind::Fact, "A", "Text."), 1).unwrap();
        let mut b = new(Kind::Fact, "B", "Text.");
        b.content.entities.push(Entity {
            kind: EntityType::Org,
            name: "Acme".to_owned(),
        });
        notes.write(b, 2).unwrap();
        let names = |c: Vec<Count>| c.into_iter().map(|c| (c.name, c.notes)).collect::<Vec<_>>();
        assert_eq!(
            names(notes.entities(None).unwrap()),
            vec![("Ana".to_owned(), 2), ("Acme".to_owned(), 1)],
            "most used first"
        );
        assert_eq!(
            names(notes.entities(Some(EntityType::Org)).unwrap()),
            vec![("Acme".to_owned(), 1)],
            "by type"
        );
        assert_eq!(
            names(notes.tags().unwrap()),
            vec![("launch".to_owned(), 2)],
            "tags"
        );
    }

    fn old_file(path: &Path, with_links: bool) {
        let old = Connection::open(path).unwrap();
        old.execute_batch(
            "CREATE TABLE schema_versions (module TEXT PRIMARY KEY, version INTEGER NOT NULL);
             CREATE TABLE notes (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, created_at_ms INTEGER NOT NULL,
                 category TEXT NOT NULL, tags TEXT NOT NULL, title TEXT NOT NULL,
                 body TEXT NOT NULL, from_seq INTEGER NOT NULL, to_seq INTEGER NOT NULL);
             CREATE VIRTUAL TABLE notes_fts USING fts5(
                 title, body, tags, content='notes', content_rowid='id');
             CREATE TRIGGER notes_ai AFTER INSERT ON notes BEGIN
                 INSERT INTO notes_fts(rowid, title, body, tags)
                     VALUES (new.id, new.title, new.body, new.tags);
             END;
             INSERT INTO notes (created_at_ms, category, tags, title, body, from_seq, to_seq) VALUES
                 (5000, 'learning', 'plan', 'Старая заметка', 'Сохранится. И второе предложение.', 1, 2),
                 (6000, 'shopping', 'milk', 'Buy milk', 'On Saturday.', 3, 3);",
        )
        .unwrap();
        old.execute_batch(if with_links {
            "INSERT INTO schema_versions VALUES ('voice-notes', 2);
             CREATE TABLE links (from_id INTEGER NOT NULL, to_id INTEGER NOT NULL, relation TEXT,
                 created_at_ms INTEGER NOT NULL, PRIMARY KEY (from_id, to_id));
             INSERT INTO links VALUES (2, 1, 'contradicts', 7000);"
        } else {
            "INSERT INTO schema_versions VALUES ('voice-notes', 1);"
        })
        .unwrap();
    }

    #[test]
    fn files_of_versions_1_and_2_migrate_and_keep_their_notes() {
        for with_links in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("transcripts.sqlite");
            old_file(&path, with_links);
            let notes = SqliteNotes::open(&path).unwrap();
            let page = notes.feed(&all(), None, 10).unwrap().notes;
            assert_eq!(page.len(), 2, "both notes kept");
            let (milk, old) = (&page[0], &page[1]);
            assert_eq!(
                (old.legacy_id, milk.legacy_id),
                (Some(1), Some(2)),
                "legacy ids"
            );
            assert_eq!(old.content.kind, Kind::Insight, "learning becomes insight");
            assert_eq!(old.content.language, "ru", "language");
            assert_eq!(old.content.summary, "Сохранится.", "first sentence");
            assert_eq!(
                (milk.content.kind, milk.content.tags.clone()),
                (Kind::Fact, vec!["milk".to_owned(), "shopping".to_owned()]),
                "unknown category becomes a tag"
            );
            assert_eq!(
                (old.source.from_seq, old.source.kind),
                (1, SourceType::Other),
                "range kept"
            );
            assert!(old.id < milk.id, "ULIDs keep the old order");
            assert_eq!(milk.links.len(), usize::from(with_links), "links kept");
            if with_links {
                assert_eq!(
                    milk.links[0],
                    Link {
                        to: old.id.clone(),
                        relation: Relation::Contradicts
                    },
                    "relation"
                );
                assert_eq!(
                    notes.read(&old.id).unwrap().unwrap().linked_from.len(),
                    1,
                    "reverse side"
                );
            }
            assert_eq!(
                notes.search("сохранится", &all(), 10).unwrap().len(),
                1,
                "searchable"
            );
            drop(notes);
            let again = SqliteNotes::open(&path).unwrap();
            assert_eq!(
                again.feed(&all(), None, 10).unwrap().notes.len(),
                2,
                "a second open adds nothing"
            );
            let legacy: i64 = Connection::open(&path)
                .unwrap()
                .query_row("SELECT COUNT(*) FROM notes_legacy", [], |r| r.get(0))
                .unwrap();
            assert_eq!(legacy, 2, "old rows stay in notes_legacy");
        }
    }
}
