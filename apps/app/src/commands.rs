//! The voice commands: «покажи погоду» and «стоп». The app runs these two and
//! nothing else, and only from the user's own microphone (`input:*` channels).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::features::GatedListener;
use button_look_adapters::appkit::TextMenu;
use features_contract::Features;
use speech_out_contract::{Speaker, SpeechError, SpeechHandler};
use transcript_journal_adapters::SqliteJournal;
use transcript_journal_contract::{Cursor, Journal};
use voice_commands::{Commander, Ears, Ports};
use voice_commands_adapters::{ChromeBrowser, FileSettings, OpenMeteo, SqliteAudit, Worker};
use voice_commands_contract::{AuditEntry, Browser, CommandError, Listener, Memo};
use voice_notes::ValidatedNotes;
use voice_notes_adapters::SqliteNotes;
use voice_notes_contract::{Author, Content, Kind, NewNote, Notes, Patch, Status};

/// The voice commands and their menu item.
pub(crate) struct Commands {
    /// Gives the words of each channel to the commands.
    pub(crate) listener: Arc<dyn Listener>,
    /// The item «Город для погоды».
    pub(crate) city_menu: TextMenu,
}

/// How many of the newest turns the note looks through for the request.
const LOOKBACK: i64 = 40;

/// Writes a task note for each weather request: done if the app spoke, else archived.
struct TaskNotes {
    notes: Arc<dyn Notes>,
    journal: Arc<dyn Journal>,
}

impl TaskNotes {
    fn seq_of(&self, entry: &AuditEntry) -> Option<i64> {
        let latest = self.journal.latest().ok()?;
        let from = Cursor(latest.0.saturating_sub(LOOKBACK));
        let turns = self
            .journal
            .read_since(from, usize::try_from(LOOKBACK).ok()?)
            .ok()?;
        turns
            .iter()
            .rev()
            .find(|t| (&t.channel, &t.text) == (&entry.channel, &entry.heard))
            .map(|t| t.seq)
    }
}

impl Memo for TaskNotes {
    fn note(&self, entry: &AuditEntry) {
        let Some(seq) = self.seq_of(entry) else {
            return;
        };
        let russian = entry
            .heard
            .chars()
            .any(|c| ('а'..='я').contains(&c.to_ascii_lowercase()) || c == 'ё');
        let place = if entry.argument.is_empty() {
            "по умолчанию"
        } else {
            &entry.argument
        };
        let (title, summary) = if russian {
            (
                format!("Показать погоду: {place}"),
                format!("Просьба показать погоду. Итог: {}.", entry.result),
            )
        } else {
            (
                format!("Show the weather: {place}"),
                format!("A request to show the weather. Result: {}.", entry.result),
            )
        };
        let author = Author::Agent {
            agent: "voice-commands".to_owned(),
            model: None,
        };
        let note = NewNote {
            content: Content {
                kind: Kind::Task,
                title,
                summary,
                body: format!("«{}»: {}.", entry.heard, entry.result),
                language: if russian { "ru" } else { "en" }.to_owned(),
                entities: Vec::new(),
                tags: vec!["voice-command".to_owned()],
                when: None,
                importance: 1,
                confidence: 1.0,
            },
            from_seq: seq,
            to_seq: seq,
            links: Vec::new(),
            author: author.clone(),
            source: None,
        };
        let written = match self.notes.write(note, entry.at_ms) {
            Ok(written) => written,
            Err(error) => {
                crate::looks::log(&format!("command note: {error:?}"));
                return;
            }
        };
        let status = if entry.result == "spoken" {
            Status::Done
        } else {
            Status::Archived
        };
        let patch = Patch {
            status: Some(status),
            ..Patch::default()
        };
        if let Err(error) = self
            .notes
            .update(&written.id, patch, None, author, entry.at_ms)
        {
            crate::looks::log(&format!("command note status: {error:?}"));
        }
    }
}

/// The browser of the dev app. In a test copy, or with the file
/// `dev-no-browser` in the data folder, it only logs the address, so a test
/// does not open Chrome on the user's screen.
struct DevBrowser {
    marker: PathBuf,
}

impl Browser for DevBrowser {
    fn open(&self, url: &str) -> Result<(), CommandError> {
        if crate::test_copy::is_test_copy() || self.marker.exists() {
            crate::voice_log::trace(&format!("browser would open {url}"));
            return Ok(());
        }
        ChromeBrowser.open(url)
    }
}

/// The speaker of the dev app: it logs what it says and each stop, in `voice.log`.
struct LoggedSpeaker(Arc<dyn Speaker>);

/// The speaker with its log, for the dev app.
pub(crate) fn logged(real: Arc<dyn Speaker>) -> Arc<dyn Speaker> {
    Arc::new(LoggedSpeaker(real))
}

impl Speaker for LoggedSpeaker {
    fn speak(&self, text: &str, language: &str, events: SpeechHandler) -> Result<(), SpeechError> {
        crate::voice_log::trace(&format!("speaker says ({language}): {text}"));
        self.0.speak(
            text,
            language,
            Box::new(move |event| {
                crate::voice_log::trace(&format!("speaker event {event:?}"));
                events(event);
            }),
        )
    }

    fn stop(&self) {
        crate::voice_log::trace("speaker stop");
        self.0.stop();
    }

    fn available(&self) -> bool {
        self.0.available()
    }
}

/// The commands for the app `app_id`. Without them the button still works, so a failure only logs.
pub(crate) fn for_app(
    app_id: &str,
    speaker: Option<Arc<dyn Speaker>>,
    features: &Arc<dyn Features>,
) -> Option<Commands> {
    let built = crate::voice::Locations::bundle(app_id).and_then(|places| {
        let file = places.data_dir.join("transcripts.sqlite");
        std::fs::create_dir_all(&places.data_dir).map_err(|e| e.to_string())?;
        let journal: Arc<dyn Journal> =
            Arc::new(SqliteJournal::open(&file).map_err(|e| e.to_string())?);
        let store: Arc<dyn Notes> = Arc::new(SqliteNotes::open(&file).map_err(|e| e.to_string())?);
        let notes: Arc<dyn Notes> = Arc::new(ValidatedNotes::new(store, Arc::clone(&journal)));
        open(&places.data_dir, notes, journal, speaker).map(|mut commands| {
            // The commands hear nothing until the user turns them on.
            commands.listener = GatedListener::wrap(commands.listener, features);
            commands
        })
    });
    match built {
        Ok(commands) => Some(commands),
        Err(error) => {
            crate::looks::log(&format!("voice commands are off: {error}"));
            None
        }
    }
}

/// Builds the commands on the data folder. `speaker` is `None` without a voice: the commands then only show.
///
/// # Errors
///
/// Returns a text if the journal file cannot open.
pub(crate) fn open(
    data_dir: &Path,
    notes: Arc<dyn Notes>,
    journal: Arc<dyn Journal>,
    speaker: Option<Arc<dyn Speaker>>,
) -> Result<Commands, String> {
    let audit = SqliteAudit::open(data_dir.join("transcripts.sqlite"))?;
    let settings = FileSettings::new(data_dir.join("weather-city"));
    let speaker: Option<Arc<dyn Speaker>> = match speaker {
        Some(real) if crate::voice_log::is_dev(data_dir) => Some(Arc::new(LoggedSpeaker(real))),
        other => other,
    };
    let commander = Arc::new(Commander::new(Ports {
        speaker,
        weather: Arc::new(OpenMeteo),
        browser: if crate::voice_log::is_dev(data_dir) {
            Arc::new(DevBrowser {
                marker: data_dir.join("dev-no-browser"),
            })
        } else {
            Arc::new(ChromeBrowser)
        },
        settings: Arc::new(settings.clone()),
        audit: Arc::new(audit),
        memo: Arc::new(TaskNotes { notes, journal }),
        // No screen helper yet: the page stays as the browser shows it.
        pilot: None,
    }));
    let worker = Worker::start(Arc::clone(&commander));
    let listener: Arc<dyn Listener> = Arc::new(Ears::new(
        commander,
        Box::new(move |job| worker.submit(job)),
    ));
    let (read, write) = (settings.clone(), settings);
    let city_menu = TextMenu {
        title: "Город для погоды…".to_owned(),
        prompt: "Город для «покажи погоду», если вы его не назвали:".to_owned(),
        save_title: "Сохранить".to_owned(),
        cancel_title: "Отмена".to_owned(),
        current: Box::new(move || {
            voice_commands_contract::Settings::city(&read).unwrap_or_default()
        }),
        save: Box::new(move |city| {
            if let Err(error) = write.set_city(&city) {
                crate::looks::log(&format!("city: {error}"));
            }
        }),
    };
    Ok(Commands {
        listener,
        city_menu,
    })
}
