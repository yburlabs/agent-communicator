//! The I/O of the `agent-gateway` module: an MCP server on stdio.
//!
//! An agent starts `agent-communicator mcp`. The server gives it the
//! transcript journal and the notes as MCP tools. Every tool answers with
//! structured content and publishes its output schema. [`serve_stdio`] runs it.

mod wire;

use std::sync::Arc;
use std::time::Duration;

use agent_gateway::Gateway;
use agent_gateway_contract::{GatewayError, MAX_LIMIT, MAX_WAIT_SECONDS};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{
    Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt, schemars, tool, tool_handler, tool_router,
};
use serde::{Deserialize, Serialize};
use transcript_journal_contract::Utterance;
use voice_notes_contract as c;

use crate::wire::{
    EntityDoc, EntityTypeDoc, KindDoc, LinkDoc, NoteDoc, RelationDoc, SourceTypeDoc, StatusDoc,
    to_wire,
};

/// How often a waiting call looks at the journal again.
const WAIT_STEP: Duration = Duration::from_millis(300);
/// The most source turns that `read_note` returns.
const MAX_SOURCE_TURNS: usize = 50;
/// The importance and the confidence of a note when the agent gives none.
const DEFAULT_IMPORTANCE: u8 = 2;
const DEFAULT_CONFIDENCE: f64 = 0.7;

/// A turn as the agent sees it.
#[derive(Serialize, schemars::JsonSchema)]
struct TurnView {
    /// The number of the turn in the journal.
    seq: i64,
    /// `input:<device>` is the user's microphone. `output:<bundle id>` is the sound of that app.
    channel: String,
    /// How the text was made. `event:music` is not speech: it says that music played in the app of `channel`.
    engine: String,
    /// When the turn started, in milliseconds since the Unix epoch.
    started_at_ms: i64,
    /// When the turn ended, in milliseconds since the Unix epoch.
    ended_at_ms: i64,
    language: Option<String>,
    text: String,
}

impl From<Utterance> for TurnView {
    fn from(u: Utterance) -> Self {
        Self {
            seq: u.seq,
            channel: u.channel,
            engine: u.engine,
            started_at_ms: u.started_at_ms,
            ended_at_ms: u.ended_at_ms,
            language: u.language,
            text: u.text,
        }
    }
}

#[derive(Serialize, schemars::JsonSchema)]
struct TurnsOut {
    turns: Vec<TurnView>,
}

#[derive(Serialize, schemars::JsonSchema)]
struct NotesOut {
    notes: Vec<NoteDoc>,
}

#[derive(Serialize, schemars::JsonSchema)]
struct FeedOut {
    notes: Vec<NoteDoc>,
    /// Pass it as `after` to get the next page. It is null at the end.
    next: Option<String>,
}

#[derive(Serialize, schemars::JsonSchema)]
struct InLink {
    /// The note that links to this one.
    from: String,
    relation: RelationDoc,
}

#[derive(Serialize, schemars::JsonSchema)]
struct ReadOut {
    note: NoteDoc,
    /// The notes that link to this one.
    linked_from: Vec<InLink>,
    /// The turns that the note comes from, oldest first.
    source_turns: Vec<TurnView>,
}

#[derive(Serialize, schemars::JsonSchema)]
struct CountOut {
    name: String,
    /// How many notes have it.
    notes: u64,
}

#[derive(Serialize, schemars::JsonSchema)]
struct EntitiesOut {
    entities: Vec<CountOut>,
}

#[derive(Serialize, schemars::JsonSchema)]
struct TagsOut {
    tags: Vec<CountOut>,
}

#[derive(Serialize, schemars::JsonSchema)]
struct AckOut {
    /// The turn that your cursor stands at now.
    acked: i64,
}

#[derive(Serialize, schemars::JsonSchema)]
struct ReportOut {
    recorded: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct SinceArgs {
    /// Your name, such as `claude-code`. Each name has its own cursor.
    consumer: String,
    /// The most turns to return. Default 50, at most 200.
    limit: Option<usize>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct WaitArgs {
    /// Your name, such as `claude-code`. Each name has its own cursor.
    consumer: String,
    /// How long to wait for a new turn, in seconds. At most 55.
    timeout_seconds: Option<u64>,
    /// The most turns to return. Default 50, at most 200.
    limit: Option<usize>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct TranscriptQuery {
    /// The words to look for.
    query: String,
    /// The most results to return. Default 50, at most 200.
    limit: Option<usize>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AckArgs {
    /// Your name, the same as in `transcripts_since`.
    consumer: String,
    /// The last `seq` that you handled. The next call starts after it.
    upto: i64,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct WriteArgs {
    /// What the note is.
    kind: KindDoc,
    /// One line, up to 80 characters.
    title: String,
    /// One sentence for the feed, up to 200 characters.
    summary: String,
    /// The note: 1 to 5 sentences, up to 800 characters.
    body: String,
    /// The language of the text, a BCP-47 tag such as `en` or `ru`.
    language: String,
    /// The named things in the note, up to 10.
    #[serde(default)]
    entities: Vec<EntityDoc>,
    /// Up to 5 labels: lowercase words that hyphens join.
    #[serde(default)]
    tags: Vec<String>,
    /// A date `YYYY-MM-DD` or a time `YYYY-MM-DDTHH:MM`, for a task or an event.
    when: Option<String>,
    /// 1 low, 2 normal (default), 3 high.
    importance: Option<u8>,
    /// How sure you are, from 0 to 1. Default 0.7.
    confidence: Option<f64>,
    /// The first turn (`seq`) that the note comes from. The server fills the source from it.
    from_seq: i64,
    /// The last turn (`seq`) that the note comes from.
    to_seq: i64,
    /// Links to notes that exist.
    #[serde(default)]
    links: Vec<LinkDoc>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct UpdateArgs {
    /// The id of the note.
    id: String,
    /// The revision that you read. If the note changed since, the call fails and shows the current note.
    expected_revision: Option<u32>,
    /// A new kind.
    kind: Option<KindDoc>,
    /// A new title.
    title: Option<String>,
    /// A new summary.
    summary: Option<String>,
    /// A new body.
    body: Option<String>,
    /// A new language.
    language: Option<String>,
    /// The new entities. They replace the old list.
    entities: Option<Vec<EntityDoc>>,
    /// The new tags. They replace the old list.
    tags: Option<Vec<String>>,
    /// A new time. An empty text clears it.
    when: Option<String>,
    /// A new importance.
    importance: Option<u8>,
    /// A new confidence.
    confidence: Option<f64>,
    /// A new state. Only a task or a question can leave `active`.
    status: Option<StatusDoc>,
    /// Pin or unpin.
    pinned: Option<bool>,
    /// A new first turn. The server fills the source again.
    from_seq: Option<i64>,
    /// A new last turn.
    to_seq: Option<i64>,
    /// The new links. They replace the old list.
    links: Option<Vec<LinkDoc>>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct LinkArgs {
    /// The note that the link starts at.
    from_id: String,
    /// The note that the link points to.
    to_id: String,
    /// What the first note is to the second.
    relation: RelationDoc,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct ReadArgs {
    /// The id of the note.
    id: String,
}

/// What a feed or a search keeps. Notes that you archived stay hidden unless `status` is `archived`.
#[derive(Deserialize, schemars::JsonSchema)]
struct FilterArgs {
    /// Only this kind.
    kind: Option<KindDoc>,
    /// Only this source type.
    source_type: Option<SourceTypeDoc>,
    /// Only notes from this app: the bundle id, such as `us.zoom.xos`.
    app: Option<String>,
    /// Only notes that name this entity.
    entity: Option<String>,
    /// Only notes with this tag.
    tag: Option<String>,
    /// Only notes created at or after this day `YYYY-MM-DD` or time, in UTC.
    since: Option<String>,
    /// Only notes created before this day `YYYY-MM-DD` or time, in UTC.
    until: Option<String>,
    /// Only this state.
    status: Option<StatusDoc>,
    /// Only pinned (`true`) or unpinned (`false`) notes.
    pinned: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct SearchArgs {
    /// The words to look for in title, summary, body, entities and tags. The last word matches by prefix.
    query: String,
    #[serde(flatten)]
    filter: FilterArgs,
    /// The most notes to return. Default 50, at most 200.
    limit: Option<usize>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct FeedArgs {
    #[serde(flatten)]
    filter: FilterArgs,
    /// The `next` of the last page. Leave it out for the first page.
    after: Option<String>,
    /// The most notes to return. Default 50, at most 200.
    limit: Option<usize>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct EntitiesArgs {
    /// Only entities of this type.
    #[serde(rename = "type")]
    kind: Option<EntityTypeDoc>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct StatusArgs {
    /// The id of the note.
    id: String,
    /// The new state. Only a task or a question can leave `active`.
    status: StatusDoc,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct PinArgs {
    /// The id of the note.
    id: String,
    /// `true` to pin, `false` to unpin. Default `true`.
    pinned: Option<bool>,
}

/// How a batch ended.
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
enum BatchStatus {
    /// You handled the turns, and wrote notes if they held something to keep.
    Ok,
    /// The turns held nothing to note.
    Nothing,
    /// You could not do the work.
    Error,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct ReportArgs {
    /// How the batch ended.
    status: BatchStatus,
    /// The first turn (`seq`) that you read in this batch.
    from_seq: i64,
    /// The last turn (`seq`) that you read in this batch.
    to_seq: i64,
    /// The `id` (ULID text) of each note that you wrote or changed in this batch.
    #[serde(default)]
    note_ids: Vec<String>,
    /// A short text for the app log: what you did, or what failed.
    #[serde(default)]
    message: String,
}

/// The longest `message` of a batch report, in characters.
const MAX_REPORT_MESSAGE: usize = 500;

/// Check a batch report. The note taker app reads the call itself from the
/// event stream of the agent, so the tool only enforces the shape.
fn check_report(report: &ReportArgs) -> Result<(), String> {
    if report.from_seq < 1 || report.to_seq < report.from_seq {
        return Err(format!(
            "from_seq {} and to_seq {} must be turns that you read, with from_seq <= to_seq",
            report.from_seq, report.to_seq
        ));
    }
    if matches!(report.status, BatchStatus::Nothing) && !report.note_ids.is_empty() {
        return Err("status nothing cannot list note_ids: use ok".to_owned());
    }
    if report.message.chars().count() > MAX_REPORT_MESSAGE {
        return Err(format!(
            "message is a short text of at most {MAX_REPORT_MESSAGE} characters"
        ));
    }
    Ok(())
}

const fn note_id(text: String) -> c::NoteId {
    c::NoteId(text)
}

fn failed(error: &c::NotesError) -> String {
    match error {
        c::NotesError::Conflict(note) => {
            let current = serde_json::to_string(&to_wire(note)).unwrap_or_default();
            format!("{error}. The current note: {current}")
        }
        c::NotesError::Invalid(_)
        | c::NotesError::Missing(_)
        | c::NotesError::Locked(_)
        | c::NotesError::Store(_) => error.to_string(),
    }
}

fn gateway(error: GatewayError) -> String {
    error.reason
}

fn views(turns: Vec<Utterance>) -> Json<TurnsOut> {
    Json(TurnsOut {
        turns: turns.into_iter().map(TurnView::from).collect(),
    })
}

fn counts(found: Vec<c::Count>) -> Vec<CountOut> {
    found
        .into_iter()
        .map(|c| CountOut {
            name: c.name,
            notes: c.notes,
        })
        .collect()
}

fn cap(limit: Option<usize>) -> usize {
    limit
        .unwrap_or(agent_gateway_contract::DEFAULT_LIMIT)
        .clamp(1, MAX_LIMIT)
}

fn day(what: &str, text: Option<String>) -> Result<Option<i64>, String> {
    text.map(|t| {
        c::parse_when(&t).ok_or_else(|| {
            format!("{what} {t:?} must be a day YYYY-MM-DD or a time like 2026-12-10T09:30:00.000Z")
        })
    })
    .transpose()
}

fn filter_of(args: FilterArgs) -> Result<c::Filter, String> {
    Ok(c::Filter {
        kind: args.kind.map(Into::into),
        source_type: args.source_type.map(Into::into),
        app: args.app,
        entity: args.entity,
        tag: args.tag,
        since_ms: day("since", args.since)?,
        until_ms: day("until", args.until)?,
        status: args.status.map(Into::into),
        pinned: args.pinned,
    })
}

/// Which tools the server offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The tools for any agent: read and acknowledge turns, and keep notes.
    Full,
    /// The tools for the note taker of the app. The app owns the cursor, so
    /// there is no `ack` and no `wait_for_transcripts`. The agent ends a
    /// batch with `report_batch`. The tools that are absent cost no tokens
    /// in the context and cannot be called.
    NoteTaker,
}

/// The tools that only the note taker uses.
const NOTE_TAKER_ONLY: [&str; 1] = ["report_batch"];
/// The tools that the note taker must not have.
const NOT_FOR_NOTE_TAKER: [&str; 6] = [
    "ack",
    "wait_for_transcripts",
    "feed",
    "list_tags",
    "set_status",
    "pin",
];

/// The instructions that the server gives to an agent of any kind.
const INSTRUCTIONS: &str = "Voice transcripts and a knowledge base of notes. Read new turns with \
transcripts_since or wait_for_transcripts, then call ack with the last seq you handled. A turn \
on channel input:* is what the user said. A turn on channel output:<bundle id> is what that app \
played, such as a call or a video. A turn with engine event:music only says that music played. \
Keep what matters with write_note. Search first, change a note with update_note, and join \
related notes with link_notes. Browse with feed and search_notes. Every tool returns structured \
content that follows its output schema.";

/// The MCP server of the app.
#[derive(Clone)]
pub struct Server {
    gateway: Gateway,
    notes: Arc<dyn c::Notes>,
    now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
    mode: Mode,
    tool_router: ToolRouter<Self>,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Server")
    }
}

#[tool_router]
impl Server {
    /// Serve the tools. `now_ms` gives the time for new notes.
    #[must_use]
    pub fn new(
        gateway: Gateway,
        notes: Arc<dyn c::Notes>,
        now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
        mode: Mode,
    ) -> Self {
        Self {
            gateway,
            notes,
            now_ms,
            mode,
            tool_router: Self::router(mode),
        }
    }

    /// The tools of `mode`.
    fn router(mode: Mode) -> ToolRouter<Self> {
        let mut router = Self::tool_router();
        let absent: &[&str] = match mode {
            Mode::Full => &NOTE_TAKER_ONLY,
            Mode::NoteTaker => &NOT_FOR_NOTE_TAKER,
        };
        for name in absent {
            router.remove_route(name);
        }
        router
    }

    /// Who the notes of this server come from.
    fn author(&self) -> c::Author {
        c::Author::Agent {
            agent: match self.mode {
                Mode::Full => "agent".to_owned(),
                Mode::NoteTaker => "note-taker".to_owned(),
            },
            model: None,
        }
    }

    #[tool(
        description = "The new turns of the user's voice and of the apps that played, since your last ack, oldest first. Call ack when you have handled them."
    )]
    fn transcripts_since(
        &self,
        Parameters(args): Parameters<SinceArgs>,
    ) -> Result<Json<TurnsOut>, String> {
        Ok(views(
            self.gateway
                .transcripts_since(&args.consumer, args.limit)
                .map_err(gateway)?,
        ))
    }

    #[tool(
        description = "Like transcripts_since, but waits up to timeout_seconds for a new turn when there is none."
    )]
    async fn wait_for_transcripts(
        &self,
        Parameters(args): Parameters<WaitArgs>,
    ) -> Result<Json<TurnsOut>, String> {
        let wait = Duration::from_secs(
            args.timeout_seconds
                .unwrap_or(MAX_WAIT_SECONDS)
                .min(MAX_WAIT_SECONDS),
        );
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let turns = self
                .gateway
                .transcripts_since(&args.consumer, args.limit)
                .map_err(gateway)?;
            if !turns.is_empty() || tokio::time::Instant::now() >= deadline {
                return Ok(views(turns));
            }
            tokio::time::sleep(WAIT_STEP).await;
        }
    }

    #[tool(
        description = "Search all turns by words, best match first. The last word matches by prefix."
    )]
    fn search_transcripts(
        &self,
        Parameters(args): Parameters<TranscriptQuery>,
    ) -> Result<Json<TurnsOut>, String> {
        Ok(views(
            self.gateway
                .search_transcripts(&args.query, args.limit)
                .map_err(gateway)?,
        ))
    }

    #[tool(
        description = "Say that you handled every turn up to and including seq `upto`. The next transcripts_since starts after it."
    )]
    fn ack(&self, Parameters(args): Parameters<AckArgs>) -> Result<Json<AckOut>, String> {
        self.gateway
            .ack(&args.consumer, args.upto)
            .map_err(gateway)?;
        Ok(Json(AckOut { acked: args.upto }))
    }

    #[tool(
        description = "Write a note to the knowledge base. Pick its kind, give a title, a one-sentence summary and a body of 1 to 5 sentences, and the range of turns it comes from. The server fills the source (type, app, channel, times) from those turns. Search first: if a note on the topic exists, call update_note instead. If a note of the same kind and title was written in the last day, the server updates that note and returns it, with its own id."
    )]
    fn write_note(&self, Parameters(args): Parameters<WriteArgs>) -> Result<Json<NoteDoc>, String> {
        let note = c::NewNote {
            content: c::Content {
                kind: args.kind.into(),
                title: args.title,
                summary: args.summary,
                body: args.body,
                language: args.language,
                entities: args.entities.into_iter().map(Into::into).collect(),
                tags: args.tags,
                when: args.when,
                importance: args.importance.unwrap_or(DEFAULT_IMPORTANCE),
                confidence: args.confidence.unwrap_or(DEFAULT_CONFIDENCE),
            },
            from_seq: args.from_seq,
            to_seq: args.to_seq,
            links: args.links.into_iter().map(Into::into).collect(),
            author: self.author(),
            source: None,
        };
        let stored = self
            .notes
            .write(note, (self.now_ms)())
            .map_err(|e| failed(&e))?;
        Ok(Json(to_wire(&stored)))
    }

    #[tool(
        description = "Change a note by its id. Give only the fields to change. Give expected_revision, the revision that you read, so that a change made meanwhile is not lost. A note that the user edited keeps its words: you can still change its tags, links, state and pin."
    )]
    fn update_note(
        &self,
        Parameters(args): Parameters<UpdateArgs>,
    ) -> Result<Json<NoteDoc>, String> {
        let patch = c::Patch {
            kind: args.kind.map(Into::into),
            title: args.title,
            summary: args.summary,
            body: args.body,
            language: args.language,
            entities: args
                .entities
                .map(|list| list.into_iter().map(Into::into).collect()),
            tags: args.tags,
            when: args.when,
            importance: args.importance,
            confidence: args.confidence,
            status: args.status.map(Into::into),
            pinned: args.pinned,
            from_seq: args.from_seq,
            to_seq: args.to_seq,
            links: args
                .links
                .map(|list| list.into_iter().map(Into::into).collect()),
            source: None,
        };
        let stored = self
            .notes
            .update(
                &note_id(args.id),
                patch,
                args.expected_revision,
                self.author(),
                (self.now_ms)(),
            )
            .map_err(|e| failed(&e))?;
        Ok(Json(to_wire(&stored)))
    }

    #[tool(
        description = "Link note from_id to note to_id with a relation: extends, supports, contradicts, about or duplicates. A repeat call changes the relation. read_note shows the links of a note in both directions."
    )]
    fn link_notes(&self, Parameters(args): Parameters<LinkArgs>) -> Result<Json<NoteDoc>, String> {
        let from = note_id(args.from_id);
        let stored = self
            .notes
            .link(
                &from,
                &note_id(args.to_id),
                args.relation.into(),
                (self.now_ms)(),
            )
            .map_err(|e| failed(&e))?;
        Ok(Json(to_wire(&stored)))
    }

    #[tool(
        description = "One note by its id, with the notes that link to it and the turns that it comes from."
    )]
    fn read_note(&self, Parameters(args): Parameters<ReadArgs>) -> Result<Json<ReadOut>, String> {
        let id = note_id(args.id);
        let view = self
            .notes
            .read(&id)
            .map_err(|e| failed(&e))?
            .ok_or_else(|| failed(&c::NotesError::Missing(id.clone())))?;
        let source = &view.note.source;
        let turns = self
            .gateway
            .turns_between(source.from_seq, source.to_seq, Some(MAX_SOURCE_TURNS))
            .map_err(gateway)?;
        Ok(Json(ReadOut {
            note: to_wire(&view.note),
            linked_from: view
                .linked_from
                .into_iter()
                .map(|(from, relation)| InLink {
                    from: from.0,
                    relation: relation.into(),
                })
                .collect(),
            source_turns: turns.into_iter().map(TurnView::from).collect(),
        }))
    }

    #[tool(
        description = "Search the notes by words in title, summary, body, entities and tags, best match first, with optional filters: kind, source type, app, entity, tag, date range, state, pinned."
    )]
    fn search_notes(
        &self,
        Parameters(args): Parameters<SearchArgs>,
    ) -> Result<Json<NotesOut>, String> {
        let found = self
            .notes
            .search(&args.query, &filter_of(args.filter)?, cap(args.limit))
            .map_err(|e| failed(&e))?;
        Ok(Json(NotesOut {
            notes: found.iter().map(to_wire).collect(),
        }))
    }

    #[tool(
        description = "The feed of notes, newest first, with the same filters as search_notes. Pass `next` of one page as `after` to get the next page."
    )]
    fn feed(&self, Parameters(args): Parameters<FeedArgs>) -> Result<Json<FeedOut>, String> {
        let after = args.after.map(note_id);
        let page = self
            .notes
            .feed(&filter_of(args.filter)?, after.as_ref(), cap(args.limit))
            .map_err(|e| failed(&e))?;
        Ok(Json(FeedOut {
            notes: page.notes.iter().map(to_wire).collect(),
            next: page.next.map(|n| n.0),
        }))
    }

    #[tool(
        description = "The people, organizations, places, products and topics that notes name, most used first, with the number of notes."
    )]
    fn list_entities(
        &self,
        Parameters(args): Parameters<EntitiesArgs>,
    ) -> Result<Json<EntitiesOut>, String> {
        let found = self
            .notes
            .entities(args.kind.map(Into::into))
            .map_err(|e| failed(&e))?;
        Ok(Json(EntitiesOut {
            entities: counts(found),
        }))
    }

    #[tool(description = "Every tag with the number of notes, most used first.")]
    fn list_tags(&self) -> Result<Json<TagsOut>, String> {
        let found = self.notes.tags().map_err(|e| failed(&e))?;
        Ok(Json(TagsOut {
            tags: counts(found),
        }))
    }

    #[tool(
        description = "Mark a task or a question active, done or archived. Archived notes leave the feed and the search."
    )]
    fn set_status(
        &self,
        Parameters(args): Parameters<StatusArgs>,
    ) -> Result<Json<NoteDoc>, String> {
        let patch = c::Patch {
            status: Some(args.status.into()),
            ..c::Patch::default()
        };
        let stored = self
            .notes
            .update(
                &note_id(args.id),
                patch,
                None,
                self.author(),
                (self.now_ms)(),
            )
            .map_err(|e| failed(&e))?;
        Ok(Json(to_wire(&stored)))
    }

    #[tool(description = "Pin a note, or unpin it with pinned false.")]
    fn pin(&self, Parameters(args): Parameters<PinArgs>) -> Result<Json<NoteDoc>, String> {
        let patch = c::Patch {
            pinned: Some(args.pinned.unwrap_or(true)),
            ..c::Patch::default()
        };
        let stored = self
            .notes
            .update(
                &note_id(args.id),
                patch,
                None,
                self.author(),
                (self.now_ms)(),
            )
            .map_err(|e| failed(&e))?;
        Ok(Json(to_wire(&stored)))
    }

    #[tool(
        description = "End every batch with one call to this tool. Give how it ended, the range of turns that you read, and the notes that you wrote or changed. The app moves your cursor from this report."
    )]
    fn report_batch(Parameters(args): Parameters<ReportArgs>) -> Result<Json<ReportOut>, String> {
        check_report(&args).map(|()| Json(ReportOut { recorded: true }))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Server {
    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, ErrorData>> + Send + '_ {
        let listed = ListToolsResult {
            tools: self.tool_router.list_all(),
            ..ListToolsResult::default()
        };
        std::future::ready(Ok(listed))
    }

    fn get_info(&self) -> ServerConfig {
        let info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "agent-communicator",
                env!("CARGO_PKG_VERSION"),
            ));
        match self.mode {
            Mode::Full => info.with_instructions(INSTRUCTIONS),
            // The system prompt of the note taker says it all.
            Mode::NoteTaker => info,
        }
    }
}

/// Run the server on stdin and stdout until the agent closes them.
///
/// # Errors
///
/// Returns a text if the runtime or the protocol fails.
pub fn serve_stdio(server: Server) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let running = server
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|e| e.to_string())?;
        running.waiting().await.map(drop).map_err(|e| e.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(
        status: BatchStatus,
        from_seq: i64,
        to_seq: i64,
        note_ids: Vec<String>,
    ) -> ReportArgs {
        ReportArgs {
            status,
            from_seq,
            to_seq,
            note_ids,
            message: String::new(),
        }
    }

    fn names(mode: Mode) -> Vec<String> {
        let mut names: Vec<String> = Server::router(mode)
            .list_all()
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect();
        names.sort();
        names
    }

    const NOTE_TAKER_TOOLS: [&str; 9] = [
        "link_notes",
        "list_entities",
        "read_note",
        "report_batch",
        "search_notes",
        "search_transcripts",
        "transcripts_since",
        "update_note",
        "write_note",
    ];

    #[test]
    fn the_note_taker_gets_only_the_tools_it_may_call() {
        assert_eq!(names(Mode::NoteTaker), NOTE_TAKER_TOOLS, "the exact list");
    }

    #[test]
    fn other_agents_get_every_tool_but_the_report() {
        let tools = names(Mode::Full);
        assert_eq!(
            tools,
            [
                "ack",
                "feed",
                "link_notes",
                "list_entities",
                "list_tags",
                "pin",
                "read_note",
                "search_notes",
                "search_transcripts",
                "set_status",
                "transcripts_since",
                "update_note",
                "wait_for_transcripts",
                "write_note",
            ],
            "the exact list"
        );
    }

    #[test]
    fn every_tool_publishes_input_and_output_schemas() {
        for mode in [Mode::Full, Mode::NoteTaker] {
            for tool in Server::router(mode).list_all() {
                let output = tool.output_schema.as_ref();
                assert!(output.is_some(), "{} has no outputSchema", tool.name);
                let root = output.map(|s| s.get("type").cloned());
                assert_eq!(
                    root,
                    Some(Some(serde_json::json!("object"))),
                    "{} root is an object",
                    tool.name
                );
            }
        }
    }

    #[test]
    fn the_note_in_a_tool_result_has_the_published_schema() {
        let tools = Server::router(Mode::Full).list_all();
        let feed = tools.iter().find(|t| t.name == "feed").unwrap();
        let schema = serde_json::Value::Object(feed.output_schema.as_deref().cloned().unwrap());
        let published: serde_json::Value = serde_json::from_str(c::NOTE_SCHEMA).unwrap();
        assert_eq!(
            schema["$defs"]["NoteDoc"]["properties"], published["properties"],
            "the fields of a note"
        );
        assert_eq!(
            schema["$defs"]["KindDoc"], published["$defs"]["KindDoc"],
            "the kinds"
        );
    }

    #[test]
    fn a_report_needs_a_real_range() {
        assert!(
            check_report(&report(BatchStatus::Ok, 3, 7, vec!["A".to_owned()])).is_ok(),
            "good"
        );
        assert!(
            check_report(&report(BatchStatus::Nothing, 3, 3, vec![])).is_ok(),
            "one turn"
        );
        assert!(
            check_report(&report(BatchStatus::Error, 1, 1, vec![])).is_ok(),
            "error"
        );
        assert!(
            check_report(&report(BatchStatus::Ok, 0, 3, vec![])).is_err(),
            "from 0"
        );
        assert!(
            check_report(&report(BatchStatus::Ok, 5, 4, vec![])).is_err(),
            "backwards"
        );
        assert!(
            check_report(&report(BatchStatus::Nothing, 1, 2, vec!["A".to_owned()])).is_err(),
            "nothing with notes"
        );
    }

    #[test]
    fn the_status_names_are_lowercase_in_the_json() {
        let parsed: ReportArgs =
            serde_json::from_str(r#"{"status":"nothing","from_seq":1,"to_seq":2}"#).unwrap();
        assert!(matches!(parsed.status, BatchStatus::Nothing), "nothing");
        assert!(
            serde_json::from_str::<ReportArgs>(r#"{"status":"maybe","from_seq":1,"to_seq":2}"#)
                .is_err(),
            "unknown"
        );
    }
}
