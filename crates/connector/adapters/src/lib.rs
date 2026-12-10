//! The I/O of the `connector` module: Claude Code, Claude Desktop and the clipboard.

mod bundle;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use connector::add_args;
use connector_contract::{ClaudeCode, Clipboard, ConnectError, DesktopBundles, ServerSpec};

/// How long a `claude` call may run. `claude mcp get` starts the server to check it.
const CLAUDE_TIMEOUT: Duration = Duration::from_secs(30);
/// The bundle id of Claude Desktop.
const DESKTOP_BUNDLE_ID: &str = "com.anthropic.claudefordesktop";

/// The places to look for `claude` after `PATH`, relative to the home folder.
const HOME_PLACES: [&str; 3] = [".local/bin", ".claude/local", ".npm-global/bin"];
const SYSTEM_PLACES: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

fn failed(what: &str, error: impl std::fmt::Display) -> ConnectError {
    ConnectError::Failed(format!("{what}: {error}"))
}

/// What a finished program gave.
struct Finished {
    success: bool,
    stdout: String,
    stderr: String,
}

/// Run `program` and wait at most `limit`.
fn run(program: &Path, args: &[String], limit: Duration) -> Result<Finished, ConnectError> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failed(&program.display().to_string(), e))?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                drop(child.kill());
                drop(child.wait());
                return Err(ConnectError::Failed(format!(
                    "{} did not finish in {} s",
                    program.display(),
                    limit.as_secs()
                )));
            }
            Err(e) => return Err(failed("wait", e)),
        }
    }
    let output = child.wait_with_output().map_err(|e| failed("output", e))?;
    Ok(Finished {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// The `claude` program of the user.
#[derive(Clone, Debug)]
pub struct ClaudeCli {
    program: Option<PathBuf>,
}

impl ClaudeCli {
    /// Find `claude` in the folders of `PATH`, then in the usual install places.
    #[must_use]
    pub fn locate(path: &[PathBuf], home: &Path) -> Self {
        let from_home = HOME_PLACES.iter().map(|place| home.join(place));
        let system = SYSTEM_PLACES.iter().map(PathBuf::from);
        let program = path
            .iter()
            .cloned()
            .chain(from_home)
            .chain(system)
            .map(|folder| folder.join("claude"))
            .find(|candidate| candidate.is_file());
        Self { program }
    }

    fn program(&self) -> Result<&Path, ConnectError> {
        self.program
            .as_deref()
            .ok_or(ConnectError::ClaudeCodeMissing)
    }

    fn call(&self, args: &[&str]) -> Result<Finished, ConnectError> {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        run(self.program()?, &args, CLAUDE_TIMEOUT)
    }
}

impl ClaudeCode for ClaudeCli {
    fn installed(&self) -> bool {
        self.program.is_some()
    }

    fn registered(&self, name: &str) -> Result<Option<String>, ConnectError> {
        let done = self.call(&["mcp", "get", name])?;
        Ok(done.success.then_some(done.stdout))
    }

    fn remove(&self, name: &str) -> Result<(), ConnectError> {
        let done = self.call(&["mcp", "remove", "--scope", "user", name])?;
        if done.success {
            Ok(())
        } else {
            Err(ConnectError::Failed(done.stderr.trim().to_owned()))
        }
    }

    fn add(&self, spec: &ServerSpec) -> Result<(), ConnectError> {
        let args = add_args(spec);
        let done = run(self.program()?, &args, CLAUDE_TIMEOUT)?;
        if done.success {
            Ok(())
        } else {
            Err(ConnectError::Failed(done.stderr.trim().to_owned()))
        }
    }
}

/// Makes the MCP Bundle in a folder and opens it with Claude Desktop.
#[derive(Clone, Debug)]
pub struct MacBundles {
    folder: PathBuf,
}

impl MacBundles {
    /// Keep the bundles in `folder`.
    #[must_use]
    pub const fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// Write the bundle of `spec` and give its path.
    ///
    /// # Errors
    ///
    /// Returns an error if the folder or the file cannot be written.
    pub fn write(&self, spec: &ServerSpec) -> Result<PathBuf, ConnectError> {
        std::fs::create_dir_all(&self.folder).map_err(|e| failed("bundle folder", e))?;
        let file = self.folder.join(format!("{}.mcpb", spec.name));
        std::fs::write(&file, bundle::build(spec)?).map_err(|e| failed("write the bundle", e))?;
        Ok(file)
    }
}

impl DesktopBundles for MacBundles {
    fn open(&self, spec: &ServerSpec) -> Result<String, ConnectError> {
        let file = self.write(spec)?;
        let args = [
            "-b".to_owned(),
            DESKTOP_BUNDLE_ID.to_owned(),
            file.display().to_string(),
        ];
        let done = run(Path::new("/usr/bin/open"), &args, CLAUDE_TIMEOUT)?;
        if done.success {
            Ok(file.display().to_string())
        } else {
            Err(ConnectError::Failed(format!(
                "Claude Desktop did not open the bundle: {}",
                done.stderr.trim()
            )))
        }
    }
}

/// The clipboard of macOS, through `pbcopy`.
#[derive(Clone, Copy, Debug, Default)]
pub struct PbCopy;

impl Clipboard for PbCopy {
    fn copy(&self, text: &str) -> Result<(), ConnectError> {
        let mut child = Command::new("/usr/bin/pbcopy")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| failed("pbcopy", e))?;
        child
            .stdin
            .take()
            .ok_or_else(|| ConnectError::Failed("pbcopy has no input".to_owned()))?
            .write_all(text.as_bytes())
            .map_err(|e| failed("pbcopy", e))?;
        let status = child.wait().map_err(|e| failed("pbcopy", e))?;
        if status.success() {
            Ok(())
        } else {
            Err(ConnectError::Failed("pbcopy failed".to_owned()))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn spec() -> ServerSpec {
        ServerSpec {
            name: "agent-communicator".to_owned(),
            title: "Agent Communicator".to_owned(),
            binary: "/App/agent-communicator".to_owned(),
            version: "0.1.0".to_owned(),
        }
    }

    #[test]
    fn claude_is_found_in_path_then_in_the_usual_places() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();
        assert!(!ClaudeCli::locate(&[], &home).installed(), "none");
        script(&home.join(".local/bin"), "claude", "exit 0");
        assert!(ClaudeCli::locate(&[], &home).installed(), "home place");
    }

    #[test]
    fn the_claude_calls_pass_the_right_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        script(
            dir.path(),
            "claude",
            &format!(
                "echo \"$@\" >> {}; [ \"$2\" = get ] && [ \"$3\" = known ] && echo 'Command: /x'; [ \"$2\" = get ] && [ \"$3\" != known ] && exit 1; exit 0",
                log.display()
            ),
        );
        let claude = ClaudeCli::locate(&[dir.path().to_path_buf()], dir.path());
        assert_eq!(
            claude.registered("known").unwrap().as_deref(),
            Some("Command: /x\n"),
            "found"
        );
        assert_eq!(claude.registered("other").unwrap(), None, "not found");
        claude.remove("known").unwrap();
        claude.add(&spec()).unwrap();
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("mcp remove --scope user known"), "{text}");
        assert!(
            text.contains("mcp add --scope user --transport stdio agent-communicator -- /App/agent-communicator mcp"),
            "{text}"
        );
    }

    #[test]
    fn the_bundle_is_written_under_the_name_of_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let file = MacBundles::new(dir.path().join("connector"))
            .write(&spec())
            .unwrap();
        assert_eq!(file.file_name().unwrap(), "agent-communicator.mcpb", "name");
        assert!(file.metadata().unwrap().len() > 100, "not empty");
    }

    #[test]
    fn a_failing_claude_reports_its_message() {
        let dir = tempfile::tempdir().unwrap();
        script(dir.path(), "claude", "echo 'nope' >&2; exit 2");
        let claude = ClaudeCli::locate(&[dir.path().to_path_buf()], dir.path());
        assert_eq!(
            claude.add(&spec()),
            Err(ConnectError::Failed("nope".to_owned())),
            "stderr"
        );
        let missing = ClaudeCli::locate(&[], dir.path().join("none").as_path());
        assert_eq!(
            missing.remove("x"),
            Err(ConnectError::ClaudeCodeMissing),
            "missing"
        );
    }
}
