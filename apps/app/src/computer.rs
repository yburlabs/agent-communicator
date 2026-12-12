//! Computer control: the menu «Управление компьютером» and Dexter. The feature
//! `ComputerControl` is off until the user turns it on.
//!
//! Dexter is a model that decides where to click. No command uses it now, so
//! the menu only installs, loads and removes it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use button_look_adapters::appkit::{ChoiceConfirm, ChoiceEntry, ChoiceMenu};
use features_contract::{Feature, Features};
use model_registry_contract::{InstallState, ModelStore};
use voice_commands_adapters::{Dexter, Launch};

/// The id of Dexter in `models.toml`.
const DEXTER: &str = "dexter-1-0-8b";

/// Why the line «Claude Code» is gray. Claude Code has no way to run this in
/// the background: its computer use is interactive and holds one browser tab.
const CLAUDE_CODE_WHY: &str = "Claude Code не умеет работать в фоне и только с одной вкладкой";

const fn megabytes(bytes: u64) -> u64 {
    bytes.div_ceil(1_000_000)
}

/// The lines of the submenu, for the state of Dexter and the switch.
fn entries(state: &InstallState, on: bool, size: u64) -> Vec<ChoiceEntry> {
    let dexter = match state {
        InstallState::Absent => format!("Dexter: установить ({} МБ)", megabytes(size)),
        InstallState::Downloading { done, total } => format!(
            "Dexter: скачивается, {} %",
            done.saturating_mul(100).checked_div(*total).unwrap_or(0)
        ),
        InstallState::Unpacking => "Dexter: распаковывается…".to_owned(),
        InstallState::Ready => "Dexter".to_owned(),
        InstallState::Failed(_) => "Dexter: не удалось, повторить".to_owned(),
    };
    let busy = matches!(
        state,
        InstallState::Downloading { .. } | InstallState::Unpacking
    );
    let mut lines = vec![
        ChoiceEntry::Item {
            id: "claude".to_owned(),
            title: "Claude Code".to_owned(),
            checked: false,
            enabled: false,
        },
        ChoiceEntry::Heading(CLAUDE_CODE_WHY.to_owned()),
        ChoiceEntry::Separator,
        ChoiceEntry::Item {
            id: "dexter".to_owned(),
            title: dexter,
            checked: on && *state == InstallState::Ready,
            enabled: !busy,
        },
        ChoiceEntry::Item {
            id: "off".to_owned(),
            title: "Выключено".to_owned(),
            checked: !on,
            enabled: true,
        },
    ];
    if matches!(state, InstallState::Downloading { .. }) {
        lines.push(ChoiceEntry::Separator);
        lines.push(ChoiceEntry::Item {
            id: "cancel".to_owned(),
            title: "Отменить скачивание".to_owned(),
            checked: false,
            enabled: true,
        });
    }
    if *state == InstallState::Ready {
        lines.push(ChoiceEntry::Separator);
        lines.push(ChoiceEntry::Item {
            id: "remove".to_owned(),
            title: "Удалить Dexter".to_owned(),
            checked: false,
            enabled: true,
        });
    }
    lines
}

/// What the app tells before it turns Dexter on. It is the consent: Dexter
/// clicks in a window, so the user must know where and why.
fn confirm(
    id: &str,
    state: &InstallState,
    on: bool,
    store: &dyn ModelStore,
) -> Option<ChoiceConfirm> {
    let entry = store.entry(DEXTER)?;
    match id {
        "dexter" if !on || *state != InstallState::Ready => {
            let download = if *state == InstallState::Ready {
                String::new()
            } else {
                format!(
                    "Скачивание идёт из интернета и весит {} МБ. {} ",
                    megabytes(entry.size()),
                    entry.notice
                )
            };
            Some(ChoiceConfirm {
                text: format!(
                    "Включить Dexter? Это модель, которая решает, куда нажать в окне \
                     браузера. Пока ни одна голосовая команда её не запускает. \
                     {download}Лицензия: {}. \
                     Программе «AgentCommunicator Screen» нужно разрешение «Универсальный \
                     доступ» в Системных настройках.",
                    entry.license
                ),
                agree: if *state == InstallState::Ready {
                    "Включить".to_owned()
                } else {
                    "Скачать и включить".to_owned()
                },
                cancel: "Отмена".to_owned(),
            })
        }
        "remove" => Some(ChoiceConfirm {
            text: format!(
                "Удалить Dexter? Он освободит {} МБ.",
                megabytes(entry.size())
            ),
            agree: "Удалить".to_owned(),
            cancel: "Отмена".to_owned(),
        }),
        _ => None,
    }
}

/// Run a line of the menu. `release` lets go of the worker before its files go.
fn choose(id: &str, features: &dyn Features, store: &dyn ModelStore, release: &dyn Fn()) {
    let result = match id {
        "dexter" => {
            let installed = match store.state(DEXTER) {
                InstallState::Absent | InstallState::Failed(_) => store.install(DEXTER),
                InstallState::Downloading { .. }
                | InstallState::Unpacking
                | InstallState::Ready => Ok(()),
            };
            // The switch goes on at once: Dexter does nothing until it is ready.
            installed.and_then(|()| features.set(Feature::ComputerControl, true))
        }
        "off" => features.set(Feature::ComputerControl, false),
        "cancel" => {
            store.cancel(DEXTER);
            features.set(Feature::ComputerControl, false)
        }
        "remove" => {
            release();
            features
                .set(Feature::ComputerControl, false)
                .and_then(|()| store.remove(DEXTER))
        }
        _ => Ok(()),
    };
    if let Err(error) = result {
        crate::looks::log(&format!("computer control: {error}"));
    }
}

/// The parts of computer control: the menu and the hook that loads the model when the user starts to listen.
pub(crate) struct Computer {
    pub(crate) menu: ChoiceMenu,
    pub(crate) warm: Arc<dyn Fn() + Send + Sync>,
}

/// Builds computer control for the running bundle, if it has what it needs.
pub(crate) fn for_bundle(data_dir: &Path, features: &Arc<dyn Features>) -> Option<Computer> {
    let exe = std::env::current_exe().ok()?;
    let store = crate::speech::model_store(data_dir)?;
    open(exe.parent()?, data_dir, &store, features)
}

/// Builds computer control for the bundle whose programs are in `macos`.
/// It is `None` where the bundle has no helper, no worker script or no catalog entry.
pub(crate) fn open(
    macos: &Path,
    data_dir: &Path,
    store: &Arc<dyn ModelStore>,
    features: &Arc<dyn Features>,
) -> Option<Computer> {
    let contents = macos.parent()?;
    let helper = contents.join("Helpers/AgentCommunicator Screen.app");
    let script = contents.join("Resources/dexter/launch.sh");
    if !helper.is_dir() || !script.is_file() {
        return None;
    }
    let size = store.entry(DEXTER)?.size();
    let frames = data_dir.join("dexter-frames");
    std::fs::create_dir_all(&frames).ok()?;
    let args: Vec<OsString> = vec![
        script.into_os_string(),
        data_dir.join("voices").join(DEXTER).into_os_string(),
        frames.clone().into_os_string(),
    ];
    let dexter = Arc::new(Dexter::new(Launch {
        program: PathBuf::from("/bin/sh"),
        args,
        frames,
    }));
    let menu = menu(store, features, &dexter, size);
    let (gate, warmed) = (Arc::clone(features), Arc::clone(&dexter));
    let ready = Arc::clone(store);
    Some(Computer {
        menu,
        warm: Arc::new(move || {
            if gate.is_on(Feature::ComputerControl) && ready.state(DEXTER) == InstallState::Ready {
                warmed.warm();
            }
        }),
    })
}

fn menu(
    store: &Arc<dyn ModelStore>,
    features: &Arc<dyn Features>,
    dexter: &Arc<Dexter>,
    size: u64,
) -> ChoiceMenu {
    let (shown, shown_on) = (Arc::clone(store), Arc::clone(features));
    let (asked, asked_on) = (Arc::clone(store), Arc::clone(features));
    let (run, run_on, stop) = (Arc::clone(store), Arc::clone(features), Arc::clone(dexter));
    ChoiceMenu {
        title: "Управление компьютером".to_owned(),
        entries: Box::new(move || {
            entries(
                &shown.state(DEXTER),
                shown_on.is_on(Feature::ComputerControl),
                size,
            )
        }),
        confirm: Box::new(move |id| {
            confirm(
                id,
                &asked.state(DEXTER),
                asked_on.is_on(Feature::ComputerControl),
                asked.as_ref(),
            )
        }),
        choose: Box::new(move |id| choose(id, run_on.as_ref(), run.as_ref(), &|| stop.stop())),
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, PoisonError};

    use features::Flags;
    use model_registry_contract::{Backend, Entry, Kind, Source};

    use super::*;

    struct Store {
        state: Mutex<InstallState>,
        calls: Mutex<Vec<&'static str>>,
    }

    impl Store {
        fn new(state: InstallState) -> Self {
            Self {
                state: Mutex::new(state),
                calls: Mutex::default(),
            }
        }

        fn calls(&self) -> Vec<&'static str> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl ModelStore for Store {
        fn entries(&self) -> Vec<Entry> {
            vec![Entry {
                id: DEXTER.to_owned(),
                engine: "dexter".to_owned(),
                kind: Kind::Dexter,
                title: "Dexter".to_owned(),
                languages: vec!["en".to_owned()],
                license: "Apache-2.0".to_owned(),
                notice: "Всё займёт 5,6 ГБ.".to_owned(),
                default: false,
                backend: Backend::Python,
                python: None,
                source: Source::None,
                finish: Vec::new(),
                variants: Vec::new(),
            }]
        }

        fn state(&self, _: &str) -> InstallState {
            self.state.lock().unwrap().clone()
        }

        fn install(&self, _: &str) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push("install");
            Ok(())
        }

        fn cancel(&self, _: &str) {
            self.calls.lock().unwrap().push("cancel");
        }

        fn remove(&self, _: &str) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push("remove");
            Ok(())
        }

        fn folder(&self, _: &str) -> Option<PathBuf> {
            None
        }
    }

    fn ids(lines: &[ChoiceEntry]) -> Vec<(&str, bool, bool)> {
        lines
            .iter()
            .filter_map(|line| match line {
                ChoiceEntry::Item {
                    id,
                    checked,
                    enabled,
                    ..
                } => Some((id.as_str(), *checked, *enabled)),
                ChoiceEntry::Heading(_) | ChoiceEntry::Separator => None,
            })
            .collect()
    }

    #[test]
    fn claude_code_is_gray_with_its_reason() {
        let lines = entries(&InstallState::Absent, false, 5_000_000_000);
        assert_eq!(ids(&lines)[0], ("claude", false, false));
        assert!(lines.contains(&ChoiceEntry::Heading(CLAUDE_CODE_WHY.to_owned())));
    }

    #[test]
    fn off_is_checked_until_dexter_is_ready_and_on() {
        let off = entries(&InstallState::Ready, false, 1);
        assert_eq!(
            &ids(&off)[1..3],
            [("dexter", false, true), ("off", true, true)]
        );
        let on = entries(&InstallState::Ready, true, 1);
        assert_eq!(
            &ids(&on)[1..3],
            [("dexter", true, true), ("off", false, true)]
        );
        let waiting = entries(&InstallState::Absent, true, 1);
        assert!(
            !ids(&waiting)[1].1,
            "no check mark before the files are there"
        );
    }

    #[test]
    fn a_download_shows_progress_and_blocks_a_second_click() {
        let state = InstallState::Downloading {
            done: 50,
            total: 200,
        };
        let lines = entries(&state, true, 1);
        assert_eq!(ids(&lines)[1], ("dexter", false, false));
        assert!(ids(&lines).iter().any(|line| line.0 == "cancel"));
        assert!(
            lines.iter().any(|line| matches!(
                line,
                ChoiceEntry::Item { title, .. } if title.contains("25 %")
            )),
            "{lines:?}"
        );
    }

    #[test]
    fn the_consent_names_the_size_the_license_and_the_permission() {
        let store = Store::new(InstallState::Absent);
        let alert = confirm("dexter", &InstallState::Absent, false, &store).unwrap();
        assert!(alert.text.contains("Apache-2.0"));
        assert!(alert.text.contains("Универсальный доступ"));
        assert!(alert.text.contains("5,6 ГБ"));
        assert_eq!(alert.agree, "Скачать и включить");
        let again = confirm("dexter", &InstallState::Ready, false, &store).unwrap();
        assert_eq!(again.agree, "Включить");
        assert!(!again.text.contains("Скачивание"));
        assert!(confirm("dexter", &InstallState::Ready, true, &store).is_none());
        assert!(confirm("off", &InstallState::Ready, true, &store).is_none());
    }

    #[test]
    fn dexter_installs_on_click_and_the_switch_goes_on() {
        let (store, features) = (Store::new(InstallState::Absent), Flags::default());
        choose("dexter", &features, &store, &|| {});
        assert_eq!(store.calls(), ["install"]);
        assert!(features.is_on(Feature::ComputerControl));
        *store.state.lock().unwrap() = InstallState::Ready;
        features.set(Feature::ComputerControl, false).unwrap();
        choose("dexter", &features, &store, &|| {});
        assert_eq!(store.calls(), ["install"], "a ready model installs nothing");
        assert!(features.is_on(Feature::ComputerControl));
    }

    #[test]
    fn off_cancel_and_remove_turn_it_off_and_remove_lets_go_of_the_worker() {
        for id in ["off", "cancel", "remove"] {
            let (store, features) = (Store::new(InstallState::Ready), Flags::default());
            features.set(Feature::ComputerControl, true).unwrap();
            let released = AtomicUsize::new(0);
            choose(id, &features, &store, &|| {
                released.fetch_add(1, Ordering::SeqCst);
            });
            assert!(!features.is_on(Feature::ComputerControl), "{id}");
            assert_eq!(released.load(Ordering::SeqCst), usize::from(id == "remove"));
        }
    }

    /// Runs `/usr/bin/nc` in the sandbox of the Dexter worker (`profile.sb`) and
    /// tells whether it connected. The profile lets a program run only from the
    /// pack, so the pack is `/usr/bin` here and the rules are the real ones.
    #[cfg(target_os = "macos")]
    fn connects_in_the_worker_sandbox(host: &str, port: u16) -> bool {
        let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join("dexter/profile.sb");
        let scratch = std::env::temp_dir();
        let cache = Command::new("/usr/bin/getconf")
            .arg("DARWIN_USER_CACHE_DIR")
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            .unwrap();
        Command::new("/usr/bin/sandbox-exec")
            .args([
                "-D",
                "PACK=/usr/bin",
                "-D",
                "PYTHONS=/usr/lib",
                "-D",
                "SCRIPT=/usr/lib",
            ])
            .arg("-D")
            .arg(format!("FRAMES={}", scratch.display()))
            .arg("-D")
            .arg(format!("SCRATCH={}", scratch.display()))
            .arg("-D")
            .arg(format!("CACHE={cache}"))
            .arg("-f")
            .arg(profile)
            .args(["/usr/bin/nc", "-z", "-w", "3", host])
            .arg(port.to_string())
            .status()
            .unwrap()
            .success()
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_worker_sandbox_allows_loopback_and_refuses_the_internet() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(
            connects_in_the_worker_sandbox("127.0.0.1", port),
            "the model server and its client talk on the loopback"
        );
        // An address of the public internet. The connect fails with or without a
        // network: only the loopback above shows that the sandbox itself runs.
        assert!(!connects_in_the_worker_sandbox("1.1.1.1", 443));
        assert!(!connects_in_the_worker_sandbox("93.184.216.34", 80));
    }
}
