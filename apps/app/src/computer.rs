//! Computer control: the menu «Управление компьютером», the click helper and
//! Dexter. The feature `ComputerControl` is off until the user turns it on.
//!
//! Dexter is a model that decides where to click. The helper is a small app
//! that holds the Accessibility permission, so the app never does. The app
//! starts the helper with `open` (Launch Services gives it its own permission)
//! and talks to it over a socket.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use button_look_adapters::appkit::{ChoiceConfirm, ChoiceEntry, ChoiceMenu};
use features_contract::{Feature, Features};
use model_registry_contract::{InstallState, ModelStore};
use voice_commands_adapters::{Dexter, Launch};
use voice_commands_contract::{
    Cancel, Clock, CommandError, Frame, Hands, Model, Pilot, Point, Rect, Screen, Unavailable,
};

/// The id of Dexter in `models.toml`.
const DEXTER: &str = "dexter-1-0-8b";

/// Why the line «Claude Code» is gray. Claude Code has no way to run this in
/// the background: its computer use is interactive and holds one browser tab.
const CLAUDE_CODE_WHY: &str = "Claude Code не умеет работать в фоне и только с одной вкладкой";

/// How long the app waits for the helper to open its socket.
const HELPER_START: Duration = Duration::from_secs(10);

/// How long the app waits for one answer of the helper.
const HELPER_ANSWER: Duration = Duration::from_secs(5);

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
                    "Включить Dexter? После «покажи погоду» он сам нажимает кнопки, например \
                     отклоняет баннер с куки, но только в окне браузера, которое открыло \
                     приложение. Скажите «стоп», чтобы прервать. {download}Лицензия: {}. \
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

/// The connection to the helper: the stream to write and a reader of its answers.
type Link = Option<(UnixStream, BufReader<UnixStream>)>;

/// Talks to the click helper over a socket. It starts the helper at the first
/// action, and the helper ends when `release_all` closes the connection.
struct Helper {
    start: Box<dyn Fn() -> Result<(), String> + Send + Sync>,
    socket: PathBuf,
    link: Mutex<Link>,
}

impl Helper {
    fn connect(&self) -> Result<(UnixStream, BufReader<UnixStream>), CommandError> {
        (self.start)().map_err(CommandError::Failed)?;
        let until = Instant::now() + HELPER_START;
        loop {
            if let Ok(stream) = UnixStream::connect(&self.socket) {
                let failed = |e: std::io::Error| CommandError::Failed(e.to_string());
                stream
                    .set_read_timeout(Some(HELPER_ANSWER))
                    .map_err(failed)?;
                let reader = BufReader::new(stream.try_clone().map_err(failed)?);
                return Ok((stream, reader));
            }
            if Instant::now() > until {
                return Err(CommandError::Failed("the helper did not start".to_owned()));
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn connected(&self) -> bool {
        self.link
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// Close the connection: the helper ends.
    fn hang_up(&self) {
        *self.link.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Send one line, give the words after `ok`. A refusal or an error is a failure.
    fn ask(&self, line: &str) -> Result<String, CommandError> {
        let mut slot = self.link.lock().unwrap_or_else(PoisonError::into_inner);
        let result = self.exchange(&mut slot, line);
        drop(slot);
        result
    }

    fn exchange(&self, slot: &mut Link, line: &str) -> Result<String, CommandError> {
        if slot.is_none() {
            *slot = Some(self.connect()?);
        }
        let Some((stream, reader)) = slot.as_mut() else {
            return Err(CommandError::Failed("no helper".to_owned()));
        };
        let mut answer = String::new();
        let sent = writeln!(stream, "{line}")
            .and_then(|()| stream.flush())
            .and_then(|()| reader.read_line(&mut answer));
        match sent {
            Ok(n) if n > 0 => match answer.trim().strip_prefix("ok") {
                Some(rest) if rest.is_empty() || rest.starts_with(' ') => {
                    Ok(rest.trim().to_owned())
                }
                Some(_) | None => Err(CommandError::Failed(answer.trim().to_owned())),
            },
            Ok(_) | Err(_) => {
                // The helper is gone: the next action starts it again.
                *slot = None;
                Err(CommandError::Failed("the helper did not answer".to_owned()))
            }
        }
    }
}

fn rect_words(window: Rect) -> String {
    format!(
        "{} {} {} {}",
        window.x, window.y, window.width, window.height
    )
}

impl Hands for Helper {
    fn click(&self, at: Point, window: Rect) -> Result<(), CommandError> {
        self.ask(&format!(
            "click {} {} in {}",
            at.x,
            at.y,
            rect_words(window)
        ))
        .map(drop)
    }

    fn scroll(&self, at: Point, dy: i32, window: Rect) -> Result<(), CommandError> {
        self.ask(&format!(
            "scroll {} {} {dy} in {}",
            at.x,
            at.y,
            rect_words(window)
        ))
        .map(drop)
    }

    fn release_all(&self) {
        // A helper that never started has nothing to release. A failure is
        // ignored: the helper releases the button when the link ends.
        if self.connected() {
            drop(self.ask("release"));
        }
        self.hang_up();
    }
}

/// The screen port: the helper finds the Chrome window and takes its picture,
/// so only the helper needs the Screen Recording permission.
struct HelperScreen {
    helper: Arc<Helper>,
    features: Arc<dyn Features>,
    store: Arc<dyn ModelStore>,
    /// Where the helper writes a picture. The path has no space: the helper
    /// reads a command word by word.
    shot: PathBuf,
}

/// The four numbers after `ok` in the answer to `window` and `capture`.
fn parse_rect(words: &str) -> Option<Rect> {
    let numbers: Vec<i32> = words
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    match *numbers.as_slice() {
        [x, y, width, height] => Some(Rect {
            x,
            y,
            width,
            height,
        }),
        _ => None,
    }
}

/// What the helper says in `status`: `access=yes screen=no`.
fn permission(words: &str, name: &str) -> bool {
    words
        .split_whitespace()
        .any(|word| word.strip_prefix(name).is_some_and(|rest| rest == "=yes"))
}

impl Screen for HelperScreen {
    fn ready(&self) -> Result<(), Unavailable> {
        if !self.features.is_on(Feature::ComputerControl)
            || self.store.state(DEXTER) != InstallState::Ready
        {
            return Err(Unavailable::Off);
        }
        let status = self.helper.ask("status").map_err(|error| {
            crate::looks::log(&format!("computer control: {error}"));
            Unavailable::Off
        });
        let result = status.and_then(|words| {
            if !permission(&words, "access") {
                Err(Unavailable::NoAccessibility)
            } else if !permission(&words, "screen") {
                Err(Unavailable::NoScreenRecording)
            } else {
                Ok(())
            }
        });
        if result.is_err() {
            // Nothing runs: let the helper go.
            self.helper.hang_up();
        }
        result
    }

    fn window(&self) -> Option<Rect> {
        parse_rect(&self.helper.ask("window").ok()?)
    }

    fn look(&self, window: Rect, cancel: &Cancel) -> Result<Frame, CommandError> {
        if cancel.is_cancelled() {
            return Err(CommandError::Cancelled);
        }
        let words = self
            .helper
            .ask(&format!("capture {}", self.shot.display()))?;
        let png = std::fs::read(&self.shot).map_err(|e| CommandError::Failed(e.to_string()));
        // A picture of the screen does not stay on the disk.
        drop(std::fs::remove_file(&self.shot));
        let rect = parse_rect(&words)
            .ok_or_else(|| CommandError::Failed("the helper gave no rectangle".to_owned()))?;
        if rect != window {
            return Err(CommandError::Failed("the window moved".to_owned()));
        }
        Ok(Frame { rect, png: png? })
    }
}

struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        let elapsed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
    }
}

/// Starts the helper app with Launch Services, so it holds its own permission.
fn open_helper(app: PathBuf, socket: PathBuf) -> impl Fn() -> Result<(), String> {
    move || {
        Command::new("/usr/bin/open")
            .args(["-g", "-n", "-a"])
            .arg(&app)
            .arg("--args")
            .arg("serve")
            .arg(&socket)
            .status()
            .map_err(|e| e.to_string())
            .and_then(|status| {
                status
                    .success()
                    .then_some(())
                    .ok_or_else(|| format!("open: {status}"))
            })
    }
}

/// The parts of computer control: the pilot for the commands, the menu and the
/// hook that loads the model when the user starts to listen.
pub(crate) struct Computer {
    pub(crate) pilot: Pilot,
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
    // A socket path may hold 103 bytes at most. The data folder of the app is
    // longer, so the socket lives in the private temporary folder of the user.
    let socket = std::env::temp_dir().join(format!("ac-screen-{}.sock", std::process::id()));
    let hands = Arc::new(Helper {
        start: Box::new(open_helper(helper, socket.clone())),
        socket,
        link: Mutex::new(None),
    });
    let dexter_model: Arc<dyn Model> = Arc::<Dexter>::clone(&dexter);
    let pilot = Pilot {
        screen: Arc::new(HelperScreen {
            helper: Arc::clone(&hands),
            features: Arc::clone(features),
            store: Arc::clone(store),
            shot: std::env::temp_dir().join(format!("ac-shot-{}.png", std::process::id())),
        }),
        model: dexter_model,
        hands,
        clock: Arc::new(SystemClock),
    };
    let menu = menu(store, features, &dexter, size);
    let (gate, warmed) = (Arc::clone(features), Arc::clone(&dexter));
    let ready = Arc::clone(store);
    Some(Computer {
        pilot,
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
    use std::io::Read;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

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

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn fake_helper(answers: &'static [&'static str]) -> (PathBuf, thread::JoinHandle<String>) {
        let socket = std::env::temp_dir().join(format!(
            "ac-test-{}-{}.sock",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        drop(std::fs::remove_file(&socket));
        let listener = UnixListener::bind(&socket).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            for answer in answers {
                let mut byte = [0_u8; 1];
                while stream.read(&mut byte).unwrap() == 1 && byte[0] != b'\n' {}
                writeln!(stream, "{answer}").unwrap();
                if answer.is_empty() {
                    break;
                }
            }
            let mut rest = String::new();
            drop(stream.read_to_string(&mut rest));
            rest
        });
        (socket, server)
    }

    #[test]
    fn the_hands_start_the_helper_once_and_send_the_lines() {
        let (socket, server) = fake_helper(&["ok", "refused point outside the window", "ok"]);
        let started = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&started);
        let hands = Helper {
            start: Box::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
            socket: socket.clone(),
            link: Mutex::new(None),
        };
        let window = Rect {
            x: 0,
            y: 0,
            width: 100,
            height: 100,
        };
        assert_eq!(hands.click(Point { x: 5, y: 5 }, window), Ok(()));
        assert_eq!(
            hands.scroll(Point { x: 500, y: 5 }, -8, window),
            Err(CommandError::Failed(
                "refused point outside the window".to_owned()
            ))
        );
        hands.release_all();
        assert_eq!(started.load(Ordering::SeqCst), 1);
        drop(server.join());
        drop(std::fs::remove_file(socket));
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

    fn screen_with(
        socket: &Path,
        on: bool,
        state: &InstallState,
    ) -> (HelperScreen, Arc<AtomicUsize>) {
        let started = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&started);
        let features = Flags::default();
        features.set(Feature::ComputerControl, on).unwrap();
        let screen = HelperScreen {
            helper: Arc::new(Helper {
                start: Box::new(move || {
                    count.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }),
                socket: socket.to_path_buf(),
                link: Mutex::new(None),
            }),
            features: Arc::new(features),
            store: Arc::new(Store::new(state.clone())),
            shot: socket.with_extension("png"),
        };
        (screen, started)
    }

    #[test]
    fn the_screen_is_off_until_the_switch_and_the_model_are_there() {
        let nowhere = PathBuf::from("/nonexistent/ac.sock");
        for (on, state) in [
            (false, InstallState::Ready),
            (true, InstallState::Absent),
            (true, InstallState::Unpacking),
        ] {
            let (screen, started) = screen_with(&nowhere, on, &state);
            assert_eq!(screen.ready(), Err(Unavailable::Off));
            assert_eq!(started.load(Ordering::SeqCst), 0, "the helper never starts");
        }
    }

    #[test]
    fn the_screen_names_the_permission_that_is_missing() {
        for (answer, expected) in [
            ("ok access=no screen=yes", Err(Unavailable::NoAccessibility)),
            (
                "ok access=yes screen=no",
                Err(Unavailable::NoScreenRecording),
            ),
            ("ok access=yes screen=yes", Ok(())),
        ] {
            let answers: &'static [&'static str] = Box::leak(Box::new([answer]));
            let (socket, server) = fake_helper(answers);
            let (screen, _) = screen_with(&socket, true, &InstallState::Ready);
            assert_eq!(screen.ready(), expected, "{answer}");
            screen.helper.hang_up();
            drop(server.join());
            drop(std::fs::remove_file(socket));
        }
    }

    #[test]
    fn a_picture_is_read_and_then_deleted() {
        let (socket, server) = fake_helper(&["ok 10 20 300 200", "ok 10 20 300 200"]);
        let (screen, _) = screen_with(&socket, true, &InstallState::Ready);
        let window = Rect {
            x: 10,
            y: 20,
            width: 300,
            height: 200,
        };
        assert_eq!(screen.window(), Some(window));
        std::fs::write(&screen.shot, b"png").unwrap();
        let frame = screen.look(window, &Cancel::new()).unwrap();
        assert_eq!((frame.rect, frame.png.as_slice()), (window, &b"png"[..]));
        assert!(
            !screen.shot.exists(),
            "the picture does not stay on the disk"
        );
        screen.helper.hang_up();
        drop(server.join());
        drop(std::fs::remove_file(socket));
    }

    #[test]
    fn a_window_that_moved_is_not_looked_at() {
        let (socket, server) = fake_helper(&["ok 11 20 300 200"]);
        let (screen, _) = screen_with(&socket, true, &InstallState::Ready);
        std::fs::write(&screen.shot, b"png").unwrap();
        let before = Rect {
            x: 10,
            y: 20,
            width: 300,
            height: 200,
        };
        assert_eq!(
            screen.look(before, &Cancel::new()),
            Err(CommandError::Failed("the window moved".to_owned()))
        );
        assert!(!screen.shot.exists());
        screen.helper.hang_up();
        drop(server.join());
        drop(std::fs::remove_file(socket));
    }

    #[test]
    fn the_rectangle_words_parse_only_as_four_numbers() {
        assert!(parse_rect("1 2 3 4").is_some());
        for bad in ["", "1 2 3", "1 2 3 4 5", "a 2 3 4"] {
            assert_eq!(parse_rect(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_helper_that_does_not_open_its_socket_is_a_failure() {
        let hands = Helper {
            start: Box::new(|| Err("no such app".to_owned())),
            socket: PathBuf::from("/nonexistent/ac.sock"),
            link: Mutex::new(None),
        };
        let window = Rect {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
        };
        assert_eq!(
            hands.click(Point { x: 1, y: 1 }, window),
            Err(CommandError::Failed("no such app".to_owned()))
        );
    }
}
