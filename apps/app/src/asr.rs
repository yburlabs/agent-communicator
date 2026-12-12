//! The speech recognizer of the app: which model hears the channels.
//!
//! The catalog lists each recognizer as an entry of the kind `asr`. A
//! [`Runner`] says which worker program runs the engine of an entry. A new
//! recognizer is a catalog entry, a `Runner` and a worker. tinyasr is bundled
//! and is the default, so transcription works on the first launch.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use button_look_adapters::appkit::{ChoiceConfirm, ChoiceEntry, ChoiceMenu};
use dictation_adapters::ProcessRecognizer;
use dictation_contract::{DictationError, EngineInfo, RecognitionSession, Recognizer};
use model_registry_contract::{Backend, Entry, InstallState, Kind, ModelStore, Source};

/// How the app runs one engine of the kind `asr`.
struct Runner {
    engine: &'static str,
    /// The program in `Contents/MacOS` that hears the audio.
    worker: &'static str,
    /// The entry of the speech detector that the engine needs next to its model.
    vad: &'static str,
}

const RUNNERS: [Runner; 1] = [Runner {
    engine: "tinyasr",
    worker: "asr-worker",
    vad: "silero-vad",
}];

/// The file that keeps the id of the chosen entry.
const FILE: &str = "asr-model";

/// The recognizers that the user can pick, and the one that hears now.
pub(crate) struct Asr {
    store: Arc<dyn ModelStore>,
    /// The folder with the worker programs.
    macos: PathBuf,
    file: PathBuf,
    /// The id of the entry that a switch loads now.
    switching: Mutex<Option<String>>,
}

impl Asr {
    pub(crate) fn new(store: Arc<dyn ModelStore>, macos: &Path, data_dir: &Path) -> Self {
        Self {
            store,
            macos: macos.to_path_buf(),
            file: data_dir.join(FILE),
            switching: Mutex::new(None),
        }
    }

    fn runner(entry: &Entry) -> Option<&'static Runner> {
        RUNNERS.iter().find(|runner| runner.engine == entry.engine)
    }

    /// The entries with a worker in this app.
    fn entries(&self) -> Vec<Entry> {
        self.store
            .entries()
            .into_iter()
            .filter(|entry| entry.kind == Kind::Asr && Self::runner(entry).is_some())
            .collect()
    }

    /// The chosen entry if it is ready, else the default one.
    pub(crate) fn current(&self) -> Option<Entry> {
        let entries = self.entries();
        let chosen = std::fs::read_to_string(&self.file).unwrap_or_default();
        let ready = |entry: &&Entry| self.store.state(&entry.id) == InstallState::Ready;
        entries
            .iter()
            .filter(ready)
            .find(|entry| entry.id == chosen.trim())
            .or_else(|| entries.iter().filter(ready).find(|entry| entry.default))
            .or_else(|| entries.iter().find(ready))
            .cloned()
    }

    /// The path of the first file of `entry`.
    fn file_of(&self, entry: &Entry) -> Option<PathBuf> {
        let folder = self.store.folder(&entry.id)?;
        let Source::Files(files) = &entry.source else {
            return None;
        };
        let path = files.first()?.path.as_str();
        // A bundled file sits flat in the folder of the bundle.
        Some(if entry.backend == Backend::Bundled {
            folder.join(Path::new(path).file_name()?)
        } else {
            folder.join(path)
        })
    }

    /// A recognizer for the chosen entry. Each new session of a channel asks
    /// for one, so a switch reaches the channels that open after it.
    pub(crate) fn recognizer(&self) -> Result<Box<dyn Recognizer>, String> {
        let entry = self.current().ok_or("no recognizer is ready")?;
        let runner = Self::runner(&entry).ok_or("no worker")?;
        let vad = self
            .store
            .entry(runner.vad)
            .and_then(|vad| self.file_of(&vad))
            .ok_or("no speech detector")?;
        let model = self.file_of(&entry).ok_or("no model file")?;
        let model_name = entry
            .id
            .strip_prefix(&format!("{}-", entry.engine))
            .unwrap_or(&entry.id)
            .to_owned();
        let info = EngineInfo {
            engine: entry.engine,
            model: model_name,
            model_sha256: String::new(),
        };
        Ok(Box::new(ProcessRecognizer::new(
            self.macos.join(runner.worker),
            model,
            vad,
            info,
        )))
    }

    /// What each new session of a channel asks for: the chosen recognizer, or
    /// one that fails to start and says why, so the channel tries again later.
    pub(crate) fn factory(self: &Arc<Self>) -> Box<dyn Fn() -> Box<dyn Recognizer> + Send + Sync> {
        let asr = Arc::clone(self);
        Box::new(move || {
            asr.recognizer()
                .unwrap_or_else(|reason| Box::new(Missing(reason)))
        })
    }

    fn switching(&self) -> Option<String> {
        self.switching
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_switching(&self, id: Option<String>) {
        *self
            .switching
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = id;
    }

    /// Choose `id`, and run `restart` to move the channels to it. The line is
    /// gray until `restart` returns. It does nothing for a model that is not ready.
    pub(crate) fn choose(&self, id: &str, restart: &dyn Fn()) {
        let ready = self
            .entries()
            .iter()
            .any(|entry| entry.id == id && self.store.state(id) == InstallState::Ready);
        if !ready || self.current().is_some_and(|entry| entry.id == id) {
            return;
        }
        if let Err(error) = std::fs::write(&self.file, id) {
            crate::looks::log(&format!("asr choice: {error}"));
            return;
        }
        self.set_switching(Some(id.to_owned()));
        restart();
        self.set_switching(None);
    }

    /// The lines of the menu now.
    fn lines(&self) -> Vec<ChoiceEntry> {
        let (current, loading) = (self.current().map(|entry| entry.id), self.switching());
        let mut lines = vec![ChoiceEntry::Heading("Модель распознавания".to_owned())];
        for entry in self.entries() {
            let (id, title) = (&entry.id, entry.title.as_str());
            let item =
                |action: &str, text: String, checked: bool, enabled: bool| ChoiceEntry::Item {
                    id: format!("asr:{action}:{id}"),
                    title: text,
                    checked,
                    enabled,
                };
            lines.push(match self.store.state(id) {
                InstallState::Ready if loading.as_ref() == Some(id) => {
                    item("use", format!("{title} (готовится…)"), true, false)
                }
                InstallState::Ready => {
                    item("use", title.to_owned(), current.as_ref() == Some(id), true)
                }
                InstallState::Absent => item(
                    "get",
                    format!("Скачать {title} ({} МБ)…", entry.size().div_ceil(1_000_000)),
                    false,
                    true,
                ),
                InstallState::Downloading { done, total } => item(
                    "cancel",
                    format!(
                        "{title}: загрузка {} %. Отменить",
                        done.saturating_mul(100) / total.max(1)
                    ),
                    false,
                    true,
                ),
                InstallState::Unpacking => item(
                    "wait",
                    format!("{title}: проверка и распаковка…"),
                    false,
                    false,
                ),
                InstallState::Failed(reason) => item(
                    "get",
                    format!("{title}: не скачалось ({reason}). Повторить"),
                    false,
                    true,
                ),
            });
        }
        lines
    }

    /// The alert before a download: the size and the license.
    fn confirm(&self, id: &str) -> Option<ChoiceConfirm> {
        let entry = self.store.entry(id.strip_prefix("asr:get:")?)?;
        Some(ChoiceConfirm {
            text: format!(
                "Скачать модель распознавания {}? Она весит {} МБ. {} Лицензия: {}.",
                entry.title,
                entry.size().div_ceil(1_000_000),
                entry.notice,
                entry.license
            ),
            agree: "Скачать".to_owned(),
            cancel: "Отмена".to_owned(),
        })
    }

    fn run(self: &Arc<Self>, id: &str, restart: &Arc<dyn Fn() + Send + Sync>) {
        let Some((action, model)) = id.strip_prefix("asr:").and_then(|r| r.split_once(':')) else {
            return;
        };
        match action {
            "get" => {
                if let Err(error) = self.store.install(model) {
                    crate::looks::log(&format!("asr {model}: {error}"));
                }
            }
            "cancel" => self.store.cancel(model),
            "use" => {
                // Loading takes seconds, so the menu does not wait for it.
                let (this, restart, model) =
                    (Arc::clone(self), Arc::clone(restart), model.to_owned());
                let started = std::thread::Builder::new()
                    .name("asr-switch".to_owned())
                    .spawn(move || this.choose(&model, &*restart));
                if let Err(error) = started {
                    crate::looks::log(&format!("asr switch: {error}"));
                }
            }
            _ => {}
        }
    }
}

/// A recognizer that cannot start: no model is ready.
struct Missing(String);

impl Recognizer for Missing {
    fn info(&self) -> EngineInfo {
        EngineInfo {
            engine: "none".to_owned(),
            model: String::new(),
            model_sha256: String::new(),
        }
    }

    fn start_session(&mut self) -> Result<Box<dyn RecognitionSession>, DictationError> {
        Err(DictationError::Unavailable(self.0.clone()))
    }
}

/// The submenu «Модель распознавания». `restart` moves the channels to the new
/// model: the recording goes on.
pub(crate) fn menu(asr: &Arc<Asr>, restart: Arc<dyn Fn() + Send + Sync>) -> ChoiceMenu {
    let (shown, asked, run) = (Arc::clone(asr), Arc::clone(asr), Arc::clone(asr));
    ChoiceMenu {
        title: "Модель распознавания".to_owned(),
        entries: Box::new(move || shown.lines()),
        confirm: Box::new(move |id| asked.confirm(id)),
        choose: Box::new(move |id| run.run(id, &restart)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two recognizers: `a` is bundled and ready, `b` is a download.
    struct Store {
        b: Mutex<InstallState>,
        folder: PathBuf,
    }

    fn entry(id: &str, backend: Backend, default: bool) -> Entry {
        Entry {
            id: id.to_owned(),
            engine: "tinyasr".to_owned(),
            kind: Kind::Asr,
            title: id.to_uppercase(),
            languages: vec!["ru".to_owned()],
            license: "MIT".to_owned(),
            notice: String::new(),
            default,
            backend,
            python: None,
            source: Source::Files(vec![model_registry_contract::RemoteFile {
                unpack: model_registry_contract::Unpack::Keep,
                path: "m.bin".to_owned(),
                url: "https://example.com/m".to_owned(),
                sha256: "0".repeat(64),
                size: 5_000_000,
                variant: String::new(),
                role: String::new(),
            }]),
            finish: Vec::new(),
            variants: Vec::new(),
        }
    }

    impl ModelStore for Store {
        fn entries(&self) -> Vec<Entry> {
            vec![
                entry("tinyasr-a", Backend::Bundled, true),
                entry("tinyasr-b", Backend::Download, false),
            ]
        }

        fn state(&self, id: &str) -> InstallState {
            if id == "tinyasr-b" {
                self.b.lock().unwrap().clone()
            } else {
                InstallState::Ready
            }
        }

        fn install(&self, _: &str) -> Result<(), String> {
            Ok(())
        }

        fn cancel(&self, _: &str) {}

        fn remove(&self, _: &str) -> Result<(), String> {
            Ok(())
        }

        fn folder(&self, _: &str) -> Option<PathBuf> {
            Some(self.folder.clone())
        }
    }

    fn asr(state: InstallState) -> (Arc<Asr>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            b: Mutex::new(state),
            folder: dir.path().to_path_buf(),
        };
        (
            Arc::new(Asr::new(Arc::new(store), dir.path(), dir.path())),
            dir,
        )
    }

    #[test]
    fn the_bundled_recognizer_is_the_default() {
        let (asr, _dir) = asr(InstallState::Absent);
        assert_eq!(asr.current().unwrap().id, "tinyasr-a");
        assert!(
            asr.recognizer().is_err(),
            "no speech detector in this store"
        );
    }

    #[test]
    fn a_model_that_is_not_ready_is_not_chosen_and_the_menu_offers_its_download() {
        let (asr, _dir) = asr(InstallState::Absent);
        asr.choose("tinyasr-b", &|| panic!("no restart for a missing model"));
        assert_eq!(asr.current().unwrap().id, "tinyasr-a");
        let ids: Vec<String> = asr
            .lines()
            .into_iter()
            .filter_map(|line| match line {
                ChoiceEntry::Item { id, .. } => Some(id),
                ChoiceEntry::Heading(_) | ChoiceEntry::Separator => None,
            })
            .collect();
        assert_eq!(ids, ["asr:use:tinyasr-a", "asr:get:tinyasr-b"]);
        let alert = asr.confirm("asr:get:tinyasr-b").unwrap();
        assert!(alert.text.contains("5 МБ") && alert.text.contains("MIT"));
    }

    #[test]
    fn a_switch_restarts_the_channels_and_the_line_is_gray_meanwhile() {
        let (asr, _dir) = asr(InstallState::Ready);
        let seen = Mutex::new(Vec::new());
        asr.choose("tinyasr-b", &|| {
            seen.lock().unwrap().push(asr.lines());
        });
        assert_eq!(asr.current().unwrap().id, "tinyasr-b");
        let during = seen.lock().unwrap().pop().unwrap();
        assert!(during.iter().any(|line| matches!(
            line,
            ChoiceEntry::Item { id, enabled: false, .. } if id == "asr:use:tinyasr-b"
        )));
        assert!(asr.lines().iter().any(|line| matches!(
            line,
            ChoiceEntry::Item { id, checked: true, enabled: true, .. } if id == "asr:use:tinyasr-b"
        )));
        // The same model again does nothing.
        asr.choose("tinyasr-b", &|| panic!("no restart for the same model"));
    }
}
