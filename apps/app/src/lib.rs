//! The composition root of the product.
//!
//! [`run`] opens the look ledger, wires it to the macOS shell and runs it.
//! `main.rs` only calls [`run`], so tests can run the whole product through
//! [`run_with`].

mod activity;
mod asr;
mod commands;
mod computer;
mod connect;
mod dev_mic;
mod echo;
mod features;
mod feed;
mod live_audio;
mod looks;
mod mcp;
mod notes_agent;
mod remote;
mod speech;
mod test_copy;
mod voice;
mod voice_log;
mod voice_menu;

use agent_gateway_adapters::Mode;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use button_look::look_for;
use button_look_adapters::appkit;
use button_look_adapters::appkit::LookSource as _;
use button_look_adapters::{FileLedger, app_id};
use button_look_contract::{LedgerError, LookKey};
use features_contract::Features;
pub use looks::{LedgerLooks, PreviewLooks, fallback_look};
pub use voice::{Locations, Ports, Voice, Watch};

/// The most serials that one snapshot run draws.
const MAX_SNAPSHOT_SERIALS: u64 = 500;

/// Where the product finds its look ledger.
pub trait Ledgers {
    /// Opens the ledger with its lock, for the live button.
    ///
    /// # Errors
    ///
    /// Gives `LedgerError::InUse` if another copy holds it, or another
    /// error if it cannot open.
    fn open(&self) -> Result<FileLedger, LedgerError>;

    /// Reads the ledger key without the lock, for previews.
    ///
    /// # Errors
    ///
    /// Gives an error if the ledger cannot be read.
    fn read_key(&self) -> Result<Option<LookKey>, LedgerError>;

    /// Gives the bundle id of the copy that holds the ledger, so a second
    /// copy can bring that copy forward.
    fn app_id(&self) -> String;
}

/// The ledger of the running app id in the user's Application Support
/// folder: a dev build and a release build each have their own.
#[derive(Debug, Clone, Copy)]
pub struct DefaultLedgers;

impl Ledgers for DefaultLedgers {
    fn open(&self) -> Result<FileLedger, LedgerError> {
        // A test copy has a ledger of its own, so it never hands over.
        test_copy::data_dir(&app_id())
            .map_or_else(FileLedger::open_default, |dir| FileLedger::open(&dir))
    }

    fn read_key(&self) -> Result<Option<LookKey>, LedgerError> {
        test_copy::data_dir(&app_id()).map_or_else(FileLedger::read_default_key, |dir| {
            FileLedger::read_key(&dir)
        })
    }

    fn app_id(&self) -> String {
        app_id()
    }
}

/// Runs the product with the command-line arguments and the default ledger.
pub fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    run_with(&args, &DefaultLedgers)
}

/// Runs the product with `args`, the arguments after the program name.
/// Only the button modes open the ledger with its lock.
///
/// - No arguments: show the floating button, with a new look from the
///   ledger at launch and on each click, until the user quits. If another
///   copy holds the ledger, bring that copy forward and end at once.
/// - `mcp`: serve the journal and the notes to an agent as an MCP server on
///   stdin and stdout. It does not open the ledger or show a panel.
/// - `mcp --note-taker`: the same, with only the tools of the note taker.
/// - `--trace`: the same, and print each hover, click and look serial to
///   stderr.
/// - `--self-test`: drive the real panel with synthetic mouse events and
///   check each state, with a ledger in a new temporary folder. It fails if
///   a check fails.
/// - `--self-test --invisible`: the same, with the panel invisible to the
///   user, for tests.
/// - `live-audio`: run invisible test copies of the dev bundle that holds this
///   binary, and check the real capture path and the echo guard (`live_audio`).
/// - `--snapshot <dir>`: draw the rest, hover and after-click states.
/// - `--snapshot <dir> --serials A..B`: draw the rest, hover and listening states of
///   serials A up to B, without B, with the ledger key. The ledger does not
///   move.
pub fn run_with(args: &[String], ledgers: &dyn Ledgers) -> ExitCode {
    let result = match args {
        [] => show_button(ledgers, false),
        [flag] if flag == "--trace" => show_button(ledgers, true),
        [command] if command == "mcp" => {
            mcp::serve(&ledgers.app_id(), Mode::Full).map(|()| Vec::new())
        }
        [command, mode] if command == "mcp" && mode == "--note-taker" => {
            mcp::serve(&ledgers.app_id(), Mode::NoteTaker).map(|()| Vec::new())
        }
        [command] if command == "live-audio" => live_audio::run(),
        [flag] if flag == "--self-test" => self_test(true),
        [flag, mode] if flag == "--self-test" && mode == "--invisible" => self_test(false),
        [flag, dir] if flag == "--snapshot" => {
            let key = looks::preview_key(ledgers.read_key());
            appkit::snapshot(Box::new(PreviewLooks::new(key, 0)), Path::new(dir))
                .and_then(|mut paths| {
                    paths.extend(notes_feed_adapters::appkit::snapshot_feed(Path::new(dir))?);
                    let look =
                        activity::satellite_look(&PreviewLooks::new(key, 0).first_look());
                    paths.extend(notes_feed_adapters::appkit::snapshot_satellite(
                        Path::new(dir),
                        &look,
                    )?);
                    Ok(paths)
                })
                .map(lines)
        }
        [flag, dir, serials_flag, range] if flag == "--snapshot" && serials_flag == "--serials" => {
            parse_range(range).and_then(|(start, end)| {
                let key = looks::preview_key(ledgers.read_key());
                let previews: Vec<_> = (start..end).map(|serial| look_for(key, serial)).collect();
                appkit::snapshot_looks(&previews, Path::new(dir)).map(lines)
            })
        }
        _ => Err(
            "usage: agent-communicator [mcp [--note-taker] | --trace | live-audio | --self-test [--invisible] | --snapshot <dir> [--serials A..B]]"
                .to_owned(),
        ),
    };
    report(result)
}

/// The voice commands, and the menu of computer control that goes with them. Computer
/// control needs the downloaded Dexter and the click helper of the bundle.
fn open_commands(
    app_id: &str,
    data_dir: Option<&Path>,
    speaker: Option<Arc<dyn speech_out_contract::Speaker>>,
    features: &Arc<dyn Features>,
    relay: &activity::Relay,
    switch: Option<Arc<speech_out_adapters::EngineSwitch>>,
) -> (Option<commands::Commands>, Option<appkit::ChoiceMenu>) {
    let computer = data_dir.and_then(|dir| computer::for_bundle(dir, features));
    let commands = commands::for_app(
        app_id,
        speaker,
        features,
        computer.as_ref().map(|c| c.pilot.clone()),
    );
    warm_on_listening(
        relay,
        switch,
        computer.as_ref().map(|c| Arc::clone(&c.warm)),
    );
    (commands, computer.map(|c| c.menu))
}

/// The dev app logs what the speaker says.
fn logged_in_dev(
    speaker: Arc<dyn speech_out_contract::Speaker>,
    data_dir: Option<&PathBuf>,
) -> Arc<dyn speech_out_contract::Speaker> {
    match data_dir {
        Some(dir) if voice_log::is_dev(dir) => commands::logged(speaker),
        _ => speaker,
    }
}

/// One copy shows the button and gives the serials: hand over to it.
fn hand_over(app_id: &str) {
    let found = appkit::bring_forward(app_id);
    looks::log(&format!(
        "another copy runs, so this one ends (brought forward: {found})"
    ));
}

/// A downloaded voice and Dexter need seconds to load: both load while the user speaks.
fn warm_on_listening(
    relay: &activity::Relay,
    switch: Option<Arc<speech_out_adapters::EngineSwitch>>,
    dexter: Option<Arc<dyn Fn() + Send + Sync>>,
) {
    if switch.is_none() && dexter.is_none() {
        return;
    }
    relay.on_listening(Box::new(move || {
        if let Some(switch) = &switch {
            switch.warm();
        }
        if let Some(warm) = &dexter {
            warm();
        }
    }));
}

/// Shows the button until the user quits. If another copy holds the
/// ledger, it brings that copy forward and ends at once, with no panel.
fn show_button(ledgers: &dyn Ledgers, trace: bool) -> Result<Vec<String>, String> {
    let ledger = ledgers.open();
    if matches!(ledger, Err(LedgerError::InUse)) {
        hand_over(&ledgers.app_id());
        return Ok(Vec::new());
    }
    let app_id = ledgers.app_id();
    // The microphone hears the speaker, so the voice input must know when it plays.
    let echo = echo::Echo::new();
    let data_dir = Locations::bundle(&app_id).map(|places| places.data_dir);
    let folder = data_dir.as_ref().ok();
    let downloads = folder.and_then(|dir| speech::downloads(dir));
    let switch = folder.map(|dir| speech::engine_switch(dir, downloads.as_ref()));
    // Every add-on is off until the user turns it on.
    let features = features::open(data_dir.as_ref().ok(), switch.as_deref());
    let speaker = switch.as_ref().map(|switch| {
        let engine: Arc<dyn speech_out_contract::Speaker> =
            Arc::<speech_out_adapters::EngineSwitch>::clone(switch);
        echo::EchoSpeaker::wrap(features::GatedSpeaker::wrap(engine, &features), &echo)
    });
    // The voice input and the note taker tell the satellite what they do.
    let relay = activity::Relay::new();
    let (commands, computer_menu) = open_commands(
        &app_id,
        data_dir.as_ref().ok().map(PathBuf::as_path),
        speaker.clone(),
        &features,
        &relay,
        switch.clone(),
    );
    let voice = open_voice(
        &app_id,
        commands.as_ref().map(|c| Arc::clone(&c.listener)),
        &echo,
        &relay,
    );
    let notes = open_notes(&app_id, &relay);
    let voice_choice = switch.zip(speaker.clone()).map(|(switch, speaker)| {
        let speaker = logged_in_dev(speaker, data_dir.as_ref().ok());
        voice_menu::menu(switch, speaker, Arc::clone(&features), downloads.as_ref())
    });
    let setup: Box<dyn FnOnce(&appkit::FloatingButton)> = Box::new(move |button| {
        // A test copy runs beside the user's copy, which the user sees.
        if test_copy::is_test_copy() {
            button.hide_from_user();
            button.set_ghost(test_copy::ghost());
        }
        // Each item goes to the top of the menu, so the last one added is first.
        if let Some(connect) = connect::menu(&app_id) {
            button.add_action_menu(connect);
        }
        if let Some(menu) = computer_menu {
            button.add_choice_menu(menu);
        }
        if let Some(commands) = commands {
            button.add_text_menu(commands.city_menu);
            button.add_toggle_menu(features::commands_toggle(&features));
        }
        if let Some(choice) = voice_choice {
            button.add_choice_menu(choice);
        }
        if let Some(voice) = voice {
            // `live-audio` drives a test copy with no click.
            if let Some(dir) = test_copy::remote() {
                remote::serve(
                    dir,
                    remote::Parts {
                        voice: Arc::clone(&voice.voice),
                        speaker: speaker.clone(),
                        sink: Arc::<activity::Relay>::clone(&relay),
                    },
                );
            }
            wire_voice(button, voice);
        }
        if let Some(notes) = &notes {
            button.add_notes_menu(notes_agent::menu(notes));
        }
        // Added last, so «Лента заметок» is the first item of the menu.
        if let Ok(data_dir) = &data_dir {
            feed::wire(button, data_dir, notes, speaker, &relay);
        }
    });
    appkit::run_with_setup(Box::new(LedgerLooks::new(ledger)), trace, setup).map(|()| Vec::new())
}

/// Connects the button to voice input: the click, the level and the Bluetooth item.
fn wire_voice(button: &appkit::FloatingButton, voice: VoiceParts) {
    let again = Arc::clone(&voice.voice);
    button.add_choice_menu(asr::menu(&voice.asr, Arc::new(move || again.restart())));
    let starter = Arc::clone(&voice.voice);
    button.set_on_listening(Box::new(move |listening| {
        if listening {
            starter.start();
        } else {
            starter.stop();
        }
    }));
    let level = Arc::clone(&voice.voice);
    button.set_level_source(Box::new(move || level.take_level()));
    let flag = Arc::clone(&voice.bluetooth);
    let file = voice.bluetooth_file;
    button.add_toggle_menu(appkit::ToggleMenu {
        title: BLUETOOTH_TITLE.to_owned(),
        tooltip: BLUETOOTH_TOOLTIP.to_owned(),
        is_on: Box::new({
            let flag = Arc::clone(&flag);
            move || flag.load(Ordering::Acquire)
        }),
        set: Box::new(move |on| {
            flag.store(on, Ordering::Release);
            save_flag(&file, on);
        }),
    });
}

/// The menu item that lets the app open the microphone of a Bluetooth headset.
const BLUETOOTH_TITLE: &str = "Микрофон Bluetooth-наушников";
/// Why the item is off by default.
const BLUETOOTH_TOOLTIP: &str =
    "Включение ухудшает звук в наушниках: macOS переключает их на режим звонка.";

/// What the button needs from voice input.
struct VoiceParts {
    voice: Arc<Voice>,
    asr: Arc<asr::Asr>,
    bluetooth: Arc<AtomicBool>,
    bluetooth_file: PathBuf,
}

/// Reads the saved choice about Bluetooth microphones. The file exists when it is on.
fn load_flag(file: &Path) -> bool {
    file.exists()
}

/// Saves the choice about Bluetooth microphones: the file exists when it is on.
fn save_flag(file: &Path, on: bool) {
    let result = if on {
        std::fs::write(file, b"on")
    } else {
        match std::fs::remove_file(file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    };
    if let Err(error) = result {
        looks::log(&format!("{}: {error}", file.display()));
    }
}

/// Opens the note taker. Without it the button still works, so a failure only logs.
fn open_notes(app_id: &str, relay: &Arc<activity::Relay>) -> Option<Rc<notes_agent::NoteAgent>> {
    let sink: Arc<dyn notes_feed_contract::ActivitySink> = Arc::<activity::Relay>::clone(relay);
    let opened = Locations::bundle(app_id)
        .and_then(|places| notes_agent::open(&places.data_dir, Some(sink)));
    match opened {
        Ok(agent) => Some(Rc::new(agent)),
        Err(error) => {
            looks::log(&format!("notes are off: {error}"));
            None
        }
    }
}

/// Opens voice input in the app bundle. Without it the button still works,
/// so a failure only logs.
fn open_voice(
    app_id: &str,
    listener: Option<Arc<dyn voice_commands_contract::Listener>>,
    echo: &Arc<echo::Echo>,
    relay: &Arc<activity::Relay>,
) -> Option<VoiceParts> {
    let places = match Locations::bundle(app_id) {
        Ok(places) => places,
        Err(error) => {
            looks::log(&format!("voice input is off: {error}"));
            return None;
        }
    };
    let bluetooth_file = places.data_dir.join("bluetooth-input");
    let bluetooth = Arc::new(AtomicBool::new(load_flag(&bluetooth_file)));
    let heard = Arc::clone(echo);
    let speaking: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || heard.playing());
    let sink: Arc<dyn notes_feed_contract::ActivitySink> = Arc::<activity::Relay>::clone(relay);
    let Some(store) = speech::model_store(&places.data_dir) else {
        looks::log("voice input is off: no model catalog");
        return None;
    };
    let macos = places.worker.parent().unwrap_or(&places.data_dir);
    let asr = Arc::new(asr::Asr::new(store, macos, &places.data_dir));
    match Voice::product(
        &places,
        asr.factory(),
        Arc::clone(&bluetooth),
        listener,
        Some(speaking),
        Some(sink),
    ) {
        Ok(voice) => {
            // With the fake microphone of the dev app, listening starts at once: nobody clicks.
            if dev_mic::folder(&places.data_dir).is_some() {
                voice.start();
            }
            Some(VoiceParts {
                voice: Arc::new(voice),
                asr,
                bluetooth,
                bluetooth_file,
            })
        }
        Err(error) => {
            looks::log(&format!("voice input is off: {error}"));
            None
        }
    }
}

/// Gives one line for each written path.
fn lines(paths: Vec<PathBuf>) -> Vec<String> {
    paths
        .into_iter()
        .map(|path| path.display().to_string())
        .collect()
}

/// Runs the self-test with a ledger in a new temporary folder, so the real
/// ledger does not move. The user sees the panel only if `seen`. Gives the
/// report lines, or all of them on a failure.
fn self_test(seen: bool) -> Result<Vec<String>, String> {
    let folder = std::env::temp_dir().join(format!(
        "agent-communicator-self-test-{}",
        std::process::id()
    ));
    let ledger = FileLedger::open(&folder).map_err(|error| error.to_string())?;
    let outcome = appkit::self_test(Box::new(LedgerLooks::new(Ok(ledger))), seen);
    // A leftover temporary folder is harmless, so a failed removal is no error.
    let _ignored: std::io::Result<()> = std::fs::remove_dir_all(&folder);
    let mut report = outcome?;
    // The feed follows the real button window when code moves it.
    let follow = feed::follow_check(seen);
    match follow {
        Ok(lines) => report
            .lines
            .extend(lines.into_iter().map(|line| format!("PASS {line}"))),
        Err(error) => {
            report.lines.push(format!("FAIL {error}"));
            report.passed = false;
        }
    }
    let verdict = if report.passed {
        "self-test passed"
    } else {
        "self-test FAILED"
    };
    let mut lines = report.lines;
    lines.push(verdict.to_owned());
    if report.passed {
        Ok(lines)
    } else {
        Err(lines.join("\n"))
    }
}

/// Parses `A..B` into its bounds. B must be above A, by no more than
/// [`MAX_SNAPSHOT_SERIALS`].
fn parse_range(range: &str) -> Result<(u64, u64), String> {
    let invalid = || format!("--serials takes A..B with A < B, such as 0..6, not {range}");
    let (start, end) = range.split_once("..").ok_or_else(invalid)?;
    let start: u64 = start.parse().map_err(|_parse| invalid())?;
    let end: u64 = end.parse().map_err(|_parse| invalid())?;
    if start >= end {
        return Err(invalid());
    }
    if end - start > MAX_SNAPSHOT_SERIALS {
        return Err(format!(
            "--serials draws at most {MAX_SNAPSHOT_SERIALS} serials"
        ));
    }
    Ok((start, end))
}

/// Prints the written paths, or the error, and gives the exit code.
fn report(result: Result<Vec<String>, String>) -> ExitCode {
    match result {
        Ok(lines) => {
            let mut out = std::io::stdout().lock();
            let written = lines.iter().all(|line| writeln!(out, "{line}").is_ok());
            if written {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            // The process ends next, so a failed write has nowhere to go.
            let _ignored: std::io::Result<()> = writeln!(std::io::stderr(), "error: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn ranges_parse_and_reject_bad_input() {
        assert_eq!(parse_range("0..6"), Ok((0, 6)), "a plain range parses");
        assert!(parse_range("6..6").is_err(), "an empty range fails");
        assert!(parse_range("a..b").is_err(), "letters fail");
        assert!(parse_range("7").is_err(), "a range needs ..");
        assert!(parse_range("0..100000").is_err(), "a huge range fails");
    }
}
