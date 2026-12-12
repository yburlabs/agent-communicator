//! The voice command «стоп». The app runs this one and nothing else, and only
//! from the user's own microphone (`input:*` channels).

use std::path::Path;
use std::sync::Arc;

use crate::features::GatedListener;
use features_contract::Features;
use speech_out_contract::{Speaker, SpeechError, SpeechHandler};
use voice_commands::{Commander, Ports};
use voice_commands_adapters::SqliteAudit;
use voice_commands_contract::Listener;

/// The voice commands.
pub(crate) struct Commands {
    /// Gives the words of each channel to the commands.
    pub(crate) listener: Arc<dyn Listener>,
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
        std::fs::create_dir_all(&places.data_dir).map_err(|e| e.to_string())?;
        open(&places.data_dir, speaker).map(|mut commands| {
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

/// Builds the commands on the data folder. `speaker` is `None` without a voice.
///
/// # Errors
///
/// Returns a text if the journal file cannot open.
pub(crate) fn open(data_dir: &Path, speaker: Option<Arc<dyn Speaker>>) -> Result<Commands, String> {
    let audit = SqliteAudit::open(data_dir.join("transcripts.sqlite"))?;
    let speaker: Option<Arc<dyn Speaker>> = match speaker {
        Some(real) if crate::voice_log::is_dev(data_dir) => Some(Arc::new(LoggedSpeaker(real))),
        other => other,
    };
    let commander = Arc::new(Commander::new(Ports {
        speaker,
        audit: Arc::new(audit),
    }));
    Ok(Commands {
        listener: commander,
    })
}
