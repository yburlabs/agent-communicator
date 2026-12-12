//! The Dexter model: a worker process that finds where to click in a picture.
//!
//! The worker is `apps/app/dexter/worker.py`, run inside a sandbox with no
//! network except the loopback. It speaks one JSON object per line. It starts
//! on the first use and ends after [`IDLE`] with no work, so a quiet app holds
//! no model in memory. A stop kills it within one poll step.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write as _};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use voice_commands_contract::{Cancel, CommandError, Decision, Frame, Model, Point};

/// How long the worker lives with no work.
pub const IDLE: Duration = Duration::from_secs(60);

/// How often a wait looks at the stop token.
const POLL: Duration = Duration::from_millis(50);

/// The longest the model takes to load. The first load took 71 s in a test.
const LOAD: Duration = Duration::from_secs(240);

/// The longest one decision takes.
const DECIDE: Duration = Duration::from_secs(40);

/// How the app starts the worker.
#[derive(Clone, Debug)]
pub struct Launch {
    /// The program, such as `/bin/sh`.
    pub program: PathBuf,
    /// Its arguments, such as the launch script and the folder of the pack.
    pub args: Vec<OsString>,
    /// A folder where the app writes the pictures, which the worker can read.
    pub frames: PathBuf,
}

struct Live {
    child: Child,
    input: ChildStdin,
    lines: Receiver<String>,
    loaded: bool,
    last: Instant,
}

impl Live {
    fn kill(&mut self) {
        // The process may be gone already: a failure here is not an error.
        drop(self.child.kill());
        drop(self.child.wait());
    }
}

/// The model. Clones share one worker.
#[derive(Clone)]
pub struct Dexter {
    launch: Arc<Launch>,
    live: Arc<Mutex<Option<Live>>>,
}

impl std::fmt::Debug for Dexter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Dexter")
    }
}

fn failed(why: impl std::fmt::Display) -> CommandError {
    CommandError::Failed(why.to_string())
}

impl Dexter {
    /// A model that starts `launch` when it is first used.
    #[must_use]
    pub fn new(launch: Launch) -> Self {
        Self {
            launch: Arc::new(launch),
            live: Arc::new(Mutex::new(None)),
        }
    }

    /// Start the worker and load the model now, so the first command does not wait for it.
    pub fn warm(&self) {
        let this = self.clone();
        // A failure shows at the first command, which starts the worker again.
        drop(
            thread::Builder::new()
                .name("dexter-warm".to_owned())
                .spawn(move || {
                    drop(this.send(r#"{"op":"load"}"#, &Cancel::new(), LOAD));
                }),
        );
    }

    /// Stop the worker now.
    pub fn stop(&self) {
        let taken = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(mut running) = taken {
            running.kill();
        }
    }

    fn start(&self) -> Result<Live, CommandError> {
        let mut child = Command::new(&self.launch.program)
            .args(&self.launch.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(failed)?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            drop(child.kill());
            return Err(failed("no pipe"));
        };
        let (sender, lines) = channel();
        thread::Builder::new()
            .name("dexter-read".to_owned())
            .spawn(move || {
                for line in BufReader::new(output).lines().map_while(Result::ok) {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            })
            .map_err(failed)?;
        Ok(Live {
            child,
            input,
            lines,
            loaded: false,
            last: Instant::now(),
        })
    }

    /// Send one line and wait for the answer line. A stop kills the worker.
    fn send(
        &self,
        request: &str,
        cancel: &Cancel,
        limit: Duration,
    ) -> Result<String, CommandError> {
        let mut slot = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(self.start()?);
            self.reap();
        }
        let answer = slot
            .as_mut()
            .ok_or_else(|| failed("no worker"))
            .and_then(|worker| exchange(worker, request, cancel, limit));
        if answer.is_err() {
            // A stop, a timeout or a crash: the worker may be in any state.
            if let Some(mut dead) = slot.take() {
                dead.kill();
            }
        }
        answer
    }

    /// A thread that ends the worker after [`IDLE`].
    fn reap(&self) {
        let weak: Weak<Mutex<Option<Live>>> = Arc::downgrade(&self.live);
        // Without the thread the worker lives until the app ends: no harm.
        drop(
            thread::Builder::new()
                .name("dexter-reap".to_owned())
                .spawn(move || {
                    loop {
                        thread::sleep(Duration::from_secs(5));
                        let Some(shared) = weak.upgrade() else { return };
                        if reap_step(&shared) {
                            return;
                        }
                    }
                }),
        );
    }
}

/// Ends the worker if it was idle too long. Tells if the reaper has nothing more to watch.
fn reap_step(shared: &Mutex<Option<Live>>) -> bool {
    let mut slot = shared.lock().unwrap_or_else(PoisonError::into_inner);
    match slot.as_mut() {
        None => true,
        Some(worker) if worker.last.elapsed() >= IDLE => {
            worker.kill();
            *slot = None;
            true
        }
        Some(_) => false,
    }
}

/// Send `request` to a worker that is running. It loads the model first if it must.
fn exchange(
    worker: &mut Live,
    request: &str,
    cancel: &Cancel,
    limit: Duration,
) -> Result<String, CommandError> {
    let is_load = request.contains("\"load\"");
    if !worker.loaded && !is_load {
        worker
            .input
            .write_all(b"{\"op\":\"load\"}\n")
            .map_err(failed)?;
        wait(worker, cancel, LOAD)?;
        worker.loaded = true;
    }
    worker.input.write_all(request.as_bytes()).map_err(failed)?;
    worker.input.write_all(b"\n").map_err(failed)?;
    let answer = wait(worker, cancel, if is_load { LOAD } else { limit });
    if is_load && answer.is_ok() {
        worker.loaded = true;
    }
    worker.last = Instant::now();
    answer
}

fn wait(worker: &Live, cancel: &Cancel, limit: Duration) -> Result<String, CommandError> {
    let start = Instant::now();
    loop {
        if cancel.is_cancelled() {
            return Err(CommandError::Cancelled);
        }
        if start.elapsed() >= limit {
            return Err(failed("the model took too long"));
        }
        match worker.lines.recv_timeout(POLL) {
            Ok(text) => return Ok(text),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err(failed("the worker ended")),
        }
    }
}

/// The answer line of the worker: `{"click":[x,y]}`, `{"done":true}` or `{"error":"..."}`.
fn read_answer(line: &str) -> Result<Decision, CommandError> {
    let value: serde_json::Value = serde_json::from_str(line).map_err(failed)?;
    if let Some(error) = value.get("error").and_then(serde_json::Value::as_str) {
        return Err(failed(error));
    }
    if let Some(click) = value.get("click").and_then(serde_json::Value::as_array) {
        let mut numbers = click
            .iter()
            .map(|n| n.as_i64().and_then(|n| i32::try_from(n).ok()));
        if let (Some(Some(x)), Some(Some(y)), None) =
            (numbers.next(), numbers.next(), numbers.next())
        {
            return Ok(Decision::Click(Point { x, y }));
        }
        return Err(failed("a click needs two numbers"));
    }
    if value.get("done").and_then(serde_json::Value::as_bool) == Some(true) {
        return Ok(Decision::Done);
    }
    Err(failed("the worker gave no decision"))
}

impl Model for Dexter {
    fn decide(
        &self,
        frame: &Frame,
        instruction: &str,
        cancel: &Cancel,
    ) -> Result<Decision, CommandError> {
        std::fs::create_dir_all(&self.launch.frames).map_err(failed)?;
        let name = format!("frame-{}.png", std::process::id());
        let image = self.launch.frames.join(name);
        std::fs::write(&image, &frame.png).map_err(failed)?;
        let request = serde_json::json!({
            "op": "decide",
            "image": image,
            "instruction": instruction,
            "seconds": 20,
        });
        let answer = self.send(&request.to_string(), cancel, DECIDE);
        // The picture holds the screen of the user: never leave it on the disk.
        drop(std::fs::remove_file(&image));
        read_answer(&answer?)
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use voice_commands_contract::Rect;

    use super::*;

    /// A shell script that plays the worker: it answers `load` and each `decide`.
    fn fake(dir: &std::path::Path, decide_answer: &str) -> Dexter {
        let script = dir.join("worker.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nwhile read line; do case \"$line\" in\n*load*) echo '{{\"ok\":true}}';;\n*decide*) echo '{decide_answer}';;\nesac; done\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        Dexter::new(Launch {
            program: script,
            args: vec![],
            frames: dir.join("frames"),
        })
    }

    fn frame() -> Frame {
        Frame {
            rect: Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
            png: vec![1, 2, 3],
        }
    }

    #[test]
    fn a_click_comes_back_as_a_decision() {
        let dir = tempfile::tempdir().unwrap();
        let model = fake(dir.path(), r#"{"click":[12,34]}"#);
        let got = model.decide(&frame(), "Click it.", &Cancel::new());
        assert_eq!(got, Ok(Decision::Click(Point { x: 12, y: 34 })));
        model.stop();
    }

    #[test]
    fn done_and_errors_are_told() {
        let dir = tempfile::tempdir().unwrap();
        let model = fake(dir.path(), r#"{"done":true}"#);
        assert_eq!(
            model.decide(&frame(), "x", &Cancel::new()),
            Ok(Decision::Done)
        );
        model.stop();
        let bad = fake(dir.path(), r#"{"error":"boom"}"#);
        assert_eq!(
            bad.decide(&frame(), "x", &Cancel::new()),
            Err(CommandError::Failed("boom".to_owned()))
        );
        bad.stop();
    }

    #[test]
    fn the_picture_is_deleted_after_the_decision() {
        let dir = tempfile::tempdir().unwrap();
        let model = fake(dir.path(), r#"{"done":true}"#);
        model.decide(&frame(), "x", &Cancel::new()).unwrap();
        let left = std::fs::read_dir(dir.path().join("frames"))
            .unwrap()
            .count();
        assert_eq!(left, 0, "no picture stays");
        model.stop();
    }

    #[test]
    fn stop_kills_a_slow_worker_within_a_second() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("slow.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\nwhile read line; do case \"$line\" in\n*load*) echo '{\"ok\":true}';;\n*decide*) sleep 30;;\nesac; done\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let model = Dexter::new(Launch {
            program: script,
            args: vec![],
            frames: dir.path().join("frames"),
        });
        let cancel = Cancel::new();
        let stopper = cancel.clone();
        let asked = Instant::now();
        let handle = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            stopper.cancel();
        });
        let got = model.decide(&frame(), "x", &cancel);
        handle.join().unwrap();
        assert_eq!(got, Err(CommandError::Cancelled));
        assert!(
            asked.elapsed() < Duration::from_secs(1),
            "{:?}",
            asked.elapsed()
        );
        assert!(model.live.lock().unwrap().is_none(), "the worker is gone");
    }

    #[test]
    fn an_answer_that_is_not_a_decision_is_an_error() {
        for line in [
            r#"{"click":[1]}"#,
            r#"{"click":[1,2,3]}"#,
            "{}",
            "nope",
            r#"{"click":["a",2]}"#,
        ] {
            assert!(read_answer(line).is_err(), "{line}");
        }
    }
}
