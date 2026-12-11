//! The domain and use cases of the `voice-commands` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `voice-commands-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

mod detect;
mod say;
mod screen;

use std::sync::{Arc, Mutex, PoisonError};

pub use detect::{Heard, hear_stop, hear_weather};
pub use say::{sentence, weather_url};
pub use screen::{MAX_ACTIONS, MAX_MS, Outcome};
use speech_out_contract::Speaker;
use voice_commands_contract::{
    Action, Audit, AuditEntry, Browser, Cancel, CommandError, Language, Listener, Memo, Pilot,
    Settings, Unavailable, Weather,
};

/// The actions that the app can run.
///
/// This list is closed: the executor runs nothing else, and no tool offers
/// another action. A new action needs a review of what it can reach, so a
/// test fails when this list changes.
pub const ACTIONS: [&str; 1] = ["show_weather"];

/// The name of the stop command, which is not an action: it cancels actions.
pub const STOP: &str = "stop";

/// How long a second stop is ignored after the first one, in milliseconds.
/// One utterance gives a partial and then a turn, and each says the same word.
const STOP_QUIET_MS: i64 = 2_000;

/// The name of an action, as in [`ACTIONS`].
#[must_use]
pub const fn action_name(action: &Action) -> &'static str {
    match action {
        Action::ShowWeather { .. } => ACTIONS[0],
    }
}

/// An action that waits or runs. `stop` cancels it.
#[derive(Clone, Debug)]
pub struct Job {
    action: Action,
    channel: String,
    heard: String,
    language: Language,
    at_ms: i64,
    cancel: Cancel,
}

impl Job {
    /// The action of the job.
    #[must_use]
    pub const fn action(&self) -> &Action {
        &self.action
    }
}

/// The ports of the commands.
pub struct Ports {
    /// Reads aloud.
    pub speaker: Option<Arc<dyn Speaker>>,
    /// Gets the weather.
    pub weather: Arc<dyn Weather>,
    /// Opens the weather page.
    pub browser: Arc<dyn Browser>,
    /// The city of the menu.
    pub settings: Arc<dyn Settings>,
    /// The audit.
    pub audit: Arc<dyn Audit>,
    /// The notes.
    pub memo: Arc<dyn Memo>,
    /// The screen: clicks on the page after it opens. `None` keeps the direct path.
    pub pilot: Option<Pilot>,
}

impl std::fmt::Debug for Ports {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ports")
    }
}

#[derive(Default)]
struct State {
    waiting: Vec<Cancel>,
    last_stop_ms: Option<i64>,
    /// The app told the user why the screen is off.
    explained: bool,
}

/// Hears the words of the user and runs the two commands: the weather and stop.
pub struct Commander {
    ports: Ports,
    state: Mutex<State>,
}

impl std::fmt::Debug for Commander {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Commander")
    }
}

impl Commander {
    /// A commander with its ports.
    #[must_use]
    pub fn new(ports: Ports) -> Self {
        Self {
            ports,
            state: Mutex::new(State::default()),
        }
    }

    /// Words that are not final. Only `stop` reacts to them, so it reacts within a second.
    pub fn partial(&self, channel: &str, text: &str, now_ms: i64) {
        if is_input(channel) && hear_stop(text) {
            self.stop(channel, text, now_ms);
        }
    }

    /// A finished turn. Gives the job to run, if the turn asks for the weather.
    #[must_use]
    pub fn turn(&self, channel: &str, text: &str, now_ms: i64) -> Option<Job> {
        if !is_input(channel) {
            return None;
        }
        if hear_stop(text) {
            self.stop(channel, text, now_ms);
            return None;
        }
        let request = hear_weather(text)?;
        let cancel = Cancel::new();
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .waiting
            .push(cancel.clone());
        Some(Job {
            action: Action::ShowWeather {
                place: request.place,
            },
            channel: channel.to_owned(),
            heard: text.to_owned(),
            language: request.language,
            at_ms: now_ms,
            cancel,
        })
    }

    /// Cancel every running or waiting action and silence the speaker.
    pub fn stop(&self, channel: &str, heard: &str, now_ms: i64) {
        let quiet = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let quiet = state
                .last_stop_ms
                .is_some_and(|last| now_ms.saturating_sub(last) < STOP_QUIET_MS);
            if !quiet {
                state.last_stop_ms = Some(now_ms);
                for cancel in &state.waiting {
                    cancel.cancel();
                }
            }
            quiet
        };
        if quiet {
            return;
        }
        if let Some(speaker) = &self.ports.speaker {
            speaker.stop();
        }
        self.ports.audit.record(&AuditEntry {
            at_ms: now_ms,
            channel: channel.to_owned(),
            heard: heard.to_owned(),
            command: STOP.to_owned(),
            argument: String::new(),
            result: "stopped".to_owned(),
        });
    }

    /// Run `job` to its end. It blocks, so the caller runs it on a worker.
    pub fn run(&self, job: &Job) {
        let Action::ShowWeather { place } = &job.action;
        let result = self.show_weather(job, place.as_deref());
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .waiting
            .retain(|cancel| !cancel.same(&job.cancel));
        let entry = AuditEntry {
            at_ms: job.at_ms,
            channel: job.channel.clone(),
            heard: job.heard.clone(),
            command: action_name(&job.action).to_owned(),
            argument: place.clone().unwrap_or_default(),
            result,
        };
        self.ports.audit.record(&entry);
        self.ports.memo.note(&entry);
    }

    fn say(&self, text: &str, language: Language) -> Result<(), String> {
        let speaker = self.ports.speaker.as_ref().ok_or("no speaker")?;
        speaker
            .speak(text, language.code(), Box::new(|_| {}))
            .map_err(|error| format!("{error:?}"))
    }

    /// Walk the page that the app opened. Without the screen, the page stays as it is.
    fn on_screen(&self, job: &Job) {
        let Some(pilot) = &self.ports.pilot else {
            return;
        };
        let asker = screen::Asker {
            channel: &job.channel,
            heard: &job.heard,
        };
        let audit = |entry: &AuditEntry| self.ports.audit.record(entry);
        let outcome = screen::walk(pilot, &job.cancel, &asker, &audit);
        audit(&AuditEntry {
            at_ms: pilot.clock.now_ms(),
            channel: job.channel.clone(),
            heard: job.heard.clone(),
            command: "screen".to_owned(),
            argument: String::new(),
            result: outcome.word(),
        });
        // "Off" is silent: the user has not turned the screen on. Missing
        // permissions are told once, so the user can fix them.
        if let Outcome::Unavailable(why) = outcome
            && why != Unavailable::Off
        {
            let first = {
                let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                !std::mem::replace(&mut state.explained, true)
            };
            if first && !job.cancel.is_cancelled() {
                drop(self.say(say::screen_off(why, job.language), job.language));
            }
        }
    }

    fn show_weather(&self, job: &Job, spoken: Option<&str>) -> String {
        let language = job.language;
        let city = self.ports.settings.city();
        let Some(place) = spoken.map(str::to_owned).or(city) else {
            // No place: the browser shows its own local weather. The app
            // sends no location anywhere.
            let opened = self.ports.browser.open(&weather_url("", language));
            let said = self.say(say::ask_city(language), language);
            return match (opened, said) {
                (Err(e), _) => format!("asked for a city, browser failed: {e}"),
                (_, Err(e)) => format!("asked for a city, not spoken: {e}"),
                _ => "asked for a city".to_owned(),
            };
        };
        if job.cancel.is_cancelled() {
            return "cancelled".to_owned();
        }
        let opened = self.ports.browser.open(&weather_url(&place, language));
        let forecast =
            self.ports
                .weather
                .forecast(&say::place_candidates(&place), language, &job.cancel);
        let text = match forecast {
            Ok(forecast) => sentence(&forecast, language),
            Err(CommandError::Cancelled) => return "cancelled".to_owned(),
            Err(CommandError::UnknownPlace) => say::unknown_place(language).to_owned(),
            Err(CommandError::Failed(_)) => say::failed(language).to_owned(),
        };
        if job.cancel.is_cancelled() {
            return "cancelled".to_owned();
        }
        let said = self.say(&text, language);
        if opened.is_ok() {
            self.on_screen(job);
        }
        match (opened, said) {
            (Ok(()), Ok(())) => "spoken".to_owned(),
            (Err(e), _) => format!("browser failed: {e}"),
            (_, Err(e)) => format!("not spoken: {e}"),
        }
    }
}

fn is_input(channel: &str) -> bool {
    channel.starts_with("input:")
}

/// Gives a finished job to the worker.
type Work = Box<dyn Fn(Job) + Send + Sync>;

/// Lets the voice input call a [`Commander`] and hand its jobs to a worker.
pub struct Ears {
    commander: Arc<Commander>,
    work: Work,
}

impl std::fmt::Debug for Ears {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ears")
    }
}

impl Ears {
    /// Ears that give each job to `work`.
    #[must_use]
    pub fn new(commander: Arc<Commander>, work: Work) -> Self {
        Self { commander, work }
    }
}

impl Listener for Ears {
    fn partial(&self, channel: &str, text: &str, now_ms: i64) {
        self.commander.partial(channel, text, now_ms);
    }

    fn turn(&self, channel: &str, text: &str, now_ms: i64) {
        if let Some(job) = self.commander.turn(channel, text, now_ms) {
            (self.work)(job);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use speech_out_contract::{SpeechError, SpeechHandler};
    use voice_commands_contract::Forecast;

    use super::*;

    #[derive(Default)]
    struct Log(Mutex<Vec<String>>);

    impl Log {
        fn add(&self, line: impl Into<String>) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(line.into());
        }

        fn lines(&self) -> Vec<String> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }
    }

    struct FakeSpeaker(Arc<Log>);

    impl Speaker for FakeSpeaker {
        fn speak(&self, text: &str, language: &str, _e: SpeechHandler) -> Result<(), SpeechError> {
            self.0.add(format!("speak {language}: {text}"));
            Ok(())
        }

        fn stop(&self) {
            self.0.add("speaker stop");
        }
    }

    struct FakeWeather(Arc<Log>, Result<Forecast, CommandError>, Option<Cancel>);

    impl Weather for FakeWeather {
        fn forecast(
            &self,
            places: &[String],
            _l: Language,
            cancel: &Cancel,
        ) -> Result<Forecast, CommandError> {
            self.0.add(format!("forecast {places:?}"));
            if let Some(other) = &self.2 {
                other.cancel();
            }
            if cancel.is_cancelled() {
                return Err(CommandError::Cancelled);
            }
            self.1.clone()
        }
    }

    struct FakeBrowser(Arc<Log>);

    impl Browser for FakeBrowser {
        fn open(&self, url: &str) -> Result<(), CommandError> {
            self.0.add(format!("open {url}"));
            Ok(())
        }
    }

    struct City(Option<String>);

    impl Settings for City {
        fn city(&self) -> Option<String> {
            self.0.clone()
        }
    }

    #[derive(Default)]
    struct Rows(Mutex<Vec<AuditEntry>>, AtomicUsize);

    impl Audit for Rows {
        fn record(&self, entry: &AuditEntry) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(entry.clone());
        }
    }

    impl Memo for Rows {
        fn note(&self, _entry: &AuditEntry) {
            self.1.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn kazan() -> Forecast {
        Forecast {
            place: "Казань".to_owned(),
            temperature: 5.0,
            high: 8.0,
            low: 2.0,
            code: 3,
        }
    }

    fn build(
        city: Option<&str>,
        forecast: Result<Forecast, CommandError>,
    ) -> (Commander, Arc<Log>, Arc<Rows>) {
        let log = Arc::new(Log::default());
        let rows = Arc::new(Rows::default());
        let ports = Ports {
            speaker: Some(Arc::new(FakeSpeaker(Arc::clone(&log)))),
            weather: Arc::new(FakeWeather(Arc::clone(&log), forecast, None)),
            browser: Arc::new(FakeBrowser(Arc::clone(&log))),
            settings: Arc::new(City(city.map(str::to_owned))),
            audit: Arc::<Rows>::clone(&rows),
            memo: Arc::<Rows>::clone(&rows),
            pilot: None,
        };
        (Commander::new(ports), log, rows)
    }

    struct Racing(Arc<Mutex<Option<Cancel>>>);
    impl Weather for Racing {
        fn forecast(
            &self,
            _p: &[String],
            _l: Language,
            _c: &Cancel,
        ) -> Result<Forecast, CommandError> {
            if let Some(c) = self
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
            {
                c.cancel();
            }
            Ok(Forecast {
                place: "X".to_owned(),
                temperature: 1.0,
                high: 1.0,
                low: 1.0,
                code: 0,
            })
        }
    }

    #[test]
    fn the_closed_list_has_one_action() {
        // Change this list only after a review of what the new action can reach.
        assert_eq!(
            ACTIONS,
            ["show_weather"],
            "the closed list of actions changed"
        );
        assert_eq!(
            action_name(&Action::ShowWeather { place: None }),
            "show_weather"
        );
    }

    #[test]
    fn a_spoken_request_opens_the_page_and_speaks_the_forecast() {
        let (commander, log, rows) = build(None, Ok(kazan()));
        let job = commander
            .turn("input:mic", "Какая погода в Казани?", 1_000)
            .unwrap();
        commander.run(&job);
        let lines = log.lines();
        assert!(
            lines[0].starts_with("open https://www.google.com/search?q=%D0%BF"),
            "{lines:?}"
        );
        assert!(
            lines[1].contains("[\"Казани\", \"Казан\", \"Казана\"]"),
            "{lines:?}"
        );
        assert!(
            lines[2].starts_with("speak ru: Казань. Сейчас 5 градусов, пасмурно"),
            "{lines:?}"
        );
        let rows_now = rows.0.lock().unwrap().clone();
        assert_eq!(
            (rows_now[0].command.as_str(), rows_now[0].result.as_str()),
            ("show_weather", "spoken")
        );
        assert_eq!(rows.1.load(Ordering::SeqCst), 1, "one note");
    }

    #[test]
    fn with_no_place_the_menu_city_is_used() {
        let (commander, log, _) = build(Some("Москва"), Ok(kazan()));
        let job = commander.turn("input:mic", "покажи погоду", 1).unwrap();
        commander.run(&job);
        assert!(
            log.lines()[0].contains("%D0%9C%D0%BE%D1%81%D0%BA%D0%B2%D0%B0"),
            "{:?}",
            log.lines()
        );
    }

    #[test]
    fn with_no_place_and_no_city_it_asks() {
        let (commander, log, rows) = build(None, Ok(kazan()));
        let job = commander.turn("input:mic", "покажи погоду", 1).unwrap();
        commander.run(&job);
        assert_eq!(
            log.lines(),
            [
                "open https://www.google.com/search?q=%D0%BF%D0%BE%D0%B3%D0%BE%D0%B4%D0%B0&hl=ru",
                "speak ru: Назовите город или задайте его в меню, и я прочитаю прогноз"
            ],
            "it opens the browser without a place and asks"
        );
        assert_eq!(rows.0.lock().unwrap()[0].result, "asked for a city");
    }

    #[test]
    fn only_input_channels_give_commands() {
        let (commander, log, _) = build(Some("Москва"), Ok(kazan()));
        assert!(
            commander
                .turn("output:com.google.Chrome", "покажи погоду", 1)
                .is_none()
        );
        commander.partial("output:com.google.Chrome", "стоп", 5);
        assert!(
            log.lines().is_empty(),
            "a video cannot stop or start anything"
        );
    }

    #[test]
    fn stop_cancels_the_waiting_job_and_silences_the_speaker_once() {
        let (commander, log, rows) = build(Some("Москва"), Ok(kazan()));
        let job = commander.turn("input:mic", "покажи погоду", 1_000).unwrap();
        commander.partial("input:mic", "стоп", 2_000);
        assert!(commander.turn("input:mic", "Стоп.", 2_300).is_none());
        commander.run(&job);
        let lines = log.lines();
        assert_eq!(lines, ["speaker stop"], "the job did nothing: {lines:?}");
        let audit = rows.0.lock().unwrap().clone();
        let commands: Vec<_> = audit
            .iter()
            .map(|r| (r.command.as_str(), r.result.as_str()))
            .collect();
        assert_eq!(
            commands,
            [("stop", "stopped"), ("show_weather", "cancelled")]
        );
    }

    #[test]
    fn stop_during_the_fetch_drops_the_speech() {
        let log = Arc::new(Log::default());
        let rows = Arc::new(Rows::default());
        let cell: Arc<Mutex<Option<Cancel>>> = Arc::default();
        let commander = Commander::new(Ports {
            speaker: Some(Arc::new(FakeSpeaker(Arc::clone(&log)))),
            weather: Arc::new(Racing(Arc::clone(&cell))),
            browser: Arc::new(FakeBrowser(Arc::clone(&log))),
            settings: Arc::new(City(Some("Москва".to_owned()))),
            audit: Arc::<Rows>::clone(&rows),
            memo: Arc::<Rows>::clone(&rows),
            pilot: None,
        });
        let job = commander.turn("input:mic", "покажи погоду", 1).unwrap();
        *cell.lock().unwrap() = Some(job.cancel.clone());
        commander.run(&job);
        assert!(
            !log.lines().iter().any(|l| l.starts_with("speak")),
            "{:?}",
            log.lines()
        );
        assert_eq!(rows.0.lock().unwrap()[0].result, "cancelled");
    }

    #[test]
    fn a_failed_fetch_is_spoken_short() {
        let (commander, log, _) = build(Some("Москва"), Err(CommandError::UnknownPlace));
        let job = commander.turn("input:mic", "погода", 1).unwrap();
        commander.run(&job);
        assert_eq!(
            log.lines().last().map(String::as_str),
            Some("speak ru: Не нашёл такой город")
        );
    }

    struct Eyes(Result<(), Unavailable>);

    impl voice_commands_contract::Screen for Eyes {
        fn ready(&self) -> Result<(), Unavailable> {
            self.0
        }

        fn window(&self) -> Option<voice_commands_contract::Rect> {
            Some(voice_commands_contract::Rect {
                x: 0,
                y: 0,
                width: 100,
                height: 100,
            })
        }

        fn look(
            &self,
            window: voice_commands_contract::Rect,
            _c: &Cancel,
        ) -> Result<voice_commands_contract::Frame, CommandError> {
            Ok(voice_commands_contract::Frame {
                rect: window,
                png: vec![],
            })
        }
    }

    struct Blind;

    impl voice_commands_contract::Model for Blind {
        fn decide(
            &self,
            _f: &voice_commands_contract::Frame,
            _t: &str,
            _c: &Cancel,
        ) -> Result<voice_commands_contract::Decision, CommandError> {
            Ok(voice_commands_contract::Decision::Done)
        }
    }

    struct Hand(Arc<Log>);

    impl voice_commands_contract::Hands for Hand {
        fn click(
            &self,
            _a: voice_commands_contract::Point,
            _w: voice_commands_contract::Rect,
        ) -> Result<(), CommandError> {
            Ok(())
        }

        fn scroll(
            &self,
            _a: voice_commands_contract::Point,
            _d: i32,
            _w: voice_commands_contract::Rect,
        ) -> Result<(), CommandError> {
            self.0.add("scroll");
            Ok(())
        }

        fn release_all(&self) {
            self.0.add("release");
        }
    }

    struct Zero;

    impl voice_commands_contract::Clock for Zero {
        fn now_ms(&self) -> i64 {
            0
        }
    }

    fn with_screen(ready: Result<(), Unavailable>) -> (Commander, Arc<Log>, Arc<Rows>) {
        let log = Arc::new(Log::default());
        let rows = Arc::new(Rows::default());
        let commander = Commander::new(Ports {
            speaker: Some(Arc::new(FakeSpeaker(Arc::clone(&log)))),
            weather: Arc::new(FakeWeather(Arc::clone(&log), Ok(kazan()), None)),
            browser: Arc::new(FakeBrowser(Arc::clone(&log))),
            settings: Arc::new(City(Some("Москва".to_owned()))),
            audit: Arc::<Rows>::clone(&rows),
            memo: Arc::<Rows>::clone(&rows),
            pilot: Some(Pilot {
                screen: Arc::new(Eyes(ready)),
                model: Arc::new(Blind),
                hands: Arc::new(Hand(Arc::clone(&log))),
                clock: Arc::new(Zero),
            }),
        });
        (commander, log, rows)
    }

    #[test]
    fn the_screen_walks_after_the_forecast_is_spoken() {
        let (commander, log, rows) = with_screen(Ok(()));
        let job = commander.turn("input:mic", "погода", 1).unwrap();
        commander.run(&job);
        let lines = log.lines();
        let spoke = lines.iter().position(|l| l.starts_with("speak")).unwrap();
        let scrolled = lines.iter().position(|l| l == "scroll").unwrap();
        assert!(
            spoke < scrolled,
            "the user hears the forecast first: {lines:?}"
        );
        assert_eq!(lines.last().map(String::as_str), Some("release"));
        let audit = rows.0.lock().unwrap().clone();
        let commands: Vec<_> = audit.iter().map(|r| r.command.as_str()).collect();
        assert_eq!(
            commands,
            ["screen_scroll", "screen_scroll", "screen", "show_weather"]
        );
        assert_eq!(
            rows.1.load(Ordering::SeqCst),
            1,
            "one note, not one per click"
        );
    }

    #[test]
    fn a_missing_permission_is_told_once() {
        let (commander, log, rows) = with_screen(Err(Unavailable::NoAccessibility));
        for at in [1, 2] {
            let job = commander.turn("input:mic", "погода", at).unwrap();
            commander.run(&job);
        }
        let told = log
            .lines()
            .iter()
            .filter(|l| l.contains("Универсальный доступ"))
            .count();
        assert_eq!(told, 1, "{:?}", log.lines());
        let audit = rows.0.lock().unwrap().clone();
        assert!(
            audit
                .iter()
                .any(|r| r.command == "screen" && r.result.contains("no accessibility")),
            "{audit:?}"
        );
    }

    #[test]
    fn an_off_screen_is_silent() {
        let (commander, log, _) = with_screen(Err(Unavailable::Off));
        let job = commander.turn("input:mic", "погода", 1).unwrap();
        commander.run(&job);
        let speaks = log
            .lines()
            .iter()
            .filter(|l| l.starts_with("speak"))
            .count();
        assert_eq!(speaks, 1, "only the forecast: {:?}", log.lines());
    }
}
