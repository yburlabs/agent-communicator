//! Starts `claude` and talks to it.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use note_taker_contract::{
    Availability, NoteTaker, NoteTakerError, NoteTakerSession, SessionEvent,
};
use serde::Deserialize;
use serde_json::json;

use crate::stream::{Parser, REPORT_TOOL};
use crate::workspace::{SERVER_NAME, Workspace};

/// The tools that the agent may call: read turns, write notes, report. It
/// may not call `ack` or `wait_for_transcripts`: the app owns the cursor.
const TOOLS: [&str; 8] = [
    "transcripts_since",
    "search_transcripts",
    "write_note",
    "update_note",
    "link_notes",
    "read_note",
    "search_notes",
    "list_entities",
];

/// How long `claude auth status` may run.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// The places to look for `claude` after `PATH`, relative to the home folder.
const HOME_PLACES: [&str; 3] = [".local/bin", ".claude/local", ".npm-global/bin"];
const SYSTEM_PLACES: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

/// What the runner needs to start the agent.
#[derive(Clone, Debug)]
pub struct RunnerConfig {
    /// The `claude` program. `None` means that the runner looks for it.
    pub program: Option<PathBuf>,
    /// The home folder of the user.
    pub home: PathBuf,
    /// The folders of `PATH`.
    pub path: Vec<PathBuf>,
    /// The files that the app owns for the agent.
    pub workspace: Workspace,
    /// The model name.
    pub model: String,
    /// A file that gets every output line of the agent, for a dev build. It
    /// keeps the last 256 KiB or so, in 2 files. `None` writes no log.
    pub log: Option<PathBuf>,
}

/// The agent program, Claude Code.
#[derive(Clone, Debug)]
pub struct ClaudeCode {
    config: RunnerConfig,
}

impl ClaudeCode {
    /// A runner with `config`.
    #[must_use]
    pub const fn new(config: RunnerConfig) -> Self {
        Self { config }
    }

    fn program(&self) -> Option<PathBuf> {
        self.config
            .program
            .clone()
            .or_else(|| locate(&self.config.path, &self.config.home))
    }
}

fn is_file(path: &Path) -> bool {
    path.is_file()
}

/// Find `claude` in `PATH`, then in the usual install places.
fn locate(path: &[PathBuf], home: &Path) -> Option<PathBuf> {
    let from_home = HOME_PLACES.iter().map(|place| home.join(place));
    let system = SYSTEM_PLACES.iter().map(PathBuf::from);
    path.iter()
        .cloned()
        .chain(from_home)
        .chain(system)
        .map(|folder| folder.join("claude"))
        .find(|candidate| is_file(candidate))
}

/// The arguments of the long run.
fn arguments(config: &RunnerConfig) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    let mut flag = |name: &str, value: Option<OsString>| {
        args.push(name.into());
        args.extend(value);
    };
    flag("-p", None);
    flag("--input-format", Some("stream-json".into()));
    flag("--output-format", Some("stream-json".into()));
    flag("--verbose", None);
    flag("--model", Some((&config.model).into()));
    flag(
        "--mcp-config",
        Some(config.workspace.mcp_config.clone().into_os_string()),
    );
    flag("--strict-mcp-config", None);
    // No built-in tool: the agent only calls our tools.
    flag("--tools", Some("".into()));
    flag("--permission-mode", Some("dontAsk".into()));
    flag("--no-session-persistence", None);
    flag(
        "--append-system-prompt-file",
        Some(config.workspace.prompt.clone().into_os_string()),
    );
    // Project and local settings only: the user's own hooks and plugins stay
    // out. The login is not a setting, so it stays.
    flag("--setting-sources", Some("project,local".into()));
    flag("--allowedTools", None);
    for tool in TOOLS.iter().copied().chain([REPORT_TOOL]) {
        args.push(format!("mcp__{SERVER_NAME}__{tool}").into());
    }
    args
}

#[derive(Deserialize)]
struct AuthStatus {
    #[serde(rename = "loggedIn")]
    logged_in: bool,
}

fn run_with_timeout(mut command: Command, limit: Duration) -> Option<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let text: String = BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .collect::<Vec<_>>()
            .join("\n");
        drop(sender.send(text));
    });
    let answer = receiver.recv_timeout(limit).ok();
    drop(child.kill());
    drop(child.wait());
    answer
}

impl NoteTaker for ClaudeCode {
    fn probe(&self) -> Availability {
        let Some(program) = self.program() else {
            return Availability::NotInstalled;
        };
        let mut command = Command::new(program);
        command
            .args(["auth", "status"])
            .current_dir(&self.config.workspace.cwd);
        let status = run_with_timeout(command, PROBE_TIMEOUT)
            .and_then(|text| serde_json::from_str::<AuthStatus>(&text).ok());
        match status {
            Some(AuthStatus { logged_in: true }) => Availability::Ready,
            _ => Availability::NotLoggedIn,
        }
    }

    fn start(&self) -> Result<Box<dyn NoteTakerSession>, NoteTakerError> {
        let program = self.program().ok_or_else(|| NoteTakerError {
            reason: "claude is not installed".to_owned(),
        })?;
        let mut child = Command::new(&program)
            .args(arguments(&self.config))
            .current_dir(&self.config.workspace.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| NoteTakerError {
                reason: format!("{}: {e}", program.display()),
            })?;
        let stdout = child.stdout.take().ok_or_else(|| NoteTakerError {
            reason: "no stdout".to_owned(),
        })?;
        let stdin = child.stdin.take().ok_or_else(|| NoteTakerError {
            reason: "no stdin".to_owned(),
        })?;
        let (sender, events) = mpsc::channel();
        let log = self.config.log.clone();
        thread::spawn(move || pump(stdout, &sender, log.as_deref()));
        Ok(Box::new(Session {
            child,
            stdin: Some(stdin),
            events,
        }))
    }
}

/// The size at which the log moves to `<name>.1` and starts again.
const LOG_LIMIT: u64 = 128 * 1024;

/// Open the log for appending. An old log moves aside when it is large.
fn open_log(path: &Path) -> Option<File> {
    if fs::metadata(path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        let mut old = path.as_os_str().to_owned();
        old.push(".1");
        // A failed move only lets the log grow.
        let _moved = fs::rename(path, old);
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// Turn the output lines into events until the output ends or nobody listens.
fn pump(stdout: ChildStdout, sender: &Sender<SessionEvent>, log: Option<&Path>) {
    let mut log = log.and_then(open_log);
    let mut parser = Parser::default();
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if let Some(file) = log.as_mut() {
            // A full disk must not stop the agent.
            let _written = writeln!(file, "{line}");
        }
        for event in parser.line(&line) {
            if sender.send(event).is_err() {
                return;
            }
        }
    }
    drop(sender.send(SessionEvent::Exited {
        reason: "the output ended".to_owned(),
    }));
}

struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    events: Receiver<SessionEvent>,
}

impl NoteTakerSession for Session {
    fn submit(&mut self, text: &str) -> Result<(), NoteTakerError> {
        let stdin = self.stdin.as_mut().ok_or_else(|| NoteTakerError {
            reason: "the run ended".to_owned(),
        })?;
        let message = json!({
            "type": "user",
            "message": { "role": "user", "content": [{ "type": "text", "text": text }] }
        });
        writeln!(stdin, "{message}")
            .and_then(|()| stdin.flush())
            .map_err(|e| NoteTakerError {
                reason: e.to_string(),
            })
    }

    fn wait(&mut self, timeout: Duration) -> SessionEvent {
        let deadline = Instant::now() + timeout;
        match self
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => SessionEvent::Quiet,
            Err(RecvTimeoutError::Disconnected) => SessionEvent::Exited {
                reason: "the reader ended".to_owned(),
            },
        }
    }

    fn stop(&mut self) {
        self.stdin = None;
        drop(self.child.kill());
        drop(self.child.wait());
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use note_taker_contract::{BatchReport, ReportStatus};

    use super::*;

    fn config(dir: &Path, program: Option<PathBuf>) -> RunnerConfig {
        RunnerConfig {
            program,
            home: dir.join("home"),
            path: vec![dir.join("bin")],
            workspace: Workspace {
                cwd: dir.to_path_buf(),
                mcp_config: dir.join("mcp.json"),
                prompt: dir.join("prompt.md"),
            },
            model: "haiku".to_owned(),
            log: None,
        }
    }

    fn script(path: &Path, body: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The program gets exactly these arguments. A start that drops one, such
    /// as the empty value of `--tools`, would let the agent use built-in tools.
    #[test]
    fn the_program_gets_the_lockdown_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("claude");
        script(&program, "printf '%s\\n' \"$@\" > \"$0.args\"");
        let mut session = ClaudeCode::new(config(dir.path(), Some(program)))
            .start()
            .unwrap();
        assert!(
            matches!(
                session.wait(Duration::from_secs(5)),
                SessionEvent::Exited { .. }
            ),
            "the stub ends"
        );
        let got = fs::read_to_string(dir.path().join("claude.args")).unwrap();
        let folder = dir.path().display();
        let tool = |name: &str| format!("mcp__agent-communicator__{name}");
        let mut want: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--model",
            "haiku",
            "--mcp-config",
            &format!("{folder}/mcp.json"),
            "--strict-mcp-config",
            "--tools",
            "",
            "--permission-mode",
            "dontAsk",
            "--no-session-persistence",
            "--append-system-prompt-file",
            &format!("{folder}/prompt.md"),
            "--setting-sources",
            "project,local",
            "--allowedTools",
        ]
        .map(str::to_owned)
        .to_vec();
        want.extend(
            [
                "transcripts_since",
                "search_transcripts",
                "write_note",
                "update_note",
                "link_notes",
                "read_note",
                "search_notes",
                "list_entities",
                "report_batch",
            ]
            .map(tool),
        );
        assert_eq!(got.lines().collect::<Vec<_>>(), want, "the whole argv");
    }

    #[test]
    fn claude_is_found_in_path_then_in_the_usual_places() {
        let dir = tempfile::tempdir().unwrap();
        let runner = ClaudeCode::new(config(dir.path(), None));
        assert_eq!(runner.probe(), Availability::NotInstalled, "nothing there");
        script(
            &dir.path().join("home/.local/bin/claude"),
            "echo '{\"loggedIn\": false}'",
        );
        assert_eq!(
            runner.program(),
            Some(dir.path().join("home/.local/bin/claude")),
            "home place"
        );
        script(
            &dir.path().join("bin/claude"),
            "echo '{\"loggedIn\": true}'",
        );
        assert_eq!(
            runner.program(),
            Some(dir.path().join("bin/claude")),
            "PATH first"
        );
    }

    #[test]
    fn the_login_state_comes_from_auth_status() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("claude");
        script(
            &program,
            "[ \"$1 $2\" = \"auth status\" ] && echo '{\"loggedIn\": true, \"authMethod\": \"claude.ai\"}'",
        );
        assert_eq!(
            ClaudeCode::new(config(dir.path(), Some(program.clone()))).probe(),
            Availability::Ready,
            "logged in"
        );
        script(&program, "echo '{\"loggedIn\": false}'; exit 1");
        assert_eq!(
            ClaudeCode::new(config(dir.path(), Some(program.clone()))).probe(),
            Availability::NotLoggedIn,
            "logged out"
        );
        script(&program, "echo garbage");
        assert_eq!(
            ClaudeCode::new(config(dir.path(), Some(program))).probe(),
            Availability::NotLoggedIn,
            "unreadable"
        );
    }

    const REPORT_LINE: &str = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"mcp__agent-communicator__report_batch","input":{"status":"ok","from_seq":1,"to_seq":3,"note_ids":["01A"],"message":"m"}}]}}"#;

    #[test]
    fn a_message_in_gives_a_report_out_and_the_stop_ends_the_run() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("claude");
        script(
            &program,
            &format!("while read -r line; do echo '{REPORT_LINE}'; done"),
        );
        let mut session = ClaudeCode::new(config(dir.path(), Some(program)))
            .start()
            .unwrap();
        assert_eq!(
            session.wait(Duration::from_millis(50)),
            SessionEvent::Quiet,
            "idle until a message"
        );
        session.submit("New turns are waiting.").unwrap();
        let event = session.wait(Duration::from_secs(5));
        assert_eq!(
            event,
            SessionEvent::Report(BatchReport {
                status: ReportStatus::Ok,
                from_seq: 1,
                to_seq: 3,
                note_ids: vec!["01A".to_owned()],
                message: "m".to_owned()
            }),
            "report"
        );
        session.stop();
        session.stop();
        assert!(
            matches!(
                session.wait(Duration::from_secs(5)),
                SessionEvent::Exited { .. }
            ),
            "ended"
        );
    }

    #[test]
    fn the_log_keeps_each_output_line() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("claude");
        script(
            &program,
            &format!("while read -r line; do echo '{REPORT_LINE}'; done"),
        );
        let log = dir.path().join("stream.log");
        let mut logged = config(dir.path(), Some(program));
        logged.log = Some(log.clone());
        let mut session = ClaudeCode::new(logged).start().unwrap();
        session.submit("go").unwrap();
        assert!(matches!(
            session.wait(Duration::from_secs(5)),
            SessionEvent::Report(_)
        ));
        session.stop();
        assert_eq!(
            fs::read_to_string(log).unwrap().trim_end(),
            REPORT_LINE,
            "the line"
        );
    }

    #[test]
    fn a_retry_and_a_crash_reach_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("claude");
        script(
            &program,
            r#"echo '{"type":"system","subtype":"api_retry","retry_delay_ms":500,"error":"rate_limit"}'; exit 3"#,
        );
        let mut session = ClaudeCode::new(config(dir.path(), Some(program)))
            .start()
            .unwrap();
        assert_eq!(
            session.wait(Duration::from_secs(5)),
            SessionEvent::Retry {
                error: "rate_limit".to_owned(),
                delay_ms: 500
            },
            "retry"
        );
        assert!(
            matches!(
                session.wait(Duration::from_secs(5)),
                SessionEvent::Exited { .. }
            ),
            "crash"
        );
    }

    #[test]
    fn a_missing_program_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            ClaudeCode::new(config(dir.path(), None)).start().is_err(),
            "not installed"
        );
    }
}
