//! The public contract of the `connector` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::fmt;

/// How an agent starts the app as an MCP server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerSpec {
    /// The name that agents show and that the user sees in their list of servers,
    /// such as `agent-communicator`. The dev app uses its own name.
    pub name: String,
    /// The name for people, such as `Agent Communicator`.
    pub title: String,
    /// The absolute path of the app executable. The agent runs it with the argument `mcp`.
    pub binary: String,
    /// The version of the app.
    pub version: String,
}

/// Why a connection failed. The text tells the user what to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectError {
    /// Claude Code (the `claude` program) is not installed.
    ClaudeCodeMissing,
    /// A program or a file call failed.
    Failed(String),
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ClaudeCodeMissing => f.write_str("Claude Code is not installed"),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for ConnectError {}

/// The Claude Code program, `claude`.
pub trait ClaudeCode: Send + Sync {
    /// Whether the program exists.
    fn installed(&self) -> bool;

    /// What `claude mcp get <name>` says, or `None` if no server has that name.
    ///
    /// # Errors
    ///
    /// Returns an error if the program cannot run.
    fn registered(&self, name: &str) -> Result<Option<String>, ConnectError>;

    /// Remove the server `name` from the user's scope.
    ///
    /// # Errors
    ///
    /// Returns an error if the program fails.
    fn remove(&self, name: &str) -> Result<(), ConnectError>;

    /// Add the server of `spec` to the user's scope.
    ///
    /// # Errors
    ///
    /// Returns an error if the program fails.
    fn add(&self, spec: &ServerSpec) -> Result<(), ConnectError>;
}

/// Claude Desktop, which installs an MCP Bundle (`.mcpb`) after the user agrees in its own dialog.
pub trait DesktopBundles: Send + Sync {
    /// Make the bundle of `spec` and open it, so that Claude Desktop shows its install dialog.
    /// Gives the path of the bundle.
    ///
    /// # Errors
    ///
    /// Returns an error if the bundle cannot be made or opened.
    fn open(&self, spec: &ServerSpec) -> Result<String, ConnectError>;
}

/// The clipboard.
pub trait Clipboard: Send + Sync {
    /// Put `text` on the clipboard.
    ///
    /// # Errors
    ///
    /// Returns an error if the clipboard cannot be written.
    fn copy(&self, text: &str) -> Result<(), ConnectError>;
}
