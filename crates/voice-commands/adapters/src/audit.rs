//! The audit table in the journal file.

use std::io::Write as _;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use rusqlite::Connection;
use voice_commands_contract::{Audit, AuditEntry};

/// Writes each command that the app recognized to the table `command_audit`.
#[derive(Debug)]
pub struct SqliteAudit {
    db: Mutex<Connection>,
}

impl SqliteAudit {
    /// Open the table in the file `path`, and make it if it is missing.
    ///
    /// # Errors
    ///
    /// Gives an error if the file cannot open.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let db = Connection::open(path).map_err(|e| e.to_string())?;
        Self::with(db)
    }

    fn with(db: Connection) -> Result<Self, String> {
        db.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS command_audit (
               id INTEGER PRIMARY KEY,
               at_ms INTEGER NOT NULL,
               channel TEXT NOT NULL,
               heard TEXT NOT NULL,
               command TEXT NOT NULL,
               argument TEXT NOT NULL,
               result TEXT NOT NULL
             );",
        )
        .map_err(|e| e.to_string())?;
        Ok(Self { db: Mutex::new(db) })
    }

    /// The rows, oldest first.
    ///
    /// # Errors
    ///
    /// Gives an error if the read fails.
    pub fn rows(&self) -> Result<Vec<AuditEntry>, String> {
        read(&self.db.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

fn read(db: &Connection) -> Result<Vec<AuditEntry>, String> {
    {
        let mut statement = db
            .prepare("SELECT at_ms, channel, heard, command, argument, result FROM command_audit ORDER BY id")
            .map_err(|e| e.to_string())?;
        statement
            .query_map([], |row| {
                Ok(AuditEntry {
                    at_ms: row.get(0)?,
                    channel: row.get(1)?,
                    heard: row.get(2)?,
                    command: row.get(3)?,
                    argument: row.get(4)?,
                    result: row.get(5)?,
                })
            })
            .and_then(Iterator::collect)
            .map_err(|e| e.to_string())
    }
}

fn write(db: &Connection, entry: &AuditEntry) -> rusqlite::Result<usize> {
    db.execute(
        "INSERT INTO command_audit (at_ms, channel, heard, command, argument, result) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (&entry.at_ms, &entry.channel, &entry.heard, &entry.command, &entry.argument, &entry.result),
    )
}

impl Audit for SqliteAudit {
    fn record(&self, entry: &AuditEntry) {
        let written = write(
            &self.db.lock().unwrap_or_else(PoisonError::into_inner),
            entry,
        );
        if let Err(error) = written {
            // Nothing more can be done if stderr is closed.
            let _ignored = writeln!(std::io::stderr(), "voice-commands: audit: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_survive() {
        let dir = tempfile::tempdir().unwrap();
        let audit = SqliteAudit::open(dir.path().join("j.sqlite")).unwrap();
        let entry = AuditEntry {
            at_ms: 5,
            channel: "input:mic".to_owned(),
            heard: "стоп".to_owned(),
            command: "stop".to_owned(),
            argument: String::new(),
            result: "stopped".to_owned(),
        };
        audit.record(&entry);
        assert_eq!(audit.rows().unwrap(), [entry]);
    }
}
