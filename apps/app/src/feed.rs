//! The notes feed beside the button: the store over the journal file, the
//! hover hook, the menu item «Лента заметок» and the global shortcut.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use button_look_adapters::appkit::{CommandItem, FloatingButton};
use notes_feed::NotesFeed;
use notes_feed_adapters::appkit::{
    FeedPanel, FeedParts, SHORTCUT_KEY, main_thread, register_shortcut,
};
use transcript_journal_adapters::SqliteJournal;
use transcript_journal_contract::Journal;
use voice_notes::ValidatedNotes;
use voice_notes_adapters::SqliteNotes;
use voice_notes_contract::Notes;

use speech_out_contract::Speaker;

use crate::activity::{self, Relay};
use crate::looks;
use crate::notes_agent::NoteAgent;
use crate::voice_log;

/// The title of the menu item that opens the feed.
const MENU_TITLE: &str = "Лента заметок";

fn now_ms() -> i64 {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

/// The feed store over the notes and the turns in `data_dir`.
fn open_store(data_dir: &Path) -> Result<NotesFeed, String> {
    let file = data_dir.join("transcripts.sqlite");
    let journal: Arc<dyn Journal> =
        Arc::new(SqliteJournal::open(&file).map_err(|e| e.to_string())?);
    let store: Arc<dyn Notes> = Arc::new(SqliteNotes::open(&file).map_err(|e| e.to_string())?);
    let notes: Arc<dyn Notes> = Arc::new(ValidatedNotes::new(store, Arc::clone(&journal)));
    Ok(NotesFeed::new(notes, journal, Box::new(now_ms)))
}

/// Builds the feed and connects it to `button`. Without the notes file the
/// button still works, so a failure only logs.
pub(crate) fn wire(
    button: &FloatingButton,
    data_dir: &Path,
    agent: Option<Rc<NoteAgent>>,
    speaker: Option<Arc<dyn Speaker>>,
    relay: &Relay,
) {
    let store = match open_store(data_dir) {
        Ok(store) => store,
        Err(error) => {
            looks::log(&format!("the notes feed is off: {error}"));
            return;
        }
    };
    let mtm = match main_thread() {
        Ok(mtm) => mtm,
        Err(error) => {
            looks::log(&format!("the notes feed is off: {error}"));
            return;
        }
    };
    let panel = Rc::new(FeedPanel::new(
        mtm,
        FeedParts {
            store: Box::new(store),
            taker_on: Box::new(move || {
                agent
                    .as_ref()
                    .is_some_and(|agent| agent.status().1.enabled())
            }),
            remember_size: true,
            // None outside a bundle with the voices: the feed shows no play button.
            speaker,
        },
    ));
    attach(button, &panel);
    let test_copy = crate::test_copy::is_test_copy();
    if test_copy {
        panel.set_invisible();
        panel.set_ghost(crate::test_copy::ghost());
    }
    relay.connect(panel.sink(Box::new(|happening, change| {
        voice_log::trace(&format!(
            "activity {} -> held {} mood {:?} trouble {} cues {:?}",
            activity::name(happening),
            change.scene.held,
            change.scene.mood,
            change.scene.trouble,
            change.cues.iter().map(cue_name).collect::<Vec<_>>()
        ));
    })));
    let hover = Rc::clone(&panel);
    button.set_on_hover(Box::new(move |hovered, frame| {
        hover.button_hover(hovered, frame);
    }));
    let menu = Rc::clone(&panel);
    button.add_command_menu(CommandItem {
        title: MENU_TITLE.to_owned(),
        shortcut_key: SHORTCUT_KEY.to_owned(),
        action: Box::new(move || menu.open()),
    });
    // The user's copy owns the shortcut.
    if test_copy {
        return;
    }
    let shortcut = Rc::clone(&panel);
    if let Err(error) = register_shortcut(Box::new(move || shortcut.open())) {
        looks::log(&format!("the notes feed shortcut is off: {error}"));
    }
}

/// Gives `panel` the button's place, its moves and its look.
fn attach(button: &FloatingButton, panel: &Rc<FeedPanel>) {
    panel.set_button(button.glass_frame());
    // The satellite takes the colors and the tempo of the button.
    let satellite = Rc::clone(panel);
    button.set_on_look(Box::new(move |look| {
        satellite.set_satellite_look(activity::satellite_look(&look));
    }));
    let moved = Rc::clone(panel);
    button.set_on_move(Box::new(move |frame| moved.button_moved(frame)));
    // The figure throbs as it sheds each pulse of the satellite.
    let throb = button.throb_hook();
    panel.set_on_shed(Box::new(move |shed| throb(activity::throb(shed))));
}

/// The orb's middle, from the middle of the glass circle of `button`.
fn orb_offset(button: &FloatingButton, panel: &FeedPanel) -> (f64, f64) {
    let (orb, glass) = (panel.orb_frame(), button.glass_frame());
    (
        orb.origin.x + orb.size.width / 2.0 - glass.origin.x - glass.size.width / 2.0,
        orb.origin.y + orb.size.height / 2.0 - glass.origin.y - glass.size.height / 2.0,
    )
}

/// Moves a real button window by code, and checks that the satellite
/// follows it in the same call: parked while the user listens, and
/// circling under the pointer. It also moves to each other screen.
///
/// # Errors
///
/// Gives the first check that fails.
pub(crate) fn follow_check(seen: bool) -> Result<Vec<String>, String> {
    use notes_feed_contract::Happening;

    let mtm = main_thread()?;
    let button = FloatingButton::new(
        mtm,
        Box::new(crate::PreviewLooks::new(
            button_look_contract::LookKey([1, 2, 3, 4]),
            0,
        )),
    );
    if !seen {
        button.hide_from_user();
    }
    button.show();
    let panel = Rc::new(FeedPanel::new(
        mtm,
        FeedParts {
            store: Box::new(notes_feed_adapters::sample::SampleStore::with_notes(
                now_ms(),
            )),
            taker_on: Box::new(|| true),
            remember_size: false,
            speaker: None,
        },
    ));
    panel.set_invisible();
    attach(&button, &panel);
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0;
    let mut lines = Vec::new();
    let _held = panel.tell(&Happening::ListeningStarted);
    if !panel.satellite_shows() {
        return Err("listening shows no satellite".to_owned());
    }
    let parked = orb_offset(&button, &panel);
    button.move_by(-160.0, 90.0);
    let after = orb_offset(&button, &panel);
    if !near(parked, after) {
        return Err(format!(
            "the parked orb stayed behind: {parked:?} then {after:?}"
        ));
    }
    lines.push(format!(
        "the parked satellite follows a move: offset {after:.0?}"
    ));
    let _done = panel.tell(&Happening::ListeningStopped);
    panel.button_hover(true, button.glass_frame());
    let circling = orb_offset(&button, &panel);
    button.move_by(120.0, -210.0);
    let moved = orb_offset(&button, &panel);
    if !panel.is_orbiting() || !near(circling, moved) {
        return Err(format!(
            "the circling orb stayed behind: {circling:?} then {moved:?}"
        ));
    }
    lines.push("the circling satellite follows a move and keeps circling".to_owned());
    let mut screen = 1;
    while button.move_to_screen(screen) {
        let (dx, dy) = orb_offset(&button, &panel);
        let glass = button.glass_frame();
        // The orb is on its orbit around the button, not left behind.
        let orbit = notes_feed::Orbit::around(notes_feed::Rect::new(
            glass.origin.x,
            glass.origin.y,
            glass.size.width,
            glass.size.height,
        ));
        if dx.hypot(dy) > orbit.radius + 1.0 {
            return Err(format!(
                "the orb stayed behind on screen {screen}: {dx:.0} {dy:.0}"
            ));
        }
        lines.push(format!("the satellite follows to screen {screen}"));
        screen += 1;
    }
    if screen == 1 {
        lines.push("one screen only: no move to a second screen".to_owned());
    }
    panel.collapse();
    Ok(lines)
}

/// A short name of `cue` for the dev log.
const fn cue_name(cue: &notes_feed::Cue) -> &'static str {
    match cue {
        notes_feed::Cue::Ripple => "ripple",
        notes_feed::Cue::Spark => "spark",
        notes_feed::Cue::Bloom { .. } => "bloom",
        notes_feed::Cue::Settle => "settle",
    }
}
