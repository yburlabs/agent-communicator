//! The I/O of the `agent-gateway` module: an MCP server on stdio.
//!
//! An agent starts `agent-communicator mcp`. The server gives it the
//! transcript journal and the notes as MCP tools. [`serve_stdio`] runs it.

use std::sync::Arc;
use std::time::Duration;

use agent_gateway::Gateway;
use agent_gateway_contract::{GatewayError, MAX_LIMIT, MAX_WAIT_SECONDS};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{ListToolsResult, PaginatedRequestParams};
use rmcp::service::RequestContext;
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt, schemars, tool, tool_handler, tool_router,
};
use serde::{Deserialize, Serialize};
use transcript_journal_contract::Utterance;
use voice_notes_contract::{NewNote, Note, Notes};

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

/// The MCP server of the app.
#[derive(Clone)]
pub struct Server {
    gateway: Gateway,
    notes: Arc<dyn Notes>,
    now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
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
    ) -> Self {
        Self {
            gateway,
            notes,
            now_ms,
        }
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
        let note = NewNote {
            category: args.category,
            tags: args.tags,
            title: args.title,
            body: args.body,
            from_seq: args.from_seq,
            to_seq: args.to_seq,
        };
        let stored = self
            .notes
            .write(note, (self.now_ms)())
            .map_err(|e| e.to_string())?;
        json(&NoteView::from(stored))
    }

    #[tool(description = "The newest notes, optionally of one category.")]
    fn list_notes(&self, Parameters(args): Parameters<ListArgs>) -> Result<String, String> {
        note_views(
            self.notes
                .list(args.category.as_deref(), cap(args.limit))
                .map_err(|e| e.to_string())?,
        )
    }

    #[tool(description = "One note by its number.")]
    fn read_note(&self, Parameters(args): Parameters<ReadArgs>) -> Result<String, String> {
        let found = self.notes.read(args.id).map_err(|e| e.to_string())?;
        found.map_or_else(
            || Err(format!("there is no note {}", args.id)),
            |note| json(&NoteView::from(note)),
        )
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

#[tool_handler(
    name = "agent-communicator",
    instructions = "Voice transcripts and notes of the user. Read new turns with \
transcripts_since or wait_for_transcripts, then call ack with the last seq you handled. \
Turns with channel input:* are what the user said. Turns with output:system are what the Mac \
played, such as the other side of a call. Keep what matters with write_note."
)]
impl ServerHandler for Server {
    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, ErrorData>> + Send + '_ {
        let listed = ListToolsResult {
            tools: Self::tool_router().list_all(),
            ..ListToolsResult::default()
        };
        std::future::ready(Ok(listed))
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
}
