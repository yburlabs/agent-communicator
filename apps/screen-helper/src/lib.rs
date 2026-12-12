//! The click helper of the voice commands.
//!
//! It is the only program that holds the Accessibility permission. It reads
//! one command for each line of stdin and answers with one line on stdout. It
//! does two things: a click and a scroll. It refuses a point outside the
//! window rectangle that comes with the command, and it posts no key.
//!
//! Commands, with all numbers in points:
//!
//! - `click X Y in WX WY WW WH`
//! - `scroll X Y DY in WX WY WW WH`: a negative `DY` scrolls down.
//! - `release`: release the mouse button, if it is down.
//! - `status`: tells the permissions, such as `ok access=yes`.
//!
//! Answers: `ok`, `refused <reason>` or `error <reason>`.
//!
//! The app runs it as `screen-helper serve <socket>`, through `open`, so the
//! helper holds its own permission. The same lines then go over the socket.

mod events;
mod windows;

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// The biggest window side that the helper accepts. No screen is larger.
const MAX_SIDE: i32 = 16_384;

/// The biggest scroll in one command, in lines.
const MAX_LINES: i32 = 20;

/// A point on the screen, in points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    /// Distance from the left edge.
    pub x: i32,
    /// Distance from the top edge.
    pub y: i32,
}

/// A window rectangle, in points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub width: i32,
    /// Height.
    pub height: i32,
}

impl Rect {
    fn sane(&self) -> bool {
        (1..=MAX_SIDE).contains(&self.width) && (1..=MAX_SIDE).contains(&self.height)
    }

    const fn contains(&self, point: Point) -> bool {
        point.x >= self.x
            && point.y >= self.y
            && point.x < self.x.saturating_add(self.width)
            && point.y < self.y.saturating_add(self.height)
    }
}

/// A window of the browser: its number for the system and its rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    /// The number that the system gives the window.
    pub id: u32,
    /// Where it is, in points.
    pub rect: Rect,
}

/// What the helper asks the system to do. A fake implements it in tests.
pub trait Sink {
    /// Click the left button at `at`.
    ///
    /// # Errors
    ///
    /// Gives the reason if the system refused.
    fn click(&mut self, at: Point) -> Result<(), String>;

    /// Scroll `lines` at `at`.
    ///
    /// # Errors
    ///
    /// Gives the reason if the system refused.
    fn scroll(&mut self, at: Point, lines: i32) -> Result<(), String>;

    /// Release the button if it is down.
    fn release(&mut self);

    /// A word for the permissions, such as `access=yes`.
    fn status(&self) -> String;

    /// The front window of Google Chrome, if one shows on the screen.
    fn window(&self) -> Option<Window>;

    /// Write a picture of `window` to `path`, as a PNG whose pixels are points.
    ///
    /// # Errors
    ///
    /// Gives the reason if the system refused.
    fn capture(&mut self, window: Window, path: &Path) -> Result<(), String>;
}

/// A command that passed the parser.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Command {
    Click(Point, Rect),
    Scroll(Point, i32, Rect),
    Release,
    Status,
    Window,
    Capture(PathBuf),
}

/// All numbers of `words`, which hold the word `in` once. The word is dropped.
fn numbers(words: &[&str]) -> Option<Vec<i32>> {
    let mut all = Vec::new();
    let mut seen = 0;
    for word in words {
        if *word == "in" {
            seen += 1;
        } else {
            all.push(word.parse().ok()?);
        }
    }
    (seen == 1).then_some(all)
}

fn parse(line: &str) -> Option<Command> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let (name, rest) = words.split_first()?;
    match (*name, numbers(rest)?.as_slice()) {
        ("click", &[x, y, wx, wy, ww, wh]) if words.get(3) == Some(&"in") => {
            Some(Command::Click(Point { x, y }, rect(wx, wy, ww, wh)))
        }
        ("scroll", &[x, y, dy, wx, wy, ww, wh]) if words.get(4) == Some(&"in") => {
            Some(Command::Scroll(Point { x, y }, dy, rect(wx, wy, ww, wh)))
        }
        _ => None,
    }
}

const fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// A picture goes only to a PNG file at an absolute path with no `..`.
fn picture_path(word: &str) -> Option<PathBuf> {
    let path = PathBuf::from(word);
    let plain = path.is_absolute()
        && path.extension().is_some_and(|ext| ext == "png")
        && !path.components().any(|part| part == Component::ParentDir);
    plain.then_some(path)
}

fn words_of(rect: Rect) -> String {
    format!("{} {} {} {}", rect.x, rect.y, rect.width, rect.height)
}

/// The window of the browser, or the reason the helper has none.
fn front(sink: &dyn Sink) -> Result<Window, String> {
    sink.window()
        .filter(|window| window.rect.sane())
        .ok_or_else(|| "refused no window".to_owned())
}

/// Run one line against `sink` and give the answer.
pub fn handle(line: &str, sink: &mut dyn Sink) -> String {
    let command = match line.trim() {
        "release" => Some(Command::Release),
        "status" => Some(Command::Status),
        "window" => Some(Command::Window),
        other => match other.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["capture", word] => picture_path(word).map(Command::Capture),
            _ => parse(other),
        },
    };
    let Some(command) = command else {
        return "refused not a command".to_owned();
    };
    match command {
        Command::Release => {
            sink.release();
            "ok".to_owned()
        }
        Command::Status => format!("ok {}", sink.status()),
        Command::Window => front(sink).map_or_else(|e| e, |w| format!("ok {}", words_of(w.rect))),
        Command::Capture(path) => match front(sink) {
            Err(refusal) => refusal,
            Ok(window) => match sink.capture(window, &path) {
                Ok(()) => format!("ok {}", words_of(window.rect)),
                Err(why) => format!("error {why}"),
            },
        },
        Command::Click(at, window) => guarded(at, window, || sink.click(at)),
        Command::Scroll(at, lines, window) => {
            if lines == 0 || lines.abs() > MAX_LINES {
                return "refused scroll size".to_owned();
            }
            guarded(at, window, || sink.scroll(at, lines))
        }
    }
}

fn guarded(at: Point, window: Rect, act: impl FnOnce() -> Result<(), String>) -> String {
    if !window.sane() {
        return "refused window".to_owned();
    }
    if !window.contains(at) {
        return "refused point outside the window".to_owned();
    }
    match act() {
        Ok(()) => "ok".to_owned(),
        Err(why) => format!("error {why}"),
    }
}

/// Serve `input` until it ends. The button is released at the end, whatever the reason.
pub fn serve(input: impl BufRead, mut output: impl Write, sink: &mut dyn Sink) {
    for line in input.lines() {
        let Ok(line) = line else { break };
        let answer = handle(&line, sink);
        if writeln!(output, "{answer}")
            .and_then(|()| output.flush())
            .is_err()
        {
            break;
        }
    }
    sink.release();
}

/// How long the helper waits for the app to connect.
const WAIT_FOR_APP: Duration = Duration::from_secs(30);

/// Serve one connection on the socket at `path`, then end.
///
/// The app starts the helper with `open`, so macOS gives it its own
/// permissions, and the app cannot give it a pipe. The helper ends if the app
/// does not connect in time.
///
/// # Errors
///
/// Gives a text if the socket cannot open or the app never connects.
pub fn serve_socket(path: &Path, wait: Duration, sink: &mut dyn Sink) -> Result<(), String> {
    drop(std::fs::remove_file(path));
    let listener = UnixListener::bind(path).map_err(|e| format!("bind: {e}"))?;
    // Only this user may connect.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("chmod: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("socket: {e}"))?;
    let started = Instant::now();
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                if started.elapsed() > wait {
                    drop(std::fs::remove_file(path));
                    return Err("the app did not connect".to_owned());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("accept: {e}")),
        }
    };
    // The stream must block, whatever the listener does.
    stream
        .set_nonblocking(false)
        .map_err(|e| format!("socket: {e}"))?;
    let reader = stream.try_clone().map_err(|e| format!("socket: {e}"))?;
    serve(BufReader::new(reader), stream, sink);
    drop(std::fs::remove_file(path));
    Ok(())
}

/// Run the helper: `serve <socket>` on a socket, else on stdin and stdout.
pub fn run() -> ExitCode {
    let mut sink = events::System::default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let ["serve", path] = args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        match serve_socket(Path::new(path), WAIT_FOR_APP, &mut sink) {
            Ok(()) => ExitCode::SUCCESS,
            Err(why) => {
                drop(writeln!(std::io::stderr(), "screen-helper: {why}"));
                ExitCode::FAILURE
            }
        }
    } else {
        let stdin = std::io::stdin();
        serve(stdin.lock(), std::io::stdout(), &mut sink);
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        events: Vec<String>,
        window: Option<Window>,
    }

    impl Sink for Fake {
        fn click(&mut self, at: Point) -> Result<(), String> {
            self.events.push(format!("click {},{}", at.x, at.y));
            Ok(())
        }

        fn scroll(&mut self, at: Point, lines: i32) -> Result<(), String> {
            self.events
                .push(format!("scroll {},{} {lines}", at.x, at.y));
            Ok(())
        }

        fn release(&mut self) {
            self.events.push("release".to_owned());
        }

        fn status(&self) -> String {
            "access=yes".to_owned()
        }

        fn window(&self) -> Option<Window> {
            self.window
        }

        fn capture(&mut self, window: Window, path: &Path) -> Result<(), String> {
            self.events
                .push(format!("capture {} {}", window.id, path.display()));
            Ok(())
        }
    }

    fn chrome() -> Window {
        Window {
            id: 77,
            rect: rect(100, 50, 800, 600),
        }
    }

    fn run_lines(lines: &str) -> (String, Vec<String>) {
        let mut fake = Fake {
            window: Some(chrome()),
            ..Fake::default()
        };
        let mut out = Vec::new();
        serve(lines.as_bytes(), &mut out, &mut fake);
        (String::from_utf8(out).unwrap(), fake.events)
    }

    #[test]
    fn a_click_inside_the_window_is_posted() {
        let (answers, events) = run_lines("click 150 80 in 100 50 800 600\n");
        assert_eq!(answers, "ok\n");
        assert_eq!(events, ["click 150,80", "release"]);
    }

    #[test]
    fn a_point_outside_the_window_posts_nothing() {
        for line in [
            "click 99 80 in 100 50 800 600",
            "click 150 49 in 100 50 800 600",
            "click 900 80 in 100 50 800 600",
            "click 150 650 in 100 50 800 600",
            "click 2147483647 2147483647 in 100 50 800 600",
            "click -5 -5 in 100 50 800 600",
            "scroll 5 5 -3 in 100 50 800 600",
        ] {
            let (answers, events) = run_lines(&format!("{line}\n"));
            assert!(answers.starts_with("refused"), "{line}: {answers}");
            assert_eq!(events, ["release"], "{line}");
        }
    }

    #[test]
    fn the_edges_follow_the_rule() {
        let (_, inside) =
            run_lines("click 100 50 in 100 50 800 600\nclick 899 649 in 100 50 800 600\n");
        assert_eq!(inside.len(), 3, "both corners that are inside: {inside:?}");
        let (_, outside) =
            run_lines("click 900 649 in 100 50 800 600\nclick 899 650 in 100 50 800 600\n");
        assert_eq!(outside, ["release"]);
    }

    #[test]
    fn a_window_that_is_not_sane_is_refused() {
        for line in [
            "click 5 5 in 0 0 0 0",
            "click 5 5 in 0 0 -10 10",
            "click 5 5 in 0 0 20000 20000",
        ] {
            let (answers, events) = run_lines(&format!("{line}\n"));
            assert_eq!(answers, "refused window\n", "{line}");
            assert_eq!(events, ["release"]);
        }
    }

    #[test]
    fn a_scroll_is_small_and_has_a_direction() {
        let (first, moved) = run_lines("scroll 500 350 -8 in 100 50 800 600\n");
        assert_eq!(
            (first.as_str(), moved[0].as_str()),
            ("ok\n", "scroll 500,350 -8")
        );
        for bad in [
            "scroll 500 350 0 in 100 50 800 600",
            "scroll 500 350 -21 in 100 50 800 600",
        ] {
            let (answers, events) = run_lines(&format!("{bad}\n"));
            assert_eq!(answers, "refused scroll size\n", "{bad}");
            assert_eq!(events, ["release"]);
        }
    }

    #[test]
    fn anything_else_is_not_a_command() {
        for line in [
            "type hello",
            "key return",
            "click 1 2",
            "click 1 2 in 0 0 100",
            "click a b in 0 0 100 100",
            "click 1 2 3 in 0 0 100 100",
            "",
        ] {
            let (answers, events) = run_lines(&format!("{line}\n"));
            assert_eq!(answers, "refused not a command\n", "{line:?}");
            assert_eq!(events, ["release"]);
        }
    }

    #[test]
    fn release_and_status_answer() {
        let (answers, events) = run_lines("status\nrelease\n");
        assert_eq!(answers, "ok access=yes\nok\n");
        assert_eq!(events, ["release", "release"]);
    }

    #[test]
    fn the_socket_serves_one_connection_and_goes() {
        use std::io::Read;
        use std::os::unix::net::UnixStream;

        let path = std::env::temp_dir().join(format!("sh-{}.sock", std::process::id()));
        let at = path.clone();
        let server = std::thread::spawn(move || {
            let mut fake = Fake::default();
            let result = serve_socket(&at, Duration::from_secs(10), &mut fake);
            (result, fake.events)
        });
        let mut client = loop {
            if let Ok(stream) = UnixStream::connect(&path) {
                break stream;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "only this user connects");
        client
            .write_all(b"click 150 80 in 100 50 800 600\n")
            .unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = String::new();
        client.read_to_string(&mut answer).unwrap();
        assert_eq!(answer, "ok\n");
        let (result, events) = server.join().unwrap();
        assert_eq!(result, Ok(()));
        assert_eq!(events, ["click 150,80", "release"]);
        assert!(!path.exists(), "the socket is removed at the end");
    }

    #[test]
    fn the_helper_ends_if_the_app_never_connects() {
        let path = std::env::temp_dir().join(format!("sh-wait-{}.sock", std::process::id()));
        let result = serve_socket(&path, Duration::from_millis(100), &mut Fake::default());
        assert_eq!(result, Err("the app did not connect".to_owned()));
        assert!(!path.exists());
    }

    #[test]
    fn the_window_and_a_capture_answer_with_the_rectangle() {
        let (answers, events) = run_lines("window\ncapture /tmp/a.png\n");
        assert_eq!(answers, "ok 100 50 800 600\nok 100 50 800 600\n");
        assert_eq!(events, ["capture 77 /tmp/a.png", "release"]);
    }

    #[test]
    fn without_a_window_nothing_is_captured() {
        let mut fake = Fake::default();
        let mut out = Vec::new();
        serve(
            b"window\ncapture /tmp/a.png\n".as_slice(),
            &mut out,
            &mut fake,
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "refused no window\nrefused no window\n"
        );
        assert_eq!(fake.events, ["release"]);
    }

    #[test]
    fn a_picture_goes_only_to_a_png_file_at_a_plain_absolute_path() {
        for line in [
            "capture a.png",
            "capture /tmp/a.jpg",
            "capture /tmp/../etc/a.png",
            "capture /tmp/a.png /tmp/b.png",
            "capture",
        ] {
            let (answers, events) = run_lines(&format!("{line}\n"));
            assert_eq!(answers, "refused not a command\n", "{line}");
            assert_eq!(events, ["release"], "{line}");
        }
    }

    #[test]
    fn the_button_is_released_when_the_input_ends() {
        let (_, events) = run_lines("");
        assert_eq!(events, ["release"]);
    }
}
