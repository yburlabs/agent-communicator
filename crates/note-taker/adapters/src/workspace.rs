//! The files that the app owns for the agent: an empty working folder, the
//! MCP config that starts our own binary, and the system prompt.

use std::fs;
use std::path::{Path, PathBuf};

use note_taker_contract::{CONSUMER, NoteTakerError};
use serde_json::json;

/// The name of our MCP server for the agent. Tool names start with `mcp__<name>__`.
pub(crate) const SERVER_NAME: &str = "agent-communicator";

const PROMPT: &str = include_str!("prompt.txt");

/// Where the files are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    /// An empty folder. The agent starts here, so no project file loads.
    pub cwd: PathBuf,
    /// The MCP config file.
    pub mcp_config: PathBuf,
    /// The system prompt file.
    pub prompt: PathBuf,
}

fn io(path: &Path, error: &std::io::Error) -> NoteTakerError {
    NoteTakerError {
        reason: format!("{}: {error}", path.display()),
    }
}

/// Write the files in `folder`. `app` is our own executable, which runs the
/// MCP server when it gets the argument `mcp`.
///
/// # Errors
///
/// Returns an error if a file cannot be written.
pub fn prepare(folder: &Path, app: &Path) -> Result<Workspace, NoteTakerError> {
    let cwd = folder.join("empty");
    fs::create_dir_all(&cwd).map_err(|e| io(&cwd, &e))?;
    let mcp_config = folder.join("mcp.json");
    let config = json!({
        "mcpServers": { SERVER_NAME: { "command": app, "args": ["mcp", "--note-taker"] } }
    });
    fs::write(&mcp_config, config.to_string()).map_err(|e| io(&mcp_config, &e))?;
    let prompt = folder.join("prompt.txt");
    fs::write(&prompt, PROMPT.replace("{consumer}", CONSUMER)).map_err(|e| io(&prompt, &e))?;
    Ok(Workspace {
        cwd,
        mcp_config,
        prompt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_name_our_binary_and_the_consumer() {
        let dir = tempfile::tempdir().unwrap();
        let space = prepare(
            dir.path(),
            Path::new("/Apps/Dev.app/Contents/MacOS/agent-communicator"),
        )
        .unwrap();
        assert!(
            fs::read_dir(&space.cwd).unwrap().next().is_none(),
            "the folder is empty"
        );
        let config: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&space.mcp_config).unwrap()).unwrap();
        assert_eq!(
            config["mcpServers"][SERVER_NAME]["args"][0], "mcp",
            "mcp mode"
        );
        assert_eq!(
            config["mcpServers"][SERVER_NAME]["command"],
            "/Apps/Dev.app/Contents/MacOS/agent-communicator",
            "our binary"
        );
        let prompt = fs::read_to_string(&space.prompt).unwrap();
        assert!(
            prompt.contains(CONSUMER) && !prompt.contains("{consumer}"),
            "consumer filled in"
        );
        assert!(prompt.contains("report_batch"), "the report rule");
        for tool in ["search_notes", "update_note", "link_notes", "event:music"] {
            assert!(prompt.contains(tool), "{tool}");
        }
        assert!(
            prompt.trim_end().ends_with(&format!("`{CONSUMER}`.")),
            "the consumer name stays last, so the cached prefix is stable"
        );
    }
}
