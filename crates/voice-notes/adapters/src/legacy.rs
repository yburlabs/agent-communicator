//! Move the notes of version 1 and 2 (integer ids, a category, a free relation
//! on a link) into the JSON model of version 3. The old tables stay in the file
//! as `notes_legacy` and `links_legacy`, so no data is lost.

use std::collections::HashMap;

use rusqlite::Connection;
use voice_notes_contract::{
    Author, Content, Kind, Link, Note, NoteId, Relation, Source, SourceType, Status,
};

use crate::{fail, insert, ulid};
use voice_notes_contract::NotesError;

fn table_exists(connection: &Connection, name: &str) -> Result<bool, NotesError> {
    connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |row| row.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .map_err(|e| fail(&e))
}

/// The kind that an old category becomes.
fn kind_of(category: &str) -> Option<Kind> {
    match category {
        "fact" => Some(Kind::Fact),
        "idea" => Some(Kind::Idea),
        "decision" => Some(Kind::Decision),
        "learning" => Some(Kind::Insight),
        "person" => Some(Kind::Person),
        "source" => Some(Kind::Resource),
        "task" => Some(Kind::Task),
        "question" => Some(Kind::Question),
        _ => None,
    }
}

/// The first sentence of a text, at most 200 characters.
fn first_sentence(text: &str) -> String {
    let mut sentence = String::new();
    for c in text.chars() {
        sentence.push(c);
        if matches!(c, '.' | '!' | '?') {
            break;
        }
    }
    sentence.trim().chars().take(200).collect()
}

fn language_of(text: &str) -> &'static str {
    if text.chars().any(|c| ('\u{400}'..='\u{4FF}').contains(&c)) {
        "ru"
    } else {
        "en"
    }
}

struct Row {
    id: i64,
    created_at_ms: i64,
    category: String,
    tags: String,
    title: String,
    body: String,
    from_seq: i64,
    to_seq: i64,
}

fn read_rows(connection: &Connection) -> Result<Vec<Row>, NotesError> {
    let mut statement = connection
        .prepare(
            "SELECT id, created_at_ms, category, tags, title, body, from_seq, to_seq
             FROM notes ORDER BY id",
        )
        .map_err(|e| fail(&e))?;
    statement
        .query_map([], |row| {
            Ok(Row {
                id: row.get(0)?,
                created_at_ms: row.get(1)?,
                category: row.get(2)?,
                tags: row.get(3)?,
                title: row.get(4)?,
                body: row.get(5)?,
                from_seq: row.get(6)?,
                to_seq: row.get(7)?,
            })
        })
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|e| fail(&e))
}

fn read_links(connection: &Connection) -> Result<Vec<(i64, i64, Option<String>)>, NotesError> {
    if !table_exists(connection, "links")? {
        return Ok(Vec::new());
    }
    let mut statement = connection
        .prepare(
            "SELECT from_id, to_id, relation FROM links ORDER BY created_at_ms, from_id, to_id",
        )
        .map_err(|e| fail(&e))?;
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|e| fail(&e))
}

/// The note that an old row becomes.
fn convert(
    row: Row,
    ids: &HashMap<i64, NoteId>,
    links: &[(i64, i64, Option<String>)],
) -> Option<Note> {
    let mapped = kind_of(&row.category);
    let mut tags: Vec<String> = row.tags.split_whitespace().map(str::to_owned).collect();
    if mapped.is_none() && !tags.contains(&row.category) && tags.len() < 5 {
        tags.push(row.category.clone());
    }
    tags.truncate(5);
    let relations = links
        .iter()
        .filter(|(from, _, _)| *from == row.id)
        .filter_map(|(_, to, relation)| {
            Some(Link {
                to: ids.get(to)?.clone(),
                relation: if relation.as_deref() == Some("contradicts") {
                    Relation::Contradicts
                } else {
                    Relation::About
                },
            })
        })
        .collect();
    Some(Note {
        id: ids.get(&row.id)?.clone(),
        content: Content {
            kind: mapped.unwrap_or(Kind::Fact),
            summary: first_sentence(&row.body),
            language: language_of(&row.body).to_owned(),
            title: row.title,
            body: row.body,
            entities: Vec::new(),
            tags,
            when: None,
            importance: 2,
            confidence: 0.7,
        },
        source: Source {
            kind: SourceType::Other,
            app: None,
            channel: String::new(),
            from_seq: row.from_seq,
            to_seq: row.to_seq,
            captured_start_ms: row.created_at_ms,
            captured_end_ms: row.created_at_ms,
        },
        links: relations,
        status: Status::Active,
        pinned: false,
        locked: false,
        author: Author::Agent {
            agent: "legacy".to_owned(),
            model: None,
        },
        created_at_ms: row.created_at_ms,
        updated_at_ms: row.created_at_ms,
        revision: 1,
        legacy_id: Some(row.id),
    })
}

/// Move the old notes, if the file has any. The caller holds the write lock.
pub(crate) fn migrate(connection: &Connection) -> Result<(), NotesError> {
    if !table_exists(connection, "notes")? {
        return Ok(());
    }
    let rows = read_rows(connection)?;
    let ids: HashMap<i64, NoteId> = rows
        .iter()
        .map(|r| {
            (
                r.id,
                NoteId(ulid::encode(
                    r.created_at_ms,
                    u128::from(r.id.unsigned_abs()),
                )),
            )
        })
        .collect();
    let links = read_links(connection)?;
    for row in rows {
        if let Some(note) = convert(row, &ids, &links) {
            insert(connection, &note)?;
        }
    }
    connection
        .execute_batch(
            "DROP TRIGGER IF EXISTS notes_ai;
             DROP TRIGGER IF EXISTS notes_au;
             DROP TABLE IF EXISTS notes_fts;
             ALTER TABLE notes RENAME TO notes_legacy;
             DROP INDEX IF EXISTS notes_by_category;
             DROP INDEX IF EXISTS links_by_target;",
        )
        .map_err(|e| fail(&e))?;
    if table_exists(connection, "links")? {
        connection
            .execute_batch("ALTER TABLE links RENAME TO links_legacy;")
            .map_err(|e| fail(&e))?;
    }
    Ok(())
}
