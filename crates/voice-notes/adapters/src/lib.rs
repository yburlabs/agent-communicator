//! The I/O of the `voice-notes` module.
//!
//! [`SqliteNotes`] keeps the catalog in the same `SQLite` file as the
//! transcript journal, in its own tables, with full-text search (FTS5).

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::{Connection, OptionalExtension, Row, params};
use voice_notes_contract::{CategoryCount, Link, NewLink, NewNote, Note, Notes, NotesError};

/// How long a call waits for another process that holds the write lock.
const BUSY_TIMEOUT_MS: u64 = 5_000;

/// The schema. The journal owns `PRAGMA user_version` in the same file, so
/// this module keeps its own version in `schema_versions`.
///
/// Every statement is idempotent, so the same script also migrates a file
/// of an older version and keeps its notes: version 2 adds `links` and the
/// trigger that keeps the search index in step with an updated note.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS schema_versions (module TEXT PRIMARY KEY, version INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS notes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at_ms INTEGER NOT NULL,
    category TEXT NOT NULL,
    tags TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    from_seq INTEGER NOT NULL,
    to_seq INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS notes_by_category ON notes (category, id);
CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(
    title, body, tags, content='notes', content_rowid='id', tokenize='unicode61 remove_diacritics 2'
);
CREATE TRIGGER IF NOT EXISTS notes_ai AFTER INSERT ON notes BEGIN
    INSERT INTO notes_fts(rowid, title, body, tags) VALUES (new.id, new.title, new.body, new.tags);
END;
CREATE TRIGGER IF NOT EXISTS notes_au AFTER UPDATE ON notes BEGIN
    INSERT INTO notes_fts(notes_fts, rowid, title, body, tags)
        VALUES ('delete', old.id, old.title, old.body, old.tags);
    INSERT INTO notes_fts(rowid, title, body, tags) VALUES (new.id, new.title, new.body, new.tags);
END;
CREATE TABLE IF NOT EXISTS links (
    from_id INTEGER NOT NULL REFERENCES notes (id),
    to_id INTEGER NOT NULL REFERENCES notes (id),
    relation TEXT,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY (from_id, to_id)
);
CREATE INDEX IF NOT EXISTS links_by_target ON links (to_id);
INSERT INTO schema_versions (module, version) VALUES ('voice-notes', 2)
    ON CONFLICT (module) DO UPDATE SET version = MAX(version, excluded.version);
";

const COLUMNS: &str = "id, created_at_ms, category, tags, title, body, from_seq, to_seq";

fn fail(error: &rusqlite::Error) -> NotesError {
    NotesError::Store(error.to_string())
}

fn to_note(row: &Row<'_>) -> rusqlite::Result<Note> {
    let tags: String = row.get(3)?;
    Ok(Note {
        id: row.get(0)?,
        created_at_ms: row.get(1)?,
        content: NewNote {
            category: row.get(2)?,
            tags: tags.split_whitespace().map(str::to_owned).collect(),
            title: row.get(4)?,
            body: row.get(5)?,
            from_seq: row.get(6)?,
            to_seq: row.get(7)?,
        },
    })
}

fn to_link(row: &Row<'_>) -> rusqlite::Result<Link> {
    Ok(Link {
        content: NewLink {
            from_id: row.get(0)?,
            to_id: row.get(1)?,
            relation: row.get(2)?,
        },
        created_at_ms: row.get(3)?,
    })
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

/// A [`Notes`] catalog in a `SQLite` file.
#[derive(Debug)]
pub struct SqliteNotes {
    connection: Mutex<Connection>,
}

impl SqliteNotes {
    /// Open the catalog in the file at `path`, and make its tables if they do not exist.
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
            .execute_batch(&format!("BEGIN IMMEDIATE;{SCHEMA}COMMIT;"))
            .map_err(|e| fail(&e))?;
        Ok(Self {
            connection: Mutex::new(connection),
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

    fn query(&self, sql: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<Note>, NotesError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare_cached(sql)?;
            let rows = statement.query_map(args, to_note)?;
            rows.collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| fail(&e))
    }
}

impl Notes for SqliteNotes {
    fn write(&self, note: NewNote, now_ms: i64) -> Result<Note, NotesError> {
        let tags = note.tags.join(" ");
        let id = self
            .with_connection(|connection| {
                connection.execute(
                    "INSERT INTO notes (created_at_ms, category, tags, title, body, from_seq, to_seq)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![now_ms, note.category, tags, note.title, note.body, note.from_seq, note.to_seq],
                )?;
                Ok::<i64, rusqlite::Error>(connection.last_insert_rowid())
            })
            .map_err(|e| fail(&e))?;
        Ok(Note {
            id,
            created_at_ms: now_ms,
            content: note,
        })
    }

    fn update(&self, id: i64, note: NewNote) -> Result<Note, NotesError> {
        let tags = note.tags.join(" ");
        let changed = self
            .with_connection(|connection| {
                connection.execute(
                    "UPDATE notes SET category = ?2, tags = ?3, title = ?4, body = ?5,
                         from_seq = ?6, to_seq = ?7
                     WHERE id = ?1",
                    params![
                        id,
                        note.category,
                        tags,
                        note.title,
                        note.body,
                        note.from_seq,
                        note.to_seq
                    ],
                )
            })
            .map_err(|e| fail(&e))?;
        if changed == 0 {
            return Err(NotesError::Invalid(format!("there is no note {id}")));
        }
        self.read(id)?
            .ok_or_else(|| NotesError::Store(format!("note {id} vanished after the update")))
    }

    fn link(&self, link: NewLink, now_ms: i64) -> Result<Link, NotesError> {
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO links (from_id, to_id, relation, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (from_id, to_id) DO UPDATE SET relation = excluded.relation",
                params![link.from_id, link.to_id, link.relation, now_ms],
            )?;
            connection.query_row(
                "SELECT from_id, to_id, relation, created_at_ms FROM links
                 WHERE from_id = ?1 AND to_id = ?2",
                [link.from_id, link.to_id],
                to_link,
            )
        })
        .map_err(|e| fail(&e))
    }

    fn links_of(&self, id: i64) -> Result<Vec<Link>, NotesError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare_cached(
                "SELECT from_id, to_id, relation, created_at_ms FROM links
                 WHERE from_id = ?1 OR to_id = ?1 ORDER BY created_at_ms, from_id, to_id",
            )?;
            let rows = statement.query_map([id], to_link)?;
            rows.collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| fail(&e))
    }

    fn list(&self, category: Option<&str>, limit: usize) -> Result<Vec<Note>, NotesError> {
        let limit = to_i64(limit);
        category.map_or_else(
            || {
                self.query(
                    &format!("SELECT {COLUMNS} FROM notes ORDER BY id DESC LIMIT ?1"),
                    &[&limit],
                )
            },
            |category| {
                self.query(
                    &format!(
                        "SELECT {COLUMNS} FROM notes WHERE category = ?1 ORDER BY id DESC LIMIT ?2"
                    ),
                    &[&category, &limit],
                )
            },
        )
    }

    fn read(&self, id: i64) -> Result<Option<Note>, NotesError> {
        self.with_connection(|connection| {
            connection
                .query_row(
                    &format!("SELECT {COLUMNS} FROM notes WHERE id = ?1"),
                    [id],
                    to_note,
                )
                .optional()
        })
        .map_err(|e| fail(&e))
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<Note>, NotesError> {
        let Some(expression) = match_query(query) else {
            return Ok(Vec::new());
        };
        let qualified = COLUMNS
            .split(", ")
            .map(|c| format!("n.{c}"))
            .collect::<Vec<_>>()
            .join(", ");
        self.query(
            &format!(
                "SELECT {qualified} FROM notes_fts f JOIN notes n ON n.id = f.rowid
                 WHERE notes_fts MATCH ?1 ORDER BY bm25(notes_fts), n.id DESC LIMIT ?2"
            ),
            &[&expression, &to_i64(limit)],
        )
    }

    fn categories(&self) -> Result<Vec<CategoryCount>, NotesError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare_cached(
                "SELECT category, COUNT(*) FROM notes GROUP BY category ORDER BY category",
            )?;
            let rows = statement.query_map([], |row| {
                let count: i64 = row.get(1)?;
                Ok(CategoryCount {
                    name: row.get(0)?,
                    notes: u64::try_from(count).unwrap_or(0),
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| fail(&e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(category: &str, title: &str, body: &str) -> NewNote {
        NewNote {
            category: category.to_owned(),
            tags: vec!["milk".to_owned(), "weekend".to_owned()],
            title: title.to_owned(),
            body: body.to_owned(),
            from_seq: 1,
            to_seq: 2,
        }
    }

    #[test]
    fn a_note_round_trips_and_lists_newest_first() {
        let notes = SqliteNotes::open_in_memory().unwrap();
        let first = notes
            .write(new("shopping", "Buy milk", "On Saturday."), 100)
            .unwrap();
        let second = notes
            .write(new("work", "Call Anna", "About the plan."), 200)
            .unwrap();
        assert_eq!((first.id, second.id), (1, 2), "ids");
        assert_eq!(notes.read(1).unwrap(), Some(first.clone()), "read");
        assert_eq!(notes.read(9).unwrap(), None, "missing");
        assert_eq!(
            notes.list(None, 10).unwrap(),
            vec![second.clone(), first.clone()],
            "newest first"
        );
        assert_eq!(
            notes.list(Some("shopping"), 10).unwrap(),
            vec![first],
            "one category"
        );
        assert_eq!(notes.list(None, 1).unwrap(), vec![second], "limit");
    }

    #[test]
    fn search_covers_title_body_and_tags_in_both_languages() {
        let notes = SqliteNotes::open_in_memory().unwrap();
        notes
            .write(
                new("shopping", "Купить молоко", "В субботу, большую бутылку."),
                1,
            )
            .unwrap();
        notes
            .write(new("work", "Dentist", "Call the dentist tomorrow."), 2)
            .unwrap();
        assert_eq!(notes.search("молок", 10).unwrap().len(), 1, "title, prefix");
        assert_eq!(notes.search("TOMORROW", 10).unwrap().len(), 1, "body, case");
        assert_eq!(notes.search("weekend", 10).unwrap().len(), 2, "tags");
        assert!(notes.search("\"", 10).is_ok(), "a quote is plain text");
        assert!(notes.search("  ", 10).unwrap().is_empty(), "blank");
    }

    #[test]
    fn categories_count_their_notes() {
        let notes = SqliteNotes::open_in_memory().unwrap();
        notes.write(new("work", "a", "b."), 1).unwrap();
        notes.write(new("work", "c", "d."), 2).unwrap();
        notes.write(new("home", "e", "f."), 3).unwrap();
        assert_eq!(
            notes.categories().unwrap(),
            vec![
                CategoryCount {
                    name: "home".to_owned(),
                    notes: 1
                },
                CategoryCount {
                    name: "work".to_owned(),
                    notes: 2
                },
            ],
            "sorted by name"
        );
    }

    #[test]
    fn two_connections_share_one_file_and_reopen_keeps_notes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcripts.sqlite");
        let writer = SqliteNotes::open(&path).unwrap();
        let reader = SqliteNotes::open(&path).unwrap();
        writer.write(new("work", "a", "b."), 1).unwrap();
        assert_eq!(
            reader.list(None, 10).unwrap().len(),
            1,
            "reader sees the writer"
        );
        drop((writer, reader));
        assert_eq!(
            SqliteNotes::open(&path)
                .unwrap()
                .list(None, 10)
                .unwrap()
                .len(),
            1,
            "reopened"
        );
    }

    #[test]
    fn an_update_replaces_the_content_and_the_search_follows() {
        let notes = SqliteNotes::open_in_memory().unwrap();
        let first = notes
            .write(new("fact", "Old title", "Cats sleep."), 100)
            .unwrap();
        let mut better = new("idea", "Dogs bark", "Dogs bark at night.");
        better.to_seq = 9;
        let updated = notes.update(first.id, better.clone()).unwrap();
        assert_eq!(
            (updated.id, updated.created_at_ms, updated.content),
            (first.id, 100, better),
            "same id and time, new content"
        );
        assert!(
            notes.search("cats", 10).unwrap().is_empty(),
            "old text gone"
        );
        assert_eq!(notes.search("dogs", 10).unwrap().len(), 1, "new text found");
        assert!(
            matches!(
                notes.update(9, new("a", "b", "c.")),
                Err(NotesError::Invalid(_))
            ),
            "no such note"
        );
    }

    fn pair() -> NewLink {
        NewLink {
            from_id: 1,
            to_id: 2,
            relation: Some("from".to_owned()),
        }
    }

    #[test]
    fn links_show_in_both_directions_and_a_repeat_changes_the_relation() {
        let notes = SqliteNotes::open_in_memory().unwrap();
        for title in ["a", "b", "c"] {
            notes.write(new("fact", title, "x."), 1).unwrap();
        }
        let made = notes.link(pair(), 10).unwrap();
        assert_eq!(made.created_at_ms, 10, "time");
        notes
            .link(
                NewLink {
                    from_id: 3,
                    to_id: 1,
                    relation: None,
                },
                20,
            )
            .unwrap();
        let of_one = notes.links_of(1).unwrap();
        assert_eq!(of_one.len(), 2, "out and in");
        assert_eq!(notes.links_of(2).unwrap().len(), 1, "in only");
        let again = notes
            .link(
                NewLink {
                    relation: Some("source".to_owned()),
                    ..pair()
                },
                30,
            )
            .unwrap();
        assert_eq!(
            (again.content.relation, again.created_at_ms),
            (Some("source".to_owned()), 10),
            "new relation, first time"
        );
        assert_eq!(notes.links_of(1).unwrap().len(), 2, "no duplicate");
    }

    #[test]
    fn a_file_of_version_1_migrates_and_keeps_its_notes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcripts.sqlite");
        {
            let old = Connection::open(&path).unwrap();
            old.execute_batch(
                "CREATE TABLE schema_versions (module TEXT PRIMARY KEY, version INTEGER NOT NULL);
                 CREATE TABLE notes (
                     id INTEGER PRIMARY KEY AUTOINCREMENT, created_at_ms INTEGER NOT NULL,
                     category TEXT NOT NULL, tags TEXT NOT NULL, title TEXT NOT NULL,
                     body TEXT NOT NULL, from_seq INTEGER NOT NULL, to_seq INTEGER NOT NULL);
                 CREATE VIRTUAL TABLE notes_fts USING fts5(
                     title, body, tags, content='notes', content_rowid='id',
                     tokenize='unicode61 remove_diacritics 2');
                 CREATE TRIGGER notes_ai AFTER INSERT ON notes BEGIN
                     INSERT INTO notes_fts(rowid, title, body, tags)
                         VALUES (new.id, new.title, new.body, new.tags);
                 END;
                 INSERT INTO schema_versions VALUES ('voice-notes', 1);
                 INSERT INTO notes (created_at_ms, category, tags, title, body, from_seq, to_seq)
                     VALUES (5, 'work', 'plan', 'Old note', 'Kept after the migration.', 1, 2);
                 INSERT INTO notes_fts(rowid, title, body, tags)
                     VALUES (1, 'Old note', 'Kept after the migration.', 'plan');",
            )
            .unwrap();
        };
        let notes = SqliteNotes::open(&path).unwrap();
        assert_eq!(
            notes.read(1).unwrap().unwrap().content.title,
            "Old note",
            "kept"
        );
        assert_eq!(
            notes.search("migration", 10).unwrap().len(),
            1,
            "still searchable"
        );
        let second = notes.write(new("work", "New", "Second."), 6).unwrap();
        notes
            .link(
                NewLink {
                    from_id: second.id,
                    to_id: 1,
                    relation: None,
                },
                7,
            )
            .unwrap();
        notes
            .update(1, new("work", "Renamed", "Edited text."))
            .unwrap();
        assert_eq!(
            notes.search("renamed", 10).unwrap().len(),
            1,
            "update indexed"
        );
        let version: i64 = notes.with_connection(|c| {
            c.query_row(
                "SELECT version FROM schema_versions WHERE module = 'voice-notes'",
                [],
                |row| row.get(0),
            )
            .unwrap()
        });
        assert_eq!(version, 2, "version recorded");
        drop(notes);
        assert_eq!(
            SqliteNotes::open(&path).unwrap().links_of(1).unwrap().len(),
            1,
            "a second open is harmless"
        );
    }
}
