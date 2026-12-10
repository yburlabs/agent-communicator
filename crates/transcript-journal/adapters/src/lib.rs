//! The I/O of the `transcript-journal` module.
//!
//! [`SqliteJournal`] keeps the journal in one `SQLite` file with full-text
//! search (FTS5). The app writes it. Another process, such as the MCP
//! server of an agent, can read it at the same time (WAL mode).

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use rusqlite::{Connection, OptionalExtension, Row, params};
use transcript_journal_contract::{Cursor, Journal, JournalError, NewUtterance, Utterance};

/// How long a call waits for another process that holds the write lock.
const BUSY_TIMEOUT_MS: u32 = 5_000;

/// The schema, as one step. A later step goes after it with a new `user_version`.
const SCHEMA: &str = "
CREATE TABLE utterances (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL,
    channel TEXT NOT NULL,
    started_at_ms INTEGER NOT NULL,
    ended_at_ms INTEGER NOT NULL,
    text TEXT NOT NULL,
    language TEXT,
    engine TEXT NOT NULL
);
CREATE VIRTUAL TABLE utterances_fts USING fts5(
    text, content='utterances', content_rowid='seq', tokenize='unicode61 remove_diacritics 2'
);
CREATE TRIGGER utterances_ai AFTER INSERT ON utterances BEGIN
    INSERT INTO utterances_fts(rowid, text) VALUES (new.seq, new.text);
END;
CREATE TABLE consumers (
    name TEXT PRIMARY KEY,
    cursor INTEGER NOT NULL
);
PRAGMA user_version = 1;
";

const COLUMNS: &str =
    "seq, session_id, channel, started_at_ms, ended_at_ms, text, language, engine";

fn fail(error: &rusqlite::Error) -> JournalError {
    JournalError {
        reason: error.to_string(),
    }
}

fn to_utterance(row: &Row<'_>) -> rusqlite::Result<Utterance> {
    Ok(Utterance {
        seq: row.get(0)?,
        session_id: row.get(1)?,
        channel: row.get(2)?,
        started_at_ms: row.get(3)?,
        ended_at_ms: row.get(4)?,
        text: row.get(5)?,
        language: row.get(6)?,
        engine: row.get(7)?,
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

/// A [`Journal`] in a `SQLite` file.
#[derive(Debug)]
pub struct SqliteJournal {
    connection: Mutex<Connection>,
}

impl SqliteJournal {
    /// Open the journal at `path`, and make it if it does not exist.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be opened or its schema is newer than this app.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, JournalError> {
        let connection = Connection::open(path).map_err(|e| fail(&e))?;
        Self::prepare(connection)
    }

    /// A journal in memory, for tests.
    ///
    /// # Errors
    ///
    /// Returns an error if `SQLite` fails.
    pub fn open_in_memory() -> Result<Self, JournalError> {
        Self::prepare(Connection::open_in_memory().map_err(|e| fail(&e))?)
    }

    fn prepare(connection: Connection) -> Result<Self, JournalError> {
        connection
            .busy_timeout(std::time::Duration::from_millis(u64::from(BUSY_TIMEOUT_MS)))
            .map_err(|e| fail(&e))?;
        // WAL lets an agent read while the app writes. In memory it stays "memory", which is fine.
        connection
            .query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
            .map_err(|e| fail(&e))?;
        connection
            .execute_batch("PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")
            .map_err(|e| fail(&e))?;
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| fail(&e))?;
        match version {
            0 => connection
                .execute_batch(&format!("BEGIN IMMEDIATE;{SCHEMA}COMMIT;"))
                .map_err(|e| fail(&e))?,
            1 => {}
            newer => {
                return Err(JournalError {
                    reason: format!("the journal has schema {newer}, and this app knows schema 1"),
                });
            }
        }
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    fn connection(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn with_connection<T>(&self, work: impl FnOnce(&Connection) -> T) -> T {
        work(&self.connection())
    }

    fn query(
        &self,
        sql: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> Result<Vec<Utterance>, JournalError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare_cached(sql)?;
            let rows = statement.query_map(args, to_utterance)?;
            rows.collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| fail(&e))
    }
}

impl Journal for SqliteJournal {
    fn append(&self, utterance: NewUtterance) -> Result<Utterance, JournalError> {
        let seq = self
            .with_connection(|connection| {
                connection.execute(
                    "INSERT INTO utterances (session_id, channel, started_at_ms, ended_at_ms, text, language, engine)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        utterance.session_id,
                        utterance.channel,
                        utterance.started_at_ms,
                        utterance.ended_at_ms,
                        utterance.text,
                        utterance.language,
                        utterance.engine,
                    ],
                )?;
                Ok::<i64, rusqlite::Error>(connection.last_insert_rowid())
            })
            .map_err(|e| fail(&e))?;
        Ok(Utterance {
            seq,
            session_id: utterance.session_id,
            channel: utterance.channel,
            started_at_ms: utterance.started_at_ms,
            ended_at_ms: utterance.ended_at_ms,
            text: utterance.text,
            language: utterance.language,
            engine: utterance.engine,
        })
    }

    fn read_since(&self, cursor: Cursor, limit: usize) -> Result<Vec<Utterance>, JournalError> {
        self.query(
            &format!("SELECT {COLUMNS} FROM utterances WHERE seq > ?1 ORDER BY seq LIMIT ?2"),
            &[&cursor.0, &to_i64(limit)],
        )
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<Utterance>, JournalError> {
        let Some(expression) = match_query(query) else {
            return Ok(Vec::new());
        };
        let qualified = COLUMNS
            .split(", ")
            .map(|c| format!("u.{c}"))
            .collect::<Vec<_>>()
            .join(", ");
        self.query(
            &format!(
                "SELECT {qualified} FROM utterances_fts f JOIN utterances u ON u.seq = f.rowid
                 WHERE utterances_fts MATCH ?1 ORDER BY bm25(utterances_fts), u.seq DESC LIMIT ?2"
            ),
            &[&expression, &to_i64(limit)],
        )
    }

    fn latest(&self) -> Result<Cursor, JournalError> {
        let seq: Option<i64> = self
            .with_connection(|c| {
                c.query_row("SELECT MAX(seq) FROM utterances", [], |row| row.get(0))
            })
            .map_err(|e| fail(&e))?;
        Ok(Cursor(seq.unwrap_or(0)))
    }

    fn ack(&self, consumer: &str, cursor: Cursor) -> Result<(), JournalError> {
        // MAX keeps the cursor from moving back.
        self.connection()
            .execute(
                "INSERT INTO consumers (name, cursor) VALUES (?1, ?2)
                 ON CONFLICT(name) DO UPDATE SET cursor = MAX(cursor, excluded.cursor)",
                params![consumer, cursor.0],
            )
            .map_err(|e| fail(&e))?;
        Ok(())
    }

    fn cursor_of(&self, consumer: &str) -> Result<Cursor, JournalError> {
        let cursor: Option<i64> = self
            .with_connection(|c| {
                c.query_row(
                    "SELECT cursor FROM consumers WHERE name = ?1",
                    [consumer],
                    |row| row.get(0),
                )
                .optional()
            })
            .map_err(|e| fail(&e))?;
        Ok(Cursor(cursor.unwrap_or(0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(text: &str) -> NewUtterance {
        NewUtterance {
            session_id: "s1".to_owned(),
            channel: "input:mic".to_owned(),
            started_at_ms: 10,
            ended_at_ms: 20,
            text: text.to_owned(),
            language: Some("ru".to_owned()),
            engine: "tinyasr en-ru-uk".to_owned(),
        }
    }

    #[test]
    fn append_numbers_utterances_and_read_since_pages() {
        let journal = SqliteJournal::open_in_memory().unwrap();
        assert_eq!(journal.latest().unwrap(), Cursor(0), "empty");
        let first = journal.append(new("первая мысль")).unwrap();
        let second = journal.append(new("вторая мысль")).unwrap();
        assert_eq!((first.seq, second.seq), (1, 2), "numbers");
        assert_eq!(journal.latest().unwrap(), Cursor(2), "latest");
        let all = journal.read_since(Cursor(0), 10).unwrap();
        assert_eq!(all, vec![first, second.clone()], "all, oldest first");
        assert_eq!(
            journal.read_since(Cursor(1), 10).unwrap(),
            vec![second],
            "after the cursor"
        );
        assert_eq!(journal.read_since(Cursor(0), 1).unwrap().len(), 1, "limit");
        assert!(
            journal.read_since(Cursor(2), 10).unwrap().is_empty(),
            "nothing new"
        );
    }

    #[test]
    fn search_finds_words_in_russian_and_english_by_prefix() {
        let journal = SqliteJournal::open_in_memory().unwrap();
        journal.append(new("Нужно купить молоко и хлеб")).unwrap();
        journal.append(new("Call the dentist tomorrow")).unwrap();
        let found = journal.search("молок", 10).unwrap();
        assert_eq!(found.len(), 1, "prefix match");
        assert!(
            found.first().is_some_and(|u| u.text.contains("молоко")),
            "right row"
        );
        assert_eq!(
            journal.search("DENTIST tomorrow", 10).unwrap().len(),
            1,
            "case and two words"
        );
        assert!(
            journal.search("nothing", 10).unwrap().is_empty(),
            "no match"
        );
    }

    #[test]
    fn search_treats_operators_and_quotes_as_plain_text() {
        let journal = SqliteJournal::open_in_memory().unwrap();
        journal.append(new("one OR two")).unwrap();
        assert!(journal.search("\"", 10).is_ok(), "a lone quote");
        assert!(journal.search("NEAR(", 10).is_ok(), "an operator");
        assert!(journal.search("   ", 10).unwrap().is_empty(), "blank query");
    }

    #[test]
    fn each_consumer_has_a_cursor_that_never_moves_back() {
        let journal = SqliteJournal::open_in_memory().unwrap();
        assert_eq!(
            journal.cursor_of("claude").unwrap(),
            Cursor(0),
            "new consumer"
        );
        journal.ack("claude", Cursor(5)).unwrap();
        journal.ack("claude", Cursor(3)).unwrap();
        journal.ack("other", Cursor(1)).unwrap();
        assert_eq!(
            journal.cursor_of("claude").unwrap(),
            Cursor(5),
            "no move back"
        );
        assert_eq!(journal.cursor_of("other").unwrap(), Cursor(1), "own cursor");
    }

    #[test]
    fn a_file_journal_survives_a_reopen_and_a_second_reader() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcripts.sqlite");
        let writer = SqliteJournal::open(&path).unwrap();
        writer.append(new("привет")).unwrap();
        let reader = SqliteJournal::open(&path).unwrap();
        writer.append(new("мир")).unwrap();
        assert_eq!(
            reader.read_since(Cursor(0), 10).unwrap().len(),
            2,
            "reader sees the writer"
        );
        drop((writer, reader));
        assert_eq!(
            SqliteJournal::open(&path).unwrap().latest().unwrap(),
            Cursor(2),
            "reopened"
        );
    }

    #[test]
    fn a_newer_schema_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("j.sqlite");
        Connection::open(&path)
            .unwrap()
            .execute_batch("PRAGMA user_version = 99;")
            .unwrap();
        let error = SqliteJournal::open(&path).unwrap_err();
        assert!(error.reason.contains("schema 99"), "{error}");
    }
}
