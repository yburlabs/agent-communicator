//! The domain and use cases of the `connector` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `connector-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::sync::Arc;

use connector_contract::{ClaudeCode, Clipboard, ConnectError, DesktopBundles, ServerSpec};

/// The name of the server for the app `app_id`. The dev app has its own name,
/// so the dev app and the release app never replace each other.
#[must_use]
pub fn server_name(app_id: &str) -> &'static str {
    if app_id.rsplit('.').next() == Some("dev") {
        "agent-communicator-dev"
    } else {
        "agent-communicator"
    }
}

/// The arguments of `claude` that add the server to the scope of the user.
#[must_use]
pub fn add_args(spec: &ServerSpec) -> Vec<String> {
    [
        "mcp",
        "add",
        "--scope",
        "user",
        "--transport",
        "stdio",
        &spec.name,
        "--",
        &spec.binary,
        "mcp",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Quote a word for a POSIX shell, only if it needs quotes.
fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':' | '='));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// The `claude mcp add` command as one line, for a person to paste.
#[must_use]
pub fn command_line(spec: &ServerSpec) -> String {
    let words: Vec<String> = add_args(spec).iter().map(|a| shell_word(a)).collect();
    format!("claude {}", words.join(" "))
}

/// A JSON string with its quotes.
fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let code = u32::from(c);
                out.push_str("\\u00");
                out.extend([code >> 4, code & 15].map(|d| char::from_digit(d, 16).unwrap_or('0')));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The JSON block that most agents take as the way to start the server.
#[must_use]
pub fn config_json(spec: &ServerSpec) -> String {
    format!(
        "{{\n  \"command\": {},\n  \"args\": [\"mcp\"]\n}}",
        json_string(&spec.binary)
    )
}

/// What a connection did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    /// Claude Code had no such server, and now has it.
    Added,
    /// Claude Code had a server of that name that started another program, and now starts this app.
    Replaced,
    /// Claude Code already starts this app under that name.
    AlreadyThere,
    /// Claude Desktop shows its install dialog now.
    DesktopDialogOpened,
    /// The instruction is on the clipboard.
    Copied,
}

/// The use cases of the connector: put the app into the agents of the user.
#[derive(Clone)]
pub struct Connector {
    spec: ServerSpec,
    claude: Arc<dyn ClaudeCode>,
    bundles: Arc<dyn DesktopBundles>,
    clipboard: Arc<dyn Clipboard>,
}

impl std::fmt::Debug for Connector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connector")
            .field("spec", &self.spec)
            .finish_non_exhaustive()
    }
}

impl Connector {
    /// Connect the app of `spec` through the given programs.
    #[must_use]
    pub fn new(
        spec: ServerSpec,
        claude: Arc<dyn ClaudeCode>,
        bundles: Arc<dyn DesktopBundles>,
        clipboard: Arc<dyn Clipboard>,
    ) -> Self {
        Self {
            spec,
            claude,
            bundles,
            clipboard,
        }
    }

    /// What the app starts: the server of this connector.
    #[must_use]
    pub const fn spec(&self) -> &ServerSpec {
        &self.spec
    }

    /// Register the app in Claude Code. It asks `claude mcp get` first, so a
    /// second call replaces or keeps the server and never adds a duplicate.
    ///
    /// # Errors
    ///
    /// Returns an error if Claude Code is missing or a call fails.
    pub fn connect_claude_code(&self) -> Result<Done, ConnectError> {
        if !self.claude.installed() {
            return Err(ConnectError::ClaudeCodeMissing);
        }
        match self.claude.registered(&self.spec.name)? {
            None => {
                self.claude.add(&self.spec)?;
                Ok(Done::Added)
            }
            Some(text) if text.contains(&self.spec.binary) => Ok(Done::AlreadyThere),
            Some(_) => {
                self.claude.remove(&self.spec.name)?;
                self.claude.add(&self.spec)?;
                Ok(Done::Replaced)
            }
        }
    }

    /// Open the MCP Bundle in Claude Desktop. The user confirms in the dialog of Claude Desktop.
    ///
    /// # Errors
    ///
    /// Returns an error if the bundle cannot be made or opened.
    pub fn connect_claude_desktop(&self) -> Result<Done, ConnectError> {
        self.bundles.open(&self.spec)?;
        Ok(Done::DesktopDialogOpened)
    }

    /// The instruction for any other agent: `intro`, the JSON block and the Claude Code command.
    #[must_use]
    pub fn instruction(&self, intro: &str) -> String {
        format!(
            "{intro}\n\n{}\n\n{}\n",
            config_json(&self.spec),
            command_line(&self.spec)
        )
    }

    /// Copy the instruction to the clipboard.
    ///
    /// # Errors
    ///
    /// Returns an error if the clipboard cannot be written.
    pub fn copy_instruction(&self, intro: &str) -> Result<Done, ConnectError> {
        self.clipboard.copy(&self.instruction(intro))?;
        Ok(Done::Copied)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, MutexGuard};

    use super::*;

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn spec() -> ServerSpec {
        ServerSpec {
            name: "agent-communicator".to_owned(),
            title: "Agent Communicator".to_owned(),
            binary: "/Applications/Agent Communicator.app/Contents/MacOS/agent-communicator"
                .to_owned(),
            version: "0.1.0".to_owned(),
        }
    }

    #[derive(Default)]
    struct Claude {
        installed: bool,
        known: Option<String>,
        calls: Mutex<Vec<String>>,
    }

    impl ClaudeCode for Claude {
        fn installed(&self) -> bool {
            self.installed
        }

        fn registered(&self, name: &str) -> Result<Option<String>, ConnectError> {
            lock(&self.calls).push(format!("get {name}"));
            Ok(self.known.clone())
        }

        fn remove(&self, name: &str) -> Result<(), ConnectError> {
            lock(&self.calls).push(format!("remove {name}"));
            Ok(())
        }

        fn add(&self, spec: &ServerSpec) -> Result<(), ConnectError> {
            lock(&self.calls).push(format!("add {}", spec.name));
            Ok(())
        }
    }

    struct Bundles;

    impl DesktopBundles for Bundles {
        fn open(&self, _spec: &ServerSpec) -> Result<String, ConnectError> {
            Ok("/tmp/x.mcpb".to_owned())
        }
    }

    #[derive(Default)]
    struct Board(Mutex<String>);

    impl Clipboard for Board {
        fn copy(&self, text: &str) -> Result<(), ConnectError> {
            *lock(&self.0) = text.to_owned();
            Ok(())
        }
    }

    fn connector(claude: Claude, board: &Arc<Board>) -> (Connector, Arc<Claude>) {
        let claude = Arc::new(claude);
        let shared: Arc<Board> = Arc::clone(board);
        let connector = Connector::new(
            spec(),
            Arc::<Claude>::clone(&claude),
            Arc::new(Bundles),
            shared,
        );
        (connector, claude)
    }

    fn calls(claude: &Claude) -> Vec<String> {
        lock(&claude.calls).clone()
    }

    #[test]
    fn the_dev_app_has_its_own_server_name() {
        assert_eq!(
            server_name("com.yburlabs.agent-communicator"),
            "agent-communicator",
            "release"
        );
        assert_eq!(
            server_name("com.yburlabs.agent-communicator.dev"),
            "agent-communicator-dev",
            "dev"
        );
    }

    #[test]
    fn claude_code_gets_the_server_once() {
        let board = Arc::new(Board::default());
        let (connector, claude) = connector(
            Claude {
                installed: true,
                ..Claude::default()
            },
            &board,
        );
        assert_eq!(connector.connect_claude_code(), Ok(Done::Added), "new");
        assert_eq!(
            calls(&claude),
            ["get agent-communicator", "add agent-communicator"],
            "get first"
        );
    }

    #[test]
    fn a_server_that_starts_this_app_is_kept() {
        let known = format!("Command: {}", spec().binary);
        let board = Arc::new(Board::default());
        let (connector, claude) = connector(
            Claude {
                installed: true,
                known: Some(known),
                ..Claude::default()
            },
            &board,
        );
        assert_eq!(
            connector.connect_claude_code(),
            Ok(Done::AlreadyThere),
            "same app"
        );
        assert_eq!(calls(&claude).len(), 1, "only the get");
    }

    #[test]
    fn a_server_that_starts_another_program_is_replaced_not_duplicated() {
        let known = "Command: /old/path/agent-communicator".to_owned();
        let board = Arc::new(Board::default());
        let (connector, claude) = connector(
            Claude {
                installed: true,
                known: Some(known),
                ..Claude::default()
            },
            &board,
        );
        assert_eq!(
            connector.connect_claude_code(),
            Ok(Done::Replaced),
            "other path"
        );
        assert_eq!(
            calls(&claude),
            [
                "get agent-communicator",
                "remove agent-communicator",
                "add agent-communicator"
            ],
            "remove then add"
        );
    }

    #[test]
    fn without_claude_code_there_is_a_clear_error() {
        let board = Arc::new(Board::default());
        let (connector, claude) = connector(Claude::default(), &board);
        assert_eq!(
            connector.connect_claude_code(),
            Err(ConnectError::ClaudeCodeMissing),
            "missing"
        );
        assert!(calls(&claude).is_empty(), "nothing was called");
    }

    #[test]
    fn the_instruction_has_the_json_block_and_the_command() {
        let board = Arc::new(Board::default());
        let (connector, _) = connector(Claude::default(), &board);
        assert_eq!(
            connector.copy_instruction("Intro."),
            Ok(Done::Copied),
            "copied"
        );
        let text = lock(&board.0).clone();
        assert!(text.starts_with("Intro.\n\n{"), "intro first: {text}");
        assert!(text.contains(r#""command": "/Applications/Agent Communicator.app/Contents/MacOS/agent-communicator""#), "json");
        assert!(text.contains(r#""args": ["mcp"]"#), "args");
        assert!(
            text.contains("claude mcp add --scope user --transport stdio agent-communicator -- '/Applications/Agent Communicator.app/Contents/MacOS/agent-communicator' mcp"),
            "the command quotes the path: {text}"
        );
        assert_eq!(
            connector.connect_claude_desktop(),
            Ok(Done::DesktopDialogOpened),
            "desktop"
        );
    }

    #[test]
    fn quotes_and_escapes_are_safe() {
        let mut odd = spec();
        odd.binary = "/a b/it's \"x\"".to_owned();
        assert_eq!(shell_word(&odd.binary), "'/a b/it'\\''s \"x\"'", "shell");
        assert!(config_json(&odd).contains(r#""/a b/it's \"x\"""#), "json");
    }
}
