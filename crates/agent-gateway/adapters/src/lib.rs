//! The I/O of the `agent-gateway` module: an MCP server on stdio.
//!
//! An agent starts `agent-communicator mcp`. The server gives it the
//! transcript journal and the notes as MCP tools. [`serve_stdio`] runs it.

use std::sync::Arc;
use std::time::Duration;

use agent_gateway::Gateway;
use agent_gateway_contract::{GatewayError, MAX_LIMIT, MAX_WAIT_SECONDS};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt, schemars, tool, tool_handler, tool_router,
};
use serde::{Deserialize, Serialize};
use transcript_journal_contract::Utterance;
use voice_notes_contract::{Link, NewLink, NewNote, Note, Notes};

/// How often a waiting call looks at the journal again.
const WAIT_STEP: Duration = Duration::from_millis(300);

/// A turn as the agent sees it.
#[derive(Serialize)]
struct TurnView {
    seq: i64,
    channel: String,
    started_at_ms: i64,
    ended_at_ms: i64,
    language: Option<String>,
    text: String,
}

impl From<Utterance> for TurnView {
    fn from(u: Utterance) -> Self {
        Self {
            seq: u.seq,
            channel: u.channel,
            started_at_ms: u.started_at_ms,
            ended_at_ms: u.ended_at_ms,
            language: u.language,
            text: u.text,
        }
    }
}

/// A note as the agent sees it.
#[derive(Serialize)]
struct NoteView {
    id: i64,
    created_at_ms: i64,
    category: String,
    tags: Vec<String>,
    title: String,
    body: String,
    from_seq: i64,
    to_seq: i64,
}

impl From<Note> for NoteView {
    fn from(n: Note) -> Self {
        Self {
            id: n.id,
            created_at_ms: n.created_at_ms,
            category: n.content.category,
            tags: n.content.tags,
            title: n.content.title,
            body: n.content.body,
            from_seq: n.content.from_seq,
            to_seq: n.content.to_seq,
        }
    }
}

/// A link of a note as the agent sees it, from the side of that note.
#[derive(Serialize)]
struct LinkView {
    /// `out` if the note links to the other note, `in` if the other note links to it.
    direction: &'static str,
    /// The other note.
    note_id: i64,
    relation: Option<String>,
}

fn link_view(of: i64, link: Link) -> LinkView {
    let (direction, note_id) = if link.content.from_id == of {
        ("out", link.content.to_id)
    } else {
        ("in", link.content.from_id)
    };
    LinkView {
        direction,
        note_id,
        relation: link.content.relation,
    }
}

/// A note with its links, as `read_note` shows it.
#[derive(Serialize)]
struct NoteWithLinks {
    #[serde(flatten)]
    note: NoteView,
    links: Vec<LinkView>,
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
struct QueryArgs {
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
    /// The catalog of the note: lowercase words with hyphens, such as `shopping`.
    category: String,
    /// Up to 5 labels in the same form as the category.
    tags: Vec<String>,
    /// One line, up to 80 characters.
    title: String,
    /// The note: 1 to 5 sentences.
    body: String,
    /// The first turn (`seq`) that the note comes from.
    from_seq: i64,
    /// The last turn (`seq`) that the note comes from.
    to_seq: i64,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct UpdateArgs {
    /// The number of the note to replace.
    id: i64,
    /// The new content. It replaces every field of the note.
    #[serde(flatten)]
    note: WriteArgs,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct LinkArgs {
    /// The note that the link starts at.
    from_id: i64,
    /// The note that the link points to.
    to_id: i64,
    /// What the first note is to the second, one short line such as `from`. Optional.
    relation: Option<String>,
}

impl From<WriteArgs> for NewNote {
    fn from(args: WriteArgs) -> Self {
        Self {
            category: args.category,
            tags: args.tags,
            title: args.title,
            body: args.body,
            from_seq: args.from_seq,
            to_seq: args.to_seq,
        }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
struct ListArgs {
    /// Only notes of this category.
    category: Option<String>,
    /// The most notes to return. Default 50, at most 200.
    limit: Option<usize>,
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
    /// The `id` of each note that you wrote in this batch.
    #[serde(default)]
    note_ids: Vec<i64>,
    /// A short text for the app log: what you did, or what failed.
    #[serde(default)]
    message: String,
}

/// The longest `message` of a batch report, in characters.
const MAX_REPORT_MESSAGE: usize = 500;

/// Check a batch report. The note taker app reads the call itself from the
/// event stream of the agent, so the tool only enforces the shape.
fn check_report(report: &ReportArgs) -> Result<String, String> {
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
    Ok("recorded".to_owned())
}

#[derive(Deserialize, schemars::JsonSchema)]
struct ReadArgs {
    /// The number of the note.
    id: i64,
}

fn json<T: Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

fn gateway(error: GatewayError) -> String {
    error.reason
}

fn views(turns: Vec<Utterance>) -> Result<String, String> {
    json(&turns.into_iter().map(TurnView::from).collect::<Vec<_>>())
}

fn note_views(found: Vec<Note>) -> Result<String, String> {
    json(&found.into_iter().map(NoteView::from).collect::<Vec<_>>())
}

fn cap(limit: Option<usize>) -> usize {
    limit
        .unwrap_or(agent_gateway_contract::DEFAULT_LIMIT)
        .clamp(1, MAX_LIMIT)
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
const NOT_FOR_NOTE_TAKER: [&str; 2] = ["ack", "wait_for_transcripts"];

/// The instructions that the server gives to an agent of any kind.
const INSTRUCTIONS: &str = "Voice transcripts and notes of the user. Read new turns with \
transcripts_since or wait_for_transcripts, then call ack with the last seq you handled. \
Turns with channel input:* are what the user said. Turns with channel output:* are what the Mac \
played, such as the other side of a call. Keep what matters with write_note. Search the notes \
first, change a note with update_note, and join related notes with link_notes.";

/// The MCP server of the app.
#[derive(Clone)]
pub struct Server {
    gateway: Gateway,
    notes: Arc<dyn Notes>,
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
        notes: Arc<dyn Notes>,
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

    #[tool(
        description = "The new turns of the user's voice since your last ack, oldest first. Call ack when you have handled them."
    )]
    fn transcripts_since(&self, Parameters(args): Parameters<SinceArgs>) -> Result<String, String> {
        views(
            self.gateway
                .transcripts_since(&args.consumer, args.limit)
                .map_err(gateway)?,
        )
    }

    #[tool(
        description = "Like transcripts_since, but waits up to timeout_seconds for a new turn when there is none."
    )]
    async fn wait_for_transcripts(
        &self,
        Parameters(args): Parameters<WaitArgs>,
    ) -> Result<String, String> {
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
                return views(turns);
            }
            tokio::time::sleep(WAIT_STEP).await;
        }
    }

    #[tool(
        description = "Search all turns by words, best match first. The last word matches by prefix."
    )]
    fn search_transcripts(
        &self,
        Parameters(args): Parameters<QueryArgs>,
    ) -> Result<String, String> {
        views(
            self.gateway
                .search_transcripts(&args.query, args.limit)
                .map_err(gateway)?,
        )
    }

    #[tool(
        description = "Say that you handled every turn up to and including seq `upto`. The next transcripts_since starts after it."
    )]
    fn ack(&self, Parameters(args): Parameters<AckArgs>) -> Result<String, String> {
        self.gateway
            .ack(&args.consumer, args.upto)
            .map_err(gateway)?;
        Ok("ok".to_owned())
    }

    #[tool(
        description = "Write a note to the user's catalog. It must follow the template: category and tags in lowercase words with hyphens (at most 5 tags), a one-line title up to 80 characters, a body of 1 to 5 sentences, and the range of turns it comes from."
    )]
    fn write_note(&self, Parameters(args): Parameters<WriteArgs>) -> Result<String, String> {
        let stored = self
            .notes
            .write(args.into(), (self.now_ms)())
            .map_err(|e| e.to_string())?;
        json(&NoteView::from(stored))
    }

    #[tool(
        description = "Replace the content of an existing note by its id. Give every field again, under the same template as write_note. Use it to add to a note instead of writing a duplicate."
    )]
    fn update_note(&self, Parameters(args): Parameters<UpdateArgs>) -> Result<String, String> {
        let stored = self
            .notes
            .update(args.id, args.note.into())
            .map_err(|e| e.to_string())?;
        json(&NoteView::from(stored))
    }

    #[tool(
        description = "Link note from_id to note to_id, with an optional short relation such as `from` or `contradicts`. A repeat call changes the relation. read_note shows the links of a note in both directions."
    )]
    fn link_notes(&self, Parameters(args): Parameters<LinkArgs>) -> Result<String, String> {
        let made = self
            .notes
            .link(
                NewLink {
                    from_id: args.from_id,
                    to_id: args.to_id,
                    relation: args.relation,
                },
                (self.now_ms)(),
            )
            .map_err(|e| e.to_string())?;
        json(&link_view(args.from_id, made))
    }

    #[tool(description = "The newest notes, optionally of one category.")]
    fn list_notes(&self, Parameters(args): Parameters<ListArgs>) -> Result<String, String> {
        note_views(
            self.notes
                .list(args.category.as_deref(), cap(args.limit))
                .map_err(|e| e.to_string())?,
        )
    }

    #[tool(
        description = "One note by its number, with its links to other notes in both directions."
    )]
    fn read_note(&self, Parameters(args): Parameters<ReadArgs>) -> Result<String, String> {
        let found = self.notes.read(args.id).map_err(|e| e.to_string())?;
        let Some(note) = found else {
            return Err(format!("there is no note {}", args.id));
        };
        let links = self.notes.links_of(args.id).map_err(|e| e.to_string())?;
        json(&NoteWithLinks {
            note: NoteView::from(note),
            links: links.into_iter().map(|l| link_view(args.id, l)).collect(),
        })
    }

    #[tool(
        description = "Search the notes by words, best match first. The last word matches by prefix."
    )]
    fn search_notes(&self, Parameters(args): Parameters<QueryArgs>) -> Result<String, String> {
        note_views(
            self.notes
                .search(&args.query, cap(args.limit))
                .map_err(|e| e.to_string())?,
        )
    }

    #[tool(
        description = "End every batch with one call to this tool. Give how it ended, the range of turns that you read, and the notes that you wrote. The app moves your cursor from this report."
    )]
    fn report_batch(Parameters(args): Parameters<ReportArgs>) -> Result<String, String> {
        check_report(&args)
    }

    #[tool(description = "Every category of notes with the number of notes in it.")]
    fn list_categories(&self) -> Result<String, String> {
        let categories = self.notes.categories().map_err(|e| e.to_string())?;
        json(
            &categories
                .into_iter()
                .map(|c| serde_json::json!({"category": c.name, "notes": c.notes}))
                .collect::<Vec<_>>(),
        )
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

    fn report(status: BatchStatus, from_seq: i64, to_seq: i64, note_ids: Vec<i64>) -> ReportArgs {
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

    #[test]
    fn the_note_taker_gets_only_the_tools_it_may_call() {
        let tools = names(Mode::NoteTaker);
        assert!(tools.contains(&"report_batch".to_owned()), "it reports");
        assert!(tools.contains(&"transcripts_since".to_owned()), "it reads");
        assert!(tools.contains(&"write_note".to_owned()), "it writes");
        assert!(
            !tools.contains(&"ack".to_owned()),
            "the app owns the cursor"
        );
        assert!(
            !tools.contains(&"wait_for_transcripts".to_owned()),
            "no idle polling"
        );
        for tool in ["update_note", "link_notes", "search_notes", "read_note"] {
            assert!(tools.contains(&tool.to_owned()), "{tool}");
        }
        assert_eq!(tools.len(), 10, "{tools:?}");
    }

    #[test]
    fn other_agents_get_every_tool_but_the_report() {
        let tools = names(Mode::Full);
        assert!(tools.contains(&"ack".to_owned()), "ack");
        assert!(tools.contains(&"wait_for_transcripts".to_owned()), "wait");
        assert!(!tools.contains(&"report_batch".to_owned()), "no report");
        for tool in ["update_note", "link_notes"] {
            assert!(tools.contains(&tool.to_owned()), "{tool}");
        }
        assert_eq!(tools.len(), 11, "{tools:?}");
    }

    #[test]
    fn a_report_needs_a_real_range() {
        assert!(
            check_report(&report(BatchStatus::Ok, 3, 7, vec![1])).is_ok(),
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
            check_report(&report(BatchStatus::Nothing, 1, 2, vec![9])).is_err(),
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

    #[test]
    fn a_link_shows_from_the_side_of_the_note_that_is_read() {
        let link = || Link {
            content: NewLink {
                from_id: 1,
                to_id: 2,
                relation: Some("from".to_owned()),
            },
            created_at_ms: 0,
        };
        let out = link_view(1, link());
        assert_eq!((out.direction, out.note_id), ("out", 2), "starts here");
        let incoming = link_view(2, link());
        assert_eq!(
            (incoming.direction, incoming.note_id),
            ("in", 1),
            "ends here"
        );
        assert_eq!(incoming.relation.as_deref(), Some("from"), "relation");
    }

    #[test]
    fn an_update_takes_the_id_and_the_fields_of_a_note() {
        let args: UpdateArgs = serde_json::from_str(
            r#"{"id":4,"category":"fact","tags":[],"title":"t","body":"b.","from_seq":1,"to_seq":2}"#,
        )
        .unwrap();
        assert_eq!((args.id, args.note.to_seq), (4, 2), "flat fields");
    }
}
