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
    panel.set_button(button.glass_frame());
    // The moon in the satellite follows the figure of the button.
    let moon = Rc::clone(&panel);
    button.set_on_look(Box::new(move |look| {
        moon.set_moon(activity::moon_figure(&look));
    }));
    let moved = Rc::clone(&panel);
    button.set_on_move(Box::new(move |frame| moved.button_moved(frame)));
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
    let shortcut = Rc::clone(&panel);
    if let Err(error) = register_shortcut(Box::new(move || shortcut.open())) {
        looks::log(&format!("the notes feed shortcut is off: {error}"));
    }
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
