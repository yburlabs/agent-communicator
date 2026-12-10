//! `live-audio`: a live test of the real capture path.
//!
//! It runs test copies of the dev bundle that holds this binary (see
//! `test_copy`), each with its own data folder in a new temporary folder
//! and with no visible window. It never touches the user's copy or its
//! data. The dev bundle already has the microphone and audio grants, so no
//! permission prompt appears.
//!
//! 1. Capture: the copy listens to every channel. `afplay` plays speech from
//!    `say`, then 10 s of silence, then more speech, at a low volume. The tap
//!    of `afplay` must hear both parts on one channel that stays open through
//!    the silence, and no channel may open our own tap aggregate.
//! 2. Echo: a copy with the fake microphone and the silent speaker speaks a
//!    text. Speech on the fake microphone during it is dropped as echo. The
//!    same speech after it is a turn.
//! 3. Duplicate: a copy with the fake microphone hears `afplay` through its
//!    tap, and the fake microphone plays the same speech at the same time, as
//!    laptop speakers make a real microphone do. The app turn stays and the
//!    microphone copy is dropped. The same speech on the microphone after the
//!    player ended is the user's and stays.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::test_copy::{DATA_DIR_VAR, DEV_AUDIO_VAR, REMOTE_VAR};

/// The volume of `afplay`: about -26 dB, so the user hardly hears it. A
/// process tap hears the samples after the player's own volume: at 0 it hears
/// silence.
const VOLUME: &str = "0.05";
/// The share of the words of a text that the turns must hold.
const MIN_OVERLAP: f64 = 0.7;
/// The first and the second part of the speech of the capture test.
const FIRST: &str = "The weather in the mountains was cold and windy, so we stayed inside and read books by the fire.";
const SECOND: &str =
    "Tomorrow morning I will call the bank and ask about the new account for the company.";
/// How soon after its sound starts a new app must have its channel, in milliseconds.
/// Core Audio tells of the new player at once. The player needs some 100 ms to
/// start, and the tap some 100 ms to open.
const OPEN_WITHIN_MS: u64 = 1_500;
/// The silence between the two parts, in milliseconds.
const SILENCE_MS: u64 = 10_000;
/// What the app says in the echo test: longer than the speech on the microphone.
const SPOKEN: &str = "This is a test of the echo guard. The app reads this text aloud, and the microphone must not keep it as words of the user. It ends in a few seconds.";
/// The speech on the fake microphone in the echo test.
const HEARD: &str = "Please remember to buy milk and bread on the way home tonight.";
/// The speech that the player and the fake microphone share in the duplicate test.
const SHARED: &str = "In my lab we study how memory works and why people forget names so quickly.";
/// The user's own words in the duplicate test: not in the video.
const OWN: &str = "Please remember to order flowers for my mother on Friday afternoon.";
/// The uid prefix of the aggregate of our own tap.
const OWN_TAP: &str = "com.yburlabs.agent-communicator.tap";

/// One line of `voice.log`: the time in milliseconds since the epoch and the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub ms: u64,
    pub text: String,
}

/// The lines of a `voice.log`.
pub(crate) fn parse(log: &str) -> Vec<Line> {
    log.lines()
        .filter_map(|line| {
            let (ms, text) = line.split_once(' ')?;
            Some(Line {
                ms: ms.parse().ok()?,
                text: text.to_owned(),
            })
        })
        .collect()
}

/// The words of `text`, in lowercase, with no punctuation.
fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The share of the words of `expected` that `heard` holds.
pub(crate) fn overlap(expected: &str, heard: &str) -> f64 {
    let expected = words(expected);
    if expected.is_empty() {
        return 1.0;
    }
    let heard = words(heard);
    let found = expected.iter().filter(|word| heard.contains(*word)).count();
    let share = |count: usize| f64::from(u32::try_from(count).unwrap_or(u32::MAX));
    share(found) / share(expected.len())
}

/// One check of the live test.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Check {
    pub name: &'static str,
    pub pass: bool,
    pub detail: String,
}

const fn check(name: &'static str, pass: bool, detail: String) -> Check {
    Check { name, pass, detail }
}

/// The turns that `channel` committed: their times and words.
fn commits<'a>(lines: &'a [Line], channel: &str) -> Vec<(u64, &'a str)> {
    let marker = format!("{channel} commits: ");
    lines
        .iter()
        .filter_map(|line| {
            line.text
                .strip_prefix(&marker)
                .map(|words| (line.ms, words))
        })
        .collect()
}

/// When the capture test played and stopped.
#[derive(Debug, Clone)]
pub(crate) struct CaptureRun {
    /// The channel of the player. `afplay` has no bundle id, so a test copy
    /// names it by its process: `output:pid:<pid>`.
    pub player: String,
    /// The player started.
    pub played_ms: u64,
    /// The player ended.
    pub ended_ms: u64,
}

/// The check that the channel of the player opens soon after its sound starts.
fn opens_at_once(lines: &[Line], run: &CaptureRun) -> Check {
    let opened_ms = lines
        .iter()
        .find(|line| line.text.strip_prefix("open ") == Some(run.player.as_str()))
        .map(|line| line.ms);
    check(
        "a new app's channel opens at once",
        opened_ms.is_some_and(|ms| ms.saturating_sub(run.played_ms) <= OPEN_WITHIN_MS),
        opened_ms.map_or_else(
            || "the channel never opened".to_owned(),
            |ms| {
                format!(
                    "{} ms after the player started",
                    ms.saturating_sub(run.played_ms)
                )
            },
        ),
    )
}

/// Judge the log of the capture test.
pub(crate) fn judge_capture(lines: &[Line], run: &CaptureRun) -> Vec<Check> {
    let player = run.player.as_str();
    let opened: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.text.strip_prefix("open "))
        .collect();
    let player_opens = opened.iter().filter(|id| **id == player).count();
    let own_tap: Vec<&&str> = opened.iter().filter(|id| id.contains(OWN_TAP)).collect();
    let turns = commits(lines, player);
    let heard: Vec<&str> = turns.iter().map(|(_, words)| *words).collect();
    let all = heard.join(" ");
    let first_ms = turns.first().map_or(0, |(ms, _)| *ms);
    let last_ms = turns.last().map_or(0, |(ms, _)| *ms);
    let early_close = lines.iter().find(|line| {
        line.ms < run.ended_ms
            && (line.text.starts_with(&format!("close {player}:"))
                || line.text.starts_with(&format!("{player} is sick")))
    });
    let closes = |id: &str| {
        lines
            .iter()
            .any(|line| line.text.starts_with(&format!("close {id}:")))
    };
    let unclosed: Vec<&&str> = opened.iter().filter(|id| !closes(id)).collect();
    let others: BTreeSet<&&str> = opened.iter().filter(|id| **id != player).collect();
    vec![
        check(
            "the player has one channel",
            player_opens == 1,
            format!("{player} opened {player_opens} times; other channels: {others:?}"),
        ),
        check(
            "no channel opens our own tap",
            own_tap.is_empty(),
            format!("{own_tap:?}"),
        ),
        check(
            "the first part is heard",
            overlap(FIRST, &all) >= MIN_OVERLAP,
            format!("overlap {:.2}: {heard:?}", overlap(FIRST, &all)),
        ),
        check(
            "the second part is heard after the silence",
            overlap(SECOND, &all) >= MIN_OVERLAP
                && turns.len() >= 2
                && last_ms.saturating_sub(first_ms) >= SILENCE_MS * 7 / 10,
            format!(
                "overlap {:.2}, {} turns over {} ms",
                overlap(SECOND, &all),
                turns.len(),
                last_ms.saturating_sub(first_ms)
            ),
        ),
        opens_at_once(lines, run),
        check(
            "the channel stays open through the silence",
            early_close.is_none() && turns.first().is_some_and(|(ms, _)| *ms >= run.played_ms),
            early_close.map_or_else(
                || "no close and no stall".to_owned(),
                |line| line.text.clone(),
            ),
        ),
        check(
            "stop closes every channel",
            !opened.is_empty() && unclosed.is_empty(),
            format!("not closed: {unclosed:?}"),
        ),
    ]
}

/// When the echo test spoke and played.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EchoRun {
    /// The fake microphone got the speech while the app spoke.
    pub during_ms: u64,
    /// The fake microphone got the speech after the app spoke.
    pub after_ms: u64,
}

/// Judge the log of the echo test.
pub(crate) fn judge_echo(lines: &[Line], run: EchoRun) -> Vec<Check> {
    let channel = crate::dev_mic::channel().id();
    let early: Vec<(u64, &str)> = commits(lines, &channel)
        .into_iter()
        .filter(|(ms, _)| *ms < run.after_ms)
        .collect();
    let dropped: Vec<&str> = lines
        .iter()
        .filter(|line| line.ms >= run.during_ms)
        .filter_map(|line| line.text.strip_prefix(&format!("{channel} echo dropped: ")))
        .collect();
    let late: Vec<&str> = commits(lines, &channel)
        .into_iter()
        .filter(|(ms, _)| *ms >= run.after_ms)
        .map(|(_, words)| words)
        .collect();
    vec![
        check(
            "speech during our own voice is dropped",
            early.is_empty() && overlap(HEARD, &dropped.join(" ")) >= MIN_OVERLAP,
            format!("dropped {dropped:?}; kept {early:?}"),
        ),
        check(
            "the same speech after our voice is a turn",
            overlap(HEARD, &late.join(" ")) >= MIN_OVERLAP,
            format!("kept {late:?}"),
        ),
    ]
}

/// When the duplicate test played.
#[derive(Debug, Clone)]
pub(crate) struct DuplicateRun {
    /// The channel of the player, `output:pid:<pid>`.
    pub player: String,
    /// The player and the fake microphone started the shared speech.
    pub shared_ms: u64,
    /// The fake microphone got the user's own speech, after the player ended.
    pub own_ms: u64,
}

/// Judge the log of the duplicate test.
pub(crate) fn judge_duplicate(lines: &[Line], run: &DuplicateRun) -> Vec<Check> {
    let mic = crate::dev_mic::channel().id();
    let app: Vec<&str> = commits(lines, &run.player)
        .into_iter()
        .map(|(_, words)| words)
        .collect();
    let kept: Vec<(u64, &str)> = commits(lines, &mic);
    let kept_shared: Vec<&str> = kept
        .iter()
        .filter(|(ms, _)| *ms >= run.shared_ms && *ms < run.own_ms)
        .map(|(_, words)| *words)
        .collect();
    let dropped: Vec<&str> = lines
        .iter()
        .filter(|line| line.ms >= run.shared_ms && line.ms < run.own_ms)
        .filter_map(|line| line.text.strip_prefix(&format!("{mic} copy of ")))
        .collect();
    let own: Vec<&str> = kept
        .iter()
        .filter(|(ms, _)| *ms >= run.own_ms)
        .map(|(_, words)| *words)
        .collect();
    vec![
        check(
            "the app channel keeps the shared speech",
            overlap(SHARED, &app.join(" ")) >= MIN_OVERLAP,
            format!("overlap {:.2}: {app:?}", overlap(SHARED, &app.join(" "))),
        ),
        check(
            "the microphone copy of it is dropped",
            !dropped.is_empty() && overlap(SHARED, &kept_shared.join(" ")) < 0.3,
            format!("dropped {dropped:?}; kept {kept_shared:?}"),
        ),
        check(
            "the user's own speech on the microphone is kept",
            overlap(OWN, &own.join(" ")) >= MIN_OVERLAP,
            format!("kept {own:?}"),
        ),
    ]
}

/// The time now, in milliseconds since the epoch, as `voice.log` writes it.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| {
            u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
        })
}

/// A test copy of the dev app, started by `open`, so that macOS counts it as
/// the dev app and uses the grants of the dev app.
struct TestCopy {
    data: PathBuf,
    remote: PathBuf,
    pid: Option<String>,
}

impl TestCopy {
    fn start(bundle: &Path, folder: &Path, dev_audio: Option<&Path>) -> Result<Self, String> {
        let data = folder.join("data");
        let remote = folder.join("remote");
        for dir in [&data, &remote] {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        if dev_audio.is_some() {
            // The system voice plays into a counter, so the test makes no sound.
            std::fs::write(data.join("dev-silent"), "").map_err(|e| e.to_string())?;
            std::fs::write(data.join("tts-voice"), "language: en\nru: auto\nen: auto\n")
                .map_err(|e| e.to_string())?;
        }
        let mut open = Command::new("/usr/bin/open");
        open.args(["-n", "-g", "-j", "-a"]).arg(bundle);
        open.arg("--env")
            .arg(format!("{DATA_DIR_VAR}={}", data.display()));
        open.arg("--env")
            .arg(format!("{REMOTE_VAR}={}", remote.display()));
        if let Some(dir) = dev_audio {
            open.arg("--env")
                .arg(format!("{DEV_AUDIO_VAR}={}", dir.display()));
        }
        let status = open.status().map_err(|e| format!("open: {e}"))?;
        if !status.success() {
            return Err(format!("open failed: {status}"));
        }
        let mut copy = Self {
            data,
            remote,
            pid: None,
        };
        let ready = copy.wait_for(Duration::from_secs(20), |line| {
            line.text.starts_with("remote ready pid ")
        })?;
        copy.pid = ready.text.rsplit(' ').next().map(str::to_owned);
        Ok(copy)
    }

    fn lines(&self) -> Vec<Line> {
        parse(&std::fs::read_to_string(self.data.join("voice.log")).unwrap_or_default())
    }

    /// Wait until a line of the log matches `found`.
    fn wait_for(&self, limit: Duration, found: impl Fn(&Line) -> bool) -> Result<Line, String> {
        let start = Instant::now();
        loop {
            if let Some(line) = self.lines().into_iter().find(|line| found(line)) {
                return Ok(line);
            }
            if start.elapsed() > limit {
                return Err(format!(
                    "waited {} s in vain; the log ends with:\n{}",
                    limit.as_secs(),
                    excerpt(&self.lines(), 15)
                ));
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// Run a command of the remote control and wait until it is done.
    fn send(&self, name: &str, text: &str) -> Result<(), String> {
        let temp = self.remote.join(format!("{name}.tmp"));
        std::fs::write(&temp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&temp, self.remote.join(name)).map_err(|e| e.to_string())?;
        let done = format!("remote {name} done");
        self.wait_for(Duration::from_secs(20), |line| line.text == done)
            .map(|_| ())
    }
}

impl Drop for TestCopy {
    fn drop(&mut self) {
        if let Some(pid) = &self.pid {
            // The copy is ours: the pid comes from its own log.
            let _ended = Command::new("/bin/kill").arg(pid).status();
        }
    }
}

/// The last `count` lines of a log, for a report.
fn excerpt(lines: &[Line], count: usize) -> String {
    lines
        .iter()
        .skip(lines.len().saturating_sub(count))
        .map(|line| format!("  {} {}", line.ms, line.text))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Write `text` as speech from `say`, 16 kHz mono, as the fake microphone needs.
fn speech(path: &Path, text: &str) -> Result<(), String> {
    let status = Command::new("/usr/bin/say")
        .args([
            "-v",
            "Samantha",
            "--file-format=WAVE",
            "--data-format=LEI16@16000",
            "-o",
        ])
        .arg(path)
        .arg(text)
        .status()
        .map_err(|e| format!("say: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("say failed: {status}"))
    }
}

/// The bundle that holds this binary: `<bundle>/Contents/MacOS/agent-communicator`.
fn own_bundle() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundle = exe
        .ancestors()
        .nth(3)
        .filter(|dir| dir.extension().is_some_and(|ext| ext == "app"))
        .ok_or("run live-audio from the dev bundle: mise run live:audio")?;
    let signature = Command::new("/usr/bin/codesign")
        .arg("-dv")
        .arg(bundle)
        .output()
        .map_err(|e| format!("codesign: {e}"))?;
    let text = String::from_utf8_lossy(&signature.stderr);
    if !text.contains("Identifier=com.yburlabs.agent-communicator.dev") {
        return Err("live-audio runs only from the dev bundle".to_owned());
    }
    if text.contains("Signature=adhoc") {
        // An ad hoc signature has no grants: macOS would ask the user again.
        return Err("the dev bundle is signed ad hoc, so it has no microphone grant".to_owned());
    }
    Ok(bundle.to_path_buf())
}

/// The capture test. It gives its checks and the log of the copy.
fn capture(bundle: &Path, work: &Path) -> Result<(Vec<Check>, Vec<Line>), String> {
    let speech_file = work.join("capture.wav");
    // The speech starts at once: a new app's channel opens when Core Audio
    // tells of the player, so its first words are heard. The player keeps its
    // stream open through the silence between the parts, so the tap gets
    // silent frames there, not no frames.
    let spoken = format!("{FIRST} [[slnc {SILENCE_MS}]] {SECOND}");
    speech(&speech_file, &spoken)?;
    let copy = TestCopy::start(bundle, &work.join("capture"), None)?;
    copy.send("listen", "")?;
    // Let the microphones open first.
    thread::sleep(Duration::from_secs(3));
    let played_ms = now_ms();
    let mut afplay = Command::new("/usr/bin/afplay")
        .args(["-v", VOLUME])
        .arg(&speech_file)
        .spawn()
        .map_err(|e| format!("afplay: {e}"))?;
    let channel = format!("output:pid:{}", afplay.id());
    let status = afplay.wait().map_err(|e| format!("afplay: {e}"))?;
    let ended_ms = now_ms();
    if !status.success() {
        return Err(format!("afplay failed: {status}"));
    }
    // The player is gone, so its channel closes at the next scan, with its last words.
    let closed = format!("close {channel}:");
    let _closed = copy.wait_for(Duration::from_secs(8), |line| {
        line.text.starts_with(&closed)
    });
    copy.send("stop", "")?;
    let lines = copy.lines();
    let run = CaptureRun {
        player: channel,
        played_ms,
        ended_ms,
    };
    Ok((judge_capture(&lines, &run), lines))
}

/// Move `wav` into the folder of the fake microphone, whole.
fn play_on_mic(wav: &Path, dir: &Path, name: &str) -> Result<u64, String> {
    let temp = dir.join(format!("{name}.tmp"));
    std::fs::copy(wav, &temp).map_err(|e| e.to_string())?;
    let at = now_ms();
    std::fs::rename(&temp, dir.join(format!("{name}.wav"))).map_err(|e| e.to_string())?;
    Ok(at)
}

/// The echo test. It gives its checks and the log of the copy.
fn echo(bundle: &Path, work: &Path) -> Result<(Vec<Check>, Vec<Line>), String> {
    let wav = work.join("heard.wav");
    speech(&wav, HEARD)?;
    let mic = work.join("echo-mic");
    std::fs::create_dir_all(&mic).map_err(|e| e.to_string())?;
    let copy = TestCopy::start(bundle, &work.join("echo"), Some(&mic))?;
    copy.send("listen", "")?;
    let channel = crate::dev_mic::channel().id();
    let opened = format!("open {channel}");
    copy.wait_for(Duration::from_secs(10), |line| line.text == opened)?;
    copy.send("say", SPOKEN)?;
    copy.wait_for(Duration::from_secs(10), |line| {
        line.text.starts_with("silent playback: sentence")
    })?;
    let during_ms = play_on_mic(&wav, &mic, "during")?;
    copy.wait_for(Duration::from_secs(30), |line| {
        line.text.starts_with("remote speech ended")
    })?;
    // The echo guard keeps 0.3 s after our voice.
    thread::sleep(Duration::from_secs(1));
    let after_ms = play_on_mic(&wav, &mic, "after")?;
    let committed = format!("{channel} commits: ");
    let _kept = copy.wait_for(Duration::from_secs(15), |line| {
        line.ms >= after_ms && line.text.starts_with(&committed)
    });
    copy.send("stop", "")?;
    let lines = copy.lines();
    Ok((
        judge_echo(
            &lines,
            EchoRun {
                during_ms,
                after_ms,
            },
        ),
        lines,
    ))
}

/// The duplicate test. It gives its checks and the log of the copy.
fn duplicate(bundle: &Path, work: &Path) -> Result<(Vec<Check>, Vec<Line>), String> {
    let shared = work.join("shared.wav");
    // The channel of the player opens at the next scan, up to 2 s after its sound starts.
    speech(&shared, &format!("[[slnc 3000]] {SHARED}"))?;
    let own = work.join("own.wav");
    speech(&own, OWN)?;
    let mic = work.join("duplicate-mic");
    std::fs::create_dir_all(&mic).map_err(|e| e.to_string())?;
    let copy = TestCopy::start(bundle, &work.join("duplicate"), Some(&mic))?;
    copy.send("listen", "")?;
    let channel = crate::dev_mic::channel().id();
    let opened = format!("open {channel}");
    copy.wait_for(Duration::from_secs(10), |line| line.text == opened)?;
    let mut afplay = Command::new("/usr/bin/afplay")
        .args(["-v", VOLUME])
        .arg(&shared)
        .spawn()
        .map_err(|e| format!("afplay: {e}"))?;
    let player = format!("output:pid:{}", afplay.id());
    let shared_ms = play_on_mic(&shared, &mic, "shared")?;
    let status = afplay.wait().map_err(|e| format!("afplay: {e}"))?;
    if !status.success() {
        return Err(format!("afplay failed: {status}"));
    }
    // The player is gone, so its channel closes with its last words at the next scan.
    let closed = format!("close {player}:");
    let _closed = copy.wait_for(Duration::from_secs(8), |line| {
        line.text.starts_with(&closed)
    });
    // The microphone turn waits 3 s for an app turn, and an app counts as heard for 5 s.
    thread::sleep(Duration::from_secs(8));
    let own_ms = play_on_mic(&own, &mic, "own")?;
    let committed = format!("{channel} commits: ");
    let _kept = copy.wait_for(Duration::from_secs(15), |line| {
        line.ms >= own_ms && line.text.starts_with(&committed)
    });
    copy.send("stop", "")?;
    let lines = copy.lines();
    let run = DuplicateRun {
        player,
        shared_ms,
        own_ms,
    };
    Ok((judge_duplicate(&lines, &run), lines))
}

/// One part of the live test: its checks and the log of its copy.
type LiveTest = fn(&Path, &Path) -> Result<(Vec<Check>, Vec<Line>), String>;

/// Run the live test. It gives the report, or an error with the report if a check fails.
pub(crate) fn run() -> Result<Vec<String>, String> {
    let bundle = own_bundle()?;
    let started = Instant::now();
    let work = std::env::temp_dir().join(format!("agent-communicator-live-{}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let mut report = Vec::new();
    let mut failed = false;
    let tests: [(&str, LiveTest); 3] = [
        ("capture", capture),
        ("echo", echo),
        ("duplicate", duplicate),
    ];
    for (name, test) in tests {
        match test(&bundle, &work) {
            Ok((checks, lines)) => {
                let mut bad = false;
                for check in checks {
                    bad |= !check.pass;
                    let verdict = if check.pass { "PASS" } else { "FAIL" };
                    report.push(format!(
                        "{verdict} {name}: {} ({})",
                        check.name, check.detail
                    ));
                }
                if bad {
                    report.push(format!("{name} log:\n{}", excerpt(&lines, 60)));
                }
                failed |= bad;
            }
            Err(error) => {
                report.push(format!("FAIL {name}: {error}"));
                failed = true;
            }
        }
    }
    let seconds = started.elapsed().as_secs();
    if failed {
        report.push(format!(
            "live-audio failed in {seconds} s; the logs are in {}",
            work.display()
        ));
        return Err(report.join("\n"));
    }
    // A passed run leaves nothing behind: the logs hold words.
    let _removed = std::fs::remove_dir_all(&work);
    report.push(format!("live-audio passed in {seconds} s"));
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(ms: u64, text: &str) -> Line {
        Line {
            ms,
            text: text.to_owned(),
        }
    }

    #[test]
    fn a_log_line_is_a_time_and_a_text() {
        assert_eq!(
            parse("17 open input:a\nnot a line\n18 close input:a: frames=1"),
            vec![
                line(17, "open input:a"),
                line(18, "close input:a: frames=1")
            ]
        );
    }

    #[test]
    fn overlap_counts_the_words_of_the_text_that_were_heard() {
        assert!((overlap("Call the bank, now!", "call THE bank") - 0.75).abs() < 1e-9);
        assert!((overlap("", "anything") - 1.0).abs() < 1e-9);
        assert!(overlap("milk and bread", "") < 1e-9);
    }

    const PLAYER: &str = "output:pid:42";

    fn run() -> CaptureRun {
        CaptureRun {
            player: PLAYER.to_owned(),
            played_ms: 900,
            ended_ms: 17_000,
        }
    }

    fn capture_log(close_ms: u64) -> Vec<Line> {
        vec![
            line(100, "open input:coreaudio:BuiltInMicrophoneDevice"),
            line(1_000, &format!("open {PLAYER}")),
            line(3_000, &format!("{PLAYER} commits: {FIRST}")),
            line(16_000, &format!("{PLAYER} commits: {SECOND}")),
            line(close_ms, &format!("close {PLAYER}: frames=9")),
            line(
                19_000,
                "close input:coreaudio:BuiltInMicrophoneDevice: frames=9",
            ),
        ]
    }

    #[test]
    fn a_good_capture_passes_every_check() {
        let checks = judge_capture(&capture_log(18_000), &run());
        assert!(checks.iter().all(|c| c.pass), "{checks:?}");
    }

    #[test]
    fn a_close_in_the_silence_fails() {
        let checks = judge_capture(&capture_log(8_000), &run());
        let failed: Vec<&str> = checks.iter().filter(|c| !c.pass).map(|c| c.name).collect();
        assert_eq!(failed, vec!["the channel stays open through the silence"]);
    }

    #[test]
    fn a_late_open_fails() {
        let mut lines = capture_log(18_000);
        lines.retain(|l| l.text != format!("open {PLAYER}"));
        lines.push(line(900 + OPEN_WITHIN_MS + 1, &format!("open {PLAYER}")));
        let checks = judge_capture(&lines, &run());
        let failed: Vec<&str> = checks.iter().filter(|c| !c.pass).map(|c| c.name).collect();
        assert_eq!(failed, vec!["a new app's channel opens at once"]);
    }

    #[test]
    fn our_own_tap_or_a_second_open_fails() {
        let mut lines = capture_log(18_000);
        lines.push(line(5_000, &format!("open {PLAYER}")));
        lines.push(line(5_100, &format!("open input:coreaudio:{OWN_TAP}.1.2")));
        let checks = judge_capture(&lines, &run());
        let failed: Vec<&str> = checks.iter().filter(|c| !c.pass).map(|c| c.name).collect();
        assert_eq!(
            failed,
            vec![
                "the player has one channel",
                "no channel opens our own tap",
                "stop closes every channel"
            ]
        );
    }

    #[test]
    fn echo_is_dropped_and_the_later_speech_is_kept() {
        let mic = crate::dev_mic::channel().id();
        let good = vec![
            line(2_000, &format!("{mic} echo dropped: {HEARD}")),
            line(9_000, &format!("{mic} commits: {HEARD}")),
        ];
        let run = EchoRun {
            during_ms: 1_000,
            after_ms: 8_000,
        };
        assert!(judge_echo(&good, run).iter().all(|c| c.pass));
        let leaked = vec![line(2_000, &format!("{mic} commits: {HEARD}"))];
        assert!(judge_echo(&leaked, run).iter().all(|c| !c.pass));
    }

    #[test]
    fn a_dropped_copy_and_a_kept_own_speech_pass() {
        let mic = crate::dev_mic::channel().id();
        let run = DuplicateRun {
            player: PLAYER.to_owned(),
            shared_ms: 1_000,
            own_ms: 20_000,
        };
        let good = vec![
            line(6_000, &format!("{PLAYER} commits: {SHARED}")),
            line(6_200, &format!("{mic} copy of {PLAYER} dropped: {SHARED}")),
            line(25_000, &format!("{mic} commits: {OWN}")),
        ];
        assert!(judge_duplicate(&good, &run).iter().all(|c| c.pass));
        let leaked = vec![
            line(6_000, &format!("{PLAYER} commits: {SHARED}")),
            line(6_200, &format!("{mic} commits: {SHARED}")),
            line(25_000, &format!("{mic} commits: {OWN}")),
        ];
        let failed: Vec<&str> = judge_duplicate(&leaked, &run)
            .iter()
            .filter(|c| !c.pass)
            .map(|c| c.name)
            .collect();
        assert_eq!(failed, vec!["the microphone copy of it is dropped"]);
    }
}
