//! The JSON document of a note: the source of truth in the store, and the
//! shape that `NOTE_SCHEMA` describes.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use voice_notes_contract as c;

/// Make a document enum that mirrors a contract enum, with the same words.
macro_rules! mirror {
    ($doc:ident, $real:ident { $($variant:ident => $word:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
        pub(crate) enum $doc { $(#[serde(rename = $word)] $variant),+ }

        impl From<c::$real> for $doc {
            fn from(value: c::$real) -> Self {
                match value { $(c::$real::$variant => Self::$variant),+ }
            }
        }

        impl From<$doc> for c::$real {
            fn from(value: $doc) -> Self {
                match value { $($doc::$variant => Self::$variant),+ }
            }
        }
    };
}

mirror!(KindDoc, Kind {
    Fact => "fact", Idea => "idea", Insight => "insight", Decision => "decision",
    Task => "task", Question => "question", Person => "person", Event => "event",
    Quote => "quote", Resource => "resource",
});
mirror!(SourceTypeDoc, SourceType {
    SelfSpoken => "self", Call => "call", Video => "video", Podcast => "podcast",
    Music => "music", Other => "other",
});
mirror!(StatusDoc, Status { Active => "active", Done => "done", Archived => "archived" });
mirror!(EntityTypeDoc, EntityType {
    Person => "person", Org => "org", Place => "place", Product => "product", Topic => "topic",
});
mirror!(RelationDoc, Relation {
    Extends => "extends", Supports => "supports", Contradicts => "contradicts",
    About => "about", Duplicates => "duplicates",
});

/// A named thing in a note.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub(crate) struct EntityDoc {
    /// What it is.
    #[serde(rename = "type")]
    kind: EntityTypeDoc,
    /// Its name, as people say it.
    name: String,
}

/// The app that played the sound.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub(crate) struct AppDoc {
    /// The bundle id, such as `com.google.Chrome`.
    bundle_id: String,
    /// The plain name, such as `Chrome`.
    name: String,
}

/// The first and last turn of the journal that a note comes from.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub(crate) struct TurnsDoc {
    /// The first turn (`seq`).
    from_seq: i64,
    /// The last turn (`seq`).
    to_seq: i64,
}

/// When the material was captured.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub(crate) struct CapturedDoc {
    /// The start of the first turn, in UTC (RFC 3339).
    start: String,
    /// The end of the last turn, in UTC (RFC 3339).
    end: String,
}

/// Where a note comes from.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub(crate) struct SourceDoc {
    /// What the material is.
    #[serde(rename = "type")]
    kind: SourceTypeDoc,
    /// The app, or null for the user's own voice.
    app: Option<AppDoc>,
    /// The channel of the first turn, such as `output:com.google.Chrome`.
    channel: String,
    /// The turns of the journal that the note comes from.
    turns: TurnsDoc,
    /// When the material was captured.
    captured: CapturedDoc,
}

/// A link from a note to another note.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub(crate) struct LinkDoc {
    /// The id of the other note.
    to: String,
    /// What the note is to it.
    relation: RelationDoc,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub(crate) enum UserWord {
    /// The user.
    #[serde(rename = "user")]
    User,
}

/// Who wrote or last changed a note: `"user"` or an agent.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub(crate) enum AuthorDoc {
    /// An agent and its model.
    Agent {
        /// The consumer name of the agent.
        agent: String,
        /// The model, or null if unknown.
        model: Option<String>,
    },
    /// The user.
    User(UserWord),
}

/// A note as the store keeps it and the tools show it.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub(crate) struct NoteDoc {
    /// A ULID: it sorts by creation time.
    id: String,
    /// What the note is.
    kind: KindDoc,
    /// One line, up to 80 characters.
    title: String,
    /// One sentence for the feed, up to 200 characters.
    summary: String,
    /// The note: 1 to 5 sentences, up to 800 characters.
    body: String,
    /// A BCP-47 tag such as `en` or `ru`.
    language: String,
    /// Where it comes from.
    source: SourceDoc,
    /// The named things in the note, up to 10.
    entities: Vec<EntityDoc>,
    /// Up to 5 labels: lowercase words that hyphens join.
    tags: Vec<String>,
    /// A date `YYYY-MM-DD` or a time `YYYY-MM-DDTHH:MM`, for a task or an event.
    when: Option<String>,
    /// The state. Only a task or a question leaves `active`.
    status: StatusDoc,
    /// 1 low, 2 normal, 3 high.
    importance: u8,
    /// How sure the author is, from 0 to 1.
    confidence: f64,
    /// The links from this note.
    links: Vec<LinkDoc>,
    /// The user's flag.
    pinned: bool,
    /// The user edited it, so an agent can change only its links, tags, state and pin.
    locked: bool,
    /// When it was written, in UTC (RFC 3339).
    created_at: String,
    /// When it last changed, in UTC (RFC 3339).
    updated_at: String,
    /// 1 for a new note. Each change adds 1.
    revision: u32,
    /// Who wrote or last changed it.
    author: AuthorDoc,
    /// The integer id from before the ids became ULIDs, for a migrated note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy_id: Option<i64>,
}

/// The JSON Schema of a note, as pretty text.
#[cfg(test)]
pub(crate) fn schema_text() -> String {
    let schema = schemars::schema_for!(NoteDoc);
    let mut text = serde_json::to_string_pretty(&schema).unwrap_or_default();
    text.push('\n');
    text
}

const MS_PER_DAY: i64 = 86_400_000;

/// Days since 1970-01-01 to a civil date.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Milliseconds since the Unix epoch as `2026-12-10T09:30:00.123Z`.
pub(crate) fn iso(ms: i64) -> String {
    let (year, month, day) = civil_from_days(ms.div_euclid(MS_PER_DAY));
    let of_day = ms.rem_euclid(MS_PER_DAY);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3_600_000,
        of_day / 60_000 % 60,
        of_day / 1000 % 60,
        of_day % 1000
    )
}

/// The reverse of [`iso`].
pub(crate) fn parse_iso(text: &str) -> Option<i64> {
    let number = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    if text.len() != 24 || !text.ends_with('Z') {
        return None;
    }
    let days = days_from_civil(number(0, 4)?, number(5, 7)?, number(8, 10)?);
    Some(
        days * MS_PER_DAY
            + number(11, 13)? * 3_600_000
            + number(14, 16)? * 60_000
            + number(17, 19)? * 1000
            + number(20, 23)?,
    )
}

fn entity(e: &c::Entity) -> EntityDoc {
    EntityDoc {
        kind: e.kind.into(),
        name: e.name.clone(),
    }
}

/// The document of a note.
pub(crate) fn to_doc(note: &c::Note) -> NoteDoc {
    let content = &note.content;
    let source = &note.source;
    NoteDoc {
        id: note.id.0.clone(),
        kind: content.kind.into(),
        title: content.title.clone(),
        summary: content.summary.clone(),
        body: content.body.clone(),
        language: content.language.clone(),
        source: SourceDoc {
            kind: source.kind.into(),
            app: source.app.as_ref().map(|a| AppDoc {
                bundle_id: a.bundle_id.clone(),
                name: a.name.clone(),
            }),
            channel: source.channel.clone(),
            turns: TurnsDoc {
                from_seq: source.from_seq,
                to_seq: source.to_seq,
            },
            captured: CapturedDoc {
                start: iso(source.captured_start_ms),
                end: iso(source.captured_end_ms),
            },
        },
        entities: content.entities.iter().map(entity).collect(),
        tags: content.tags.clone(),
        when: content.when.clone(),
        status: note.status.into(),
        importance: content.importance,
        confidence: content.confidence,
        links: note
            .links
            .iter()
            .map(|l| LinkDoc {
                to: l.to.0.clone(),
                relation: l.relation.into(),
            })
            .collect(),
        pinned: note.pinned,
        locked: note.locked,
        created_at: iso(note.created_at_ms),
        updated_at: iso(note.updated_at_ms),
        revision: note.revision,
        author: match &note.author {
            c::Author::User => AuthorDoc::User(UserWord::User),
            c::Author::Agent { agent, model } => AuthorDoc::Agent {
                agent: agent.clone(),
                model: model.clone(),
            },
        },
        legacy_id: note.legacy_id,
    }
}

/// The note of a document. A time that does not parse becomes 0.
pub(crate) fn from_doc(doc: NoteDoc) -> c::Note {
    let ms = |text: &str| parse_iso(text).unwrap_or(0);
    c::Note {
        id: c::NoteId(doc.id),
        content: c::Content {
            kind: doc.kind.into(),
            title: doc.title,
            summary: doc.summary,
            body: doc.body,
            language: doc.language,
            entities: doc
                .entities
                .into_iter()
                .map(|e| c::Entity {
                    kind: e.kind.into(),
                    name: e.name,
                })
                .collect(),
            tags: doc.tags,
            when: doc.when,
            importance: doc.importance,
            confidence: doc.confidence,
        },
        source: c::Source {
            kind: doc.source.kind.into(),
            app: doc.source.app.map(|a| c::App {
                bundle_id: a.bundle_id,
                name: a.name,
            }),
            channel: doc.source.channel,
            from_seq: doc.source.turns.from_seq,
            to_seq: doc.source.turns.to_seq,
            captured_start_ms: ms(&doc.source.captured.start),
            captured_end_ms: ms(&doc.source.captured.end),
        },
        links: doc
            .links
            .into_iter()
            .map(|l| c::Link {
                to: c::NoteId(l.to),
                relation: l.relation.into(),
            })
            .collect(),
        status: doc.status.into(),
        pinned: doc.pinned,
        locked: doc.locked,
        author: match doc.author {
            AuthorDoc::User(_) => c::Author::User,
            AuthorDoc::Agent { agent, model } => c::Author::Agent { agent, model },
        },
        created_at_ms: ms(&doc.created_at),
        updated_at_ms: ms(&doc.updated_at),
        revision: doc.revision,
        legacy_id: doc.legacy_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_round_trip_through_iso() {
        for ms in [0, 1_765_359_000_123, 951_782_400_000, 1_709_209_199_999] {
            assert_eq!(parse_iso(&iso(ms)), Some(ms), "{ms}");
        }
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z", "epoch");
        assert_eq!(iso(1_709_164_800_000), "2024-02-29T00:00:00.000Z", "leap day");
        assert_eq!(parse_iso("nope"), None, "garbage");
    }

    #[test]
    fn the_schema_matches_the_contract_constant() {
        let made: serde_json::Value = serde_json::from_str(&schema_text()).unwrap();
        // Run the tests with UPDATE_NOTE_SCHEMA=1 to rewrite the file after a model change.
        if std::env::var_os("UPDATE_NOTE_SCHEMA").is_some() {
            std::fs::write(
                concat!(env!("CARGO_MANIFEST_DIR"), "/../contract/src/note.schema.json"),
                schema_text(),
            )
            .unwrap();
            return;
        }
        let published: serde_json::Value = serde_json::from_str(c::NOTE_SCHEMA).unwrap();
        assert_eq!(made, published, "run the tests with UPDATE_NOTE_SCHEMA=1");
    }
}
