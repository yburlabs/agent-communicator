//! The MCP server mode: `agent-communicator mcp`.
//!
//! An agent starts it as a child process. It reads the journal and the notes
//! in the data folder of the app, which the running app fills.

use std::path::Path;
use std::sync::Arc;

use agent_gateway::Gateway;
use agent_gateway_adapters::{Mode, Server};
use transcript_journal_adapters::SqliteJournal;
use transcript_journal_contract::Journal;
use voice_notes::ValidatedNotes;
use voice_notes_adapters::SqliteNotes;
use voice_notes_contract::Notes;

use crate::voice::Locations;

/// The server on the journal file in `data_dir`.
///
/// # Errors
///
/// Returns a text if a file cannot be opened.
pub(crate) fn build(data_dir: &Path, mode: Mode) -> Result<Server, String> {
    std::fs::create_dir_all(data_dir).map_err(|e| format!("{}: {e}", data_dir.display()))?;
    let file = data_dir.join("transcripts.sqlite");
    let journal: Arc<dyn Journal> =
        Arc::new(SqliteJournal::open(&file).map_err(|e| e.to_string())?);
    let store: Arc<dyn Notes> = Arc::new(SqliteNotes::open(&file).map_err(|e| e.to_string())?);
    let notes: Arc<dyn Notes> = Arc::new(ValidatedNotes::new(store, Arc::clone(&journal)));
    let now_ms = Arc::new(|| {
        let elapsed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
    });
    Ok(Server::new(Gateway::new(journal), notes, now_ms, mode))
}

/// Serve the agent on stdin and stdout until it closes them.
///
/// # Errors
///
/// Returns a text if a file cannot be opened or the protocol fails.
pub(crate) fn serve(app_id: &str, mode: Mode) -> Result<(), String> {
    let places = Locations::bundle(app_id)?;
    agent_gateway_adapters::serve_stdio(build(&places.data_dir, mode)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_opens_a_new_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            build(&dir.path().join("fresh"), Mode::Full).is_ok(),
            "folder is made"
        );
        assert!(
            build(&dir.path().join("fresh"), Mode::NoteTaker).is_ok(),
            "second open of the same file"
        );
    }
}
