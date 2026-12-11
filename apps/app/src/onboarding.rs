//! The offer of a better voice, once, after the first launch.
//!
//! The app speaks with the best voice of macOS from the start. The registry
//! marks a model with `offer = true`: the app asks if the user wants it. If
//! the user says yes, the download runs in the background, with its progress
//! in the menu «Голос озвучки», and the voice becomes the chosen one when it
//! is ready. Nothing downloads without the answer. The answer goes to the
//! file `voice-offer` of the data folder, so the question never comes back.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use button_look_adapters::appkit::{Alert, FloatingButton};
use model_registry_contract::{Entry, InstallState};
use speech_out::Choice;
use speech_out_adapters::EngineSwitch;

use crate::speech::{Downloaded, Downloads};

/// The file with the answer. A first launch has no such file.
const FILE: &str = "voice-offer";

/// What the user is told after «Не сейчас».
const LATER: &str = "Голос можно выбрать в меню «Голос озвучки».";

/// Seconds after the start before the alert shows, so the button comes first.
const DELAY: f64 = 4.0;

/// How often the app asks about the download, in seconds.
const POLL: Duration = Duration::from_secs(2);

/// The model to offer: the first `offer` entry whose files are not on this Mac
/// and whose worker is in this app.
fn offered(downloads: &Downloads) -> Option<&Downloaded> {
    downloads.engines.iter().find(|engine| {
        engine.entry.offer && downloads.store.state(&engine.entry.id) == InstallState::Absent
    })
}

/// The first voice of `entry`: its title, and the choice that picks it.
fn first_voice(entry: &Entry) -> Option<(String, Choice)> {
    let variant = entry.variants.first()?;
    Some((
        variant.title.clone(),
        Choice::Extra {
            engine: entry.engine.clone(),
            voice: variant.id.clone(),
        },
    ))
}

/// The question. The size, the license and the notice come from the registry.
fn question(entry: &Entry, voice: &str) -> String {
    format!(
        "Улучшить голос озвучки? Можно скачать голос «{voice}» ({}). {} Лицензия: {}.",
        entry.title, entry.notice, entry.license
    )
}

/// Write the answer, so the question never comes back.
fn record(data_dir: &Path, answer: &str) {
    if let Err(error) = std::fs::write(data_dir.join(FILE), answer) {
        crate::looks::log(&format!("voice offer: {error}"));
    }
}

/// Offer the better voice, if this is the first launch. It shows the alert
/// a few seconds later. A test copy never asks.
pub(crate) fn schedule(
    button: &FloatingButton,
    data_dir: Option<&PathBuf>,
    models: Option<&(Arc<EngineSwitch>, Downloads)>,
) {
    let (Some(data_dir), Some((switch, downloads))) = (data_dir, models) else {
        return;
    };
    if crate::test_copy::is_test_copy() || data_dir.join(FILE).exists() {
        return;
    }
    let Some(engine) = offered(downloads) else {
        return;
    };
    let Some((voice, choice)) = first_voice(&engine.entry) else {
        return;
    };
    let language = engine.entry.languages.first().cloned().unwrap_or_default();
    let (id, text) = (engine.entry.id.clone(), question(&engine.entry, &voice));
    let (dir, downloads, switch) = (data_dir.clone(), downloads.clone(), Arc::clone(switch));
    button.alert_later(
        DELAY,
        Alert {
            text,
            buttons: vec!["Скачать".to_owned(), "Не сейчас".to_owned()],
            answered: Box::new(move |chosen| {
                if chosen == 0 {
                    accept(&dir, &downloads, &switch, &id, &language, choice);
                    return None;
                }
                record(&dir, "declined");
                Some(Alert {
                    text: LATER.to_owned(),
                    buttons: vec!["Понятно".to_owned()],
                    answered: Box::new(|_| None),
                })
            }),
        },
    );
}

/// Start the download and watch it. When the files are ready, the voice
/// becomes the chosen one for its language, unless the user picked another.
fn accept(
    dir: &Path,
    downloads: &Downloads,
    switch: &Arc<EngineSwitch>,
    id: &str,
    language: &str,
    choice: Choice,
) {
    record(dir, "accepted");
    if let Err(error) = downloads.store.install(id) {
        crate::looks::log(&format!("voice offer: {error}"));
        record(dir, "failed");
        return;
    }
    let watch = Watch {
        dir: dir.to_path_buf(),
        store: Arc::clone(&downloads.store),
        switch: Arc::clone(switch),
        id: id.to_owned(),
        language: language.to_owned(),
        choice,
    };
    let started = thread::Builder::new()
        .name("voice-offer".to_owned())
        .spawn(move || watch.run());
    if let Err(error) = started {
        crate::looks::log(&format!("voice offer: {error}"));
    }
}

/// What the thread that waits for the download holds.
struct Watch {
    dir: PathBuf,
    store: Arc<dyn model_registry_contract::ModelStore>,
    switch: Arc<EngineSwitch>,
    id: String,
    language: String,
    choice: Choice,
}

impl Watch {
    fn run(&self) {
        loop {
            thread::sleep(POLL);
            match self.store.state(&self.id) {
                InstallState::Downloading { .. } | InstallState::Unpacking => {}
                InstallState::Ready => {
                    self.select();
                    return;
                }
                InstallState::Failed(reason) => {
                    crate::looks::log(&format!("voice offer failed: {reason}"));
                    record(&self.dir, "failed");
                    return;
                }
                // The user cancelled in the menu.
                InstallState::Absent => {
                    record(&self.dir, "declined");
                    return;
                }
            }
        }
    }

    fn select(&self) {
        let prefs = self.switch.preferences();
        // A voice that the user picked meanwhile stays.
        if prefs.choice_for(&self.language) != Choice::Auto {
            record(&self.dir, "ready");
            return;
        }
        let chosen = prefs.with_choice(&self.language, self.choice.clone());
        match self.switch.set_preferences(&chosen) {
            Ok(()) => record(&self.dir, "selected"),
            Err(error) => crate::looks::log(&format!("voice offer: {error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> Entry {
        Entry {
            id: "silero".to_owned(),
            engine: "silero".to_owned(),
            kind: model_registry_contract::Kind::Tts,
            title: "Silero".to_owned(),
            languages: vec!["ru".to_owned()],
            license: "CC BY-NC-SA 4.0".to_owned(),
            notice: "Это 1,1 ГБ.".to_owned(),
            default: false,
            offer: true,
            backend: model_registry_contract::Backend::Python,
            python: None,
            source: model_registry_contract::Source::None,
            finish: Vec::new(),
            variants: vec![model_registry_contract::Variant {
                id: "kseniya".to_owned(),
                title: "Ксения".to_owned(),
                language: String::new(),
            }],
        }
    }

    #[test]
    fn the_question_names_the_voice_the_notice_and_the_license() {
        let text = question(&entry(), "Ксения");
        assert!(text.contains("«Ксения»") && text.contains("Silero"));
        assert!(text.contains("1,1 ГБ") && text.contains("CC BY-NC-SA 4.0"));
        assert!(!text.contains("Настройки"), "no word of System Settings");
    }

    #[test]
    fn the_first_voice_of_an_entry_is_the_one_that_it_offers() {
        let (title, choice) = first_voice(&entry()).unwrap();
        assert_eq!(title, "Ксения");
        assert_eq!(
            choice,
            Choice::Extra {
                engine: "silero".to_owned(),
                voice: "kseniya".to_owned()
            }
        );
    }

    #[test]
    fn the_answer_is_kept_in_a_file_so_the_question_does_not_come_back() {
        let dir = tempfile::tempdir().unwrap();
        record(dir.path(), "declined");
        assert_eq!(
            std::fs::read_to_string(dir.path().join(FILE)).unwrap(),
            "declined"
        );
    }
}
