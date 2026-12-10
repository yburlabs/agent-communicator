//! The note taker: the user's own Claude Code turns new journal turns into notes.
//!
//! A thread runs [`Agent`]. When turns wait after the cursor `note-taker`,
//! the agent sends one message to the long-running session and waits for the
//! `report_batch` call. The app checks the report and moves the cursor.
//! The agent never starts unless the user agreed, see [`Switch`].

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use button_look_adapters::appkit::{NotesMenu, NotesStatus};
use note_taker::{
    BATCH_PROMPT, BatchPolicy, Click, Refusal, RestartPolicy, Switch, accept, backoff_ms, refusal,
    state,
};
use note_taker_adapters::{ClaudeCode, RunnerConfig, load_switch, prepare, save_switch};
use note_taker_contract::{
    AgentState, Availability, CONSUMER, NoteTaker, NoteTakerSession, PauseReason, SessionEvent,
    Writes,
};
use notes_feed_contract::{ActivitySink, Happening};
use transcript_journal_adapters::SqliteJournal;
use transcript_journal_contract::{Cursor, Journal};

/// How long the agent waits for an event in one step.
const TICK: Duration = Duration::from_millis(250);
/// How long a batch may take before the agent restarts the session.
const BATCH_TIMEOUT_MS: u64 = 3 * 60 * 1_000;
/// How long the answer of the login check stays valid.
const PROBE_TTL_MS: u64 = 60_000;
/// The shortest pause after the service says that it is busy.
const LIMIT_PAUSE_MS: u64 = 30_000;
/// The pause after a quota notice with no reset time.
const QUOTA_PAUSE_MS: u64 = 15 * 60 * 1_000;
/// The longest pause for a limit. After it, the next call finds out again,
/// so a wrong reset time cannot stop the notes for days.
const LONGEST_LIMIT_PAUSE_MS: u64 = 6 * 60 * 60 * 1_000;

fn log(message: &str) {
    // Nothing more can be done if stderr is closed.
    let _ignored: std::io::Result<()> = writeln!(std::io::stderr(), "notes: {message}");
}

/// The parts that the agent needs. The product gives real ones, a test gives fakes.
pub(crate) struct Ports {
    /// The Claude Code program.
    pub taker: Arc<dyn NoteTaker>,
    /// The journal that holds the turns.
    pub journal: Arc<dyn Journal>,
    /// The time in milliseconds.
    pub now_ms: Box<dyn Fn() -> u64 + Send>,
    /// Where the switch is saved.
    pub switch_file: PathBuf,
    /// When a batch starts.
    pub batches: BatchPolicy,
    /// When the session starts again.
    pub restarts: RestartPolicy,
    /// How long one step waits for an event.
    pub tick: Duration,
    /// Hears each batch and how it ends, for the satellite.
    pub activity: Option<Arc<dyn ActivitySink>>,
}

/// What the menu and the thread share.
struct Shared {
    switch: Switch,
    state: AgentState,
}

struct Batch {
    first: i64,
    last: i64,
    deadline_ms: u64,
    /// How the note writes of this batch ended.
    writes: Writes,
}

struct Run {
    session: Box<dyn NoteTakerSession>,
    started_ms: u64,
    batches: u32,
    tokens: u64,
}

/// The loop of the note taker, one [`Agent::step`] at a time.
struct Agent {
    ports: Ports,
    shared: Arc<Mutex<Shared>>,
    run: Option<Run>,
    batch: Option<Batch>,
    availability: Option<(Availability, u64)>,
    failures: u32,
    retry_at_ms: u64,
    pause: Option<(PauseReason, u64)>,
    seen_latest: i64,
    last_turn_ms: u64,
    oldest_ms: Option<u64>,
    /// The satellite heard that the agent does not run.
    told_off: bool,
}

fn locked(shared: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Agent {
    const fn new(ports: Ports, shared: Arc<Mutex<Shared>>) -> Self {
        Self {
            ports,
            shared,
            run: None,
            batch: None,
            availability: None,
            failures: 0,
            retry_at_ms: 0,
            pause: None,
            seen_latest: 0,
            last_turn_ms: 0,
            oldest_ms: None,
            told_off: false,
        }
    }

    fn stop_run(&mut self) {
        if let Some(mut run) = self.run.take() {
            run.session.stop();
        }
        self.batch = None;
    }

    fn tell(&self, happening: Happening) {
        if let Some(activity) = &self.ports.activity {
            activity.tell(happening);
        }
    }

    /// Tells the satellite once that the agent does not run.
    fn tell_off(&mut self) {
        if !self.told_off {
            self.told_off = true;
            self.tell(Happening::AgentOff);
        }
    }

    /// The session failed: end it, and wait longer after each failure in a row.
    fn fail(&mut self, now: u64, why: &str) {
        log(why);
        self.tell(Happening::BatchFailed);
        self.stop_run();
        self.failures = self.failures.saturating_add(1);
        self.retry_at_ms = now.saturating_add(backoff_ms(self.failures));
    }

    fn availability(&mut self, now: u64) -> Availability {
        match self.availability {
            Some((found, at)) if now.saturating_sub(at) < PROBE_TTL_MS => found,
            _ => {
                let found = self.ports.taker.probe();
                self.availability = Some((found, now));
                found
            }
        }
    }

    /// One step: check the state, then start a session, a batch or a restart,
    /// or read one event.
    fn step(&mut self) {
        let now = (self.ports.now_ms)();
        let switch = locked(&self.shared).switch;
        if !switch.enabled() {
            self.stop_run();
            self.tell_off();
            self.availability = None;
            locked(&self.shared).state = AgentState::Off;
            thread::sleep(self.ports.tick);
            return;
        }
        let availability = self.availability(now);
        self.pause = self.pause.take().filter(|(_, until)| now < *until);
        let pause = self.pause.as_ref().map(|(reason, _)| reason.clone());
        let shown = state(switch, availability, pause.as_ref());
        locked(&self.shared).state = shown;
        if availability != Availability::Ready {
            self.stop_run();
            self.tell_off();
            thread::sleep(self.ports.tick);
            return;
        }
        if pause.is_some() {
            thread::sleep(self.ports.tick);
            return;
        }
        if self.run.is_none() && !self.start(now) {
            thread::sleep(self.ports.tick);
            return;
        }
        self.read_event(now);
        self.schedule(now);
    }

    fn start(&mut self, now: u64) -> bool {
        if now < self.retry_at_ms {
            return false;
        }
        match self.ports.taker.start() {
            Ok(session) => {
                self.run = Some(Run {
                    session,
                    started_ms: now,
                    batches: 0,
                    tokens: 0,
                });
                true
            }
            Err(error) => {
                self.fail(now, &error.to_string());
                false
            }
        }
    }

    fn read_event(&mut self, now: u64) {
        let tick = self.ports.tick;
        let Some(run) = self.run.as_mut() else { return };
        match run.session.wait(tick) {
            SessionEvent::Quiet => {}
            SessionEvent::Usage { tokens } => run.tokens = tokens,
            SessionEvent::Write { refused } => {
                if let Some(batch) = self.batch.as_mut() {
                    let count = if refused {
                        &mut batch.writes.refused
                    } else {
                        &mut batch.writes.done
                    };
                    *count = count.saturating_add(1);
                }
            }
            SessionEvent::Report(report) => self.report(now, &report),
            SessionEvent::Answer { text, error } => self.answer(now, &text, error),
            SessionEvent::Limited { resets_at_ms } => {
                let wait = resets_at_ms.map_or(QUOTA_PAUSE_MS, |at| at.saturating_sub(now));
                self.hold(now, wait, "the account limit refused the call");
            }
            SessionEvent::Retry { error, delay_ms } => {
                if matches!(error.as_str(), "rate_limit" | "overloaded") {
                    self.failures = self.failures.saturating_add(1);
                    let wait = delay_ms.max(backoff_ms(self.failures)).max(LIMIT_PAUSE_MS);
                    log(&format!("{error}: pause for {wait} ms"));
                    self.pause = Some((PauseReason::RateLimited, now.saturating_add(wait)));
                }
            }
            SessionEvent::Exited { reason } => {
                self.fail(now, &format!("the agent ended: {reason}"));
            }
        }
    }

    /// The service refused: end the run, keep the batch in the queue, and
    /// pause for `wait_ms`, within the shortest and the longest limit pause.
    fn hold(&mut self, now: u64, wait_ms: u64, why: &str) {
        self.stop_run();
        self.failures = self.failures.saturating_add(1);
        let wait = wait_ms
            .max(backoff_ms(self.failures))
            .clamp(LIMIT_PAUSE_MS, LONGEST_LIMIT_PAUSE_MS);
        log(&format!("{why}: pause for {wait} ms"));
        self.tell(Happening::AgentPaused);
        self.pause = Some((PauseReason::RateLimited, now.saturating_add(wait)));
    }

    /// The agent ended its turn. A report of the batch came before, if any.
    /// A refusal of the service in the text never counts as an answer, and a
    /// turn that ends with the batch still open moves no cursor.
    fn answer(&mut self, now: u64, text: &str, error: bool) {
        match refusal(text) {
            Some(Refusal::Quota) => self.hold(now, QUOTA_PAUSE_MS, text),
            Some(Refusal::RateLimit) => self.hold(now, LIMIT_PAUSE_MS, text),
            Some(Refusal::Overflow) => {
                let fresh = self.run.as_ref().is_none_or(|run| run.batches == 0);
                if fresh {
                    // A new run with one batch is too large: wait, or it loops.
                    self.fail(now, text);
                } else {
                    log("the context is full: start a new run");
                    self.stop_run();
                }
            }
            Some(Refusal::Auth) => {
                self.availability = None;
                self.fail(now, text);
            }
            None if self.batch.is_some() => {
                self.fail(now, "the turn ended without report_batch");
            }
            None if error => log(text),
            None => {}
        }
    }

    fn report(&mut self, now: u64, report: &note_taker_contract::BatchReport) {
        let Some(batch) = self.batch.take() else {
            return;
        };
        match accept(report, batch.first, batch.last, batch.writes) {
            Ok(upto) => {
                if let Err(error) = self.ports.journal.ack(CONSUMER, Cursor(upto)) {
                    self.fail(now, &error.to_string());
                    return;
                }
                self.failures = 0;
                self.oldest_ms = None;
                self.tell(if report.note_ids.is_empty() {
                    Happening::BatchNothing
                } else {
                    Happening::BatchWrote {
                        notes: report.note_ids.clone(),
                    }
                });
                if let Some(run) = self.run.as_mut() {
                    run.batches = run.batches.saturating_add(1);
                }
            }
            Err(reason) => self.fail(now, &reason),
        }
    }

    /// Start a batch when turns wait, or start the session again when it is old.
    fn schedule(&mut self, now: u64) {
        let Some(run) = self.run.as_mut() else { return };
        if let Some(batch) = &self.batch {
            if now >= batch.deadline_ms {
                self.fail(now, "the batch took too long");
            }
            return;
        }
        if self
            .ports
            .restarts
            .restart(run.batches, run.tokens, now.saturating_sub(run.started_ms))
        {
            self.stop_run();
            return;
        }
        let (Ok(cursor), Ok(latest)) = (
            self.ports.journal.cursor_of(CONSUMER),
            self.ports.journal.latest(),
        ) else {
            return;
        };
        let waiting = u64::try_from(latest.0.saturating_sub(cursor.0)).unwrap_or(0);
        if latest.0 != self.seen_latest {
            self.seen_latest = latest.0;
            self.last_turn_ms = now;
        }
        if waiting == 0 {
            self.oldest_ms = None;
            return;
        }
        let oldest = *self.oldest_ms.get_or_insert(now);
        let due = self.ports.batches.due(
            waiting,
            now.saturating_sub(self.last_turn_ms),
            now.saturating_sub(oldest),
        );
        if due {
            self.send(now, cursor.0.saturating_add(1), latest.0);
        }
    }

    fn send(&mut self, now: u64, first: i64, last: i64) {
        let Some(run) = self.run.as_mut() else { return };
        match run.session.submit(BATCH_PROMPT) {
            Ok(()) => {
                self.batch = Some(Batch {
                    first,
                    last,
                    deadline_ms: now.saturating_add(BATCH_TIMEOUT_MS),
                    writes: Writes::default(),
                });
                self.told_off = false;
                self.tell(Happening::BatchSent);
            }
            Err(error) => self.fail(now, &error.to_string()),
        }
    }
}

/// The note taker of the app.
pub(crate) struct NoteAgent {
    shared: Arc<Mutex<Shared>>,
    switch_file: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for NoteAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NoteAgent")
    }
}

impl NoteAgent {
    /// Start the thread. `switch` is the saved switch: the agent runs only if the user agreed.
    pub(crate) fn start(ports: Ports, switch: Switch) -> Self {
        let switch_file = ports.switch_file.clone();
        let shared = Arc::new(Mutex::new(Shared {
            switch,
            state: AgentState::Off,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let mut agent = Agent::new(ports, Arc::clone(&shared));
        let stopped = Arc::clone(&stop);
        let spawned = thread::Builder::new()
            .name("note-taker".to_owned())
            .spawn(move || {
                while !stopped.load(Ordering::Acquire) {
                    agent.step();
                }
                agent.stop_run();
            });
        let thread = match spawned {
            Ok(handle) => Some(handle),
            Err(error) => {
                log(&error.to_string());
                None
            }
        };
        Self {
            shared,
            switch_file,
            stop,
            thread: Mutex::new(thread),
        }
    }

    /// What the menu shows.
    pub(crate) fn status(&self) -> (AgentState, Switch) {
        let shared = locked(&self.shared);
        (shared.state.clone(), shared.switch)
    }

    /// Turn the switch on or off, and save it. Turn it on only after the user agreed.
    pub(crate) fn set(&self, on: bool) {
        let mut shared = locked(&self.shared);
        if on {
            if shared.switch.consented() {
                if !shared.switch.enabled() {
                    let click = shared.switch.click();
                    debug_assert_eq!(click, Click::TurnOn, "a switch with consent turns on");
                }
            } else {
                shared.switch.agree();
            }
        } else if shared.switch.enabled() {
            let click = shared.switch.click();
            debug_assert_eq!(click, Click::TurnOff, "an enabled switch turns off");
        }
        if let Err(error) = save_switch(&self.switch_file, shared.switch) {
            log(&error.to_string());
        }
    }
}

impl Drop for NoteAgent {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(handle) = thread {
            // A panic in the agent is its own end.
            drop(handle.join());
        }
    }
}

/// The line under the switch in the menu.
const fn status_line(state: &AgentState) -> &'static str {
    match state {
        AgentState::Off | AgentState::NeedsConsent => "Заметки выключены",
        AgentState::NotInstalled => "Claude Code не установлен",
        AgentState::NotLoggedIn => "Нужен вход в Claude Code",
        AgentState::Running => "Работает",
        AgentState::Paused {
            reason: PauseReason::RateLimited,
        } => "Пауза: лимит или перегрузка",
        AgentState::Paused {
            reason: PauseReason::Restarting,
        } => "Перезапуск…",
    }
}

/// The text that the user must agree to before the agent starts.
const CONSENT_TEXT: &str = "Заметки делает ваш Claude Code (модель Haiku). Расход идёт из вашего аккаунта Claude. Текст реплик отправляется в Anthropic, звук — нет.";

/// The menu items of the note taker.
pub(crate) fn menu(agent: &Rc<NoteAgent>) -> NotesMenu {
    let reader = Rc::clone(agent);
    let writer = Rc::clone(agent);
    NotesMenu {
        title: "Заметки Claude".to_owned(),
        consent_text: CONSENT_TEXT.to_owned(),
        agree: "Включить".to_owned(),
        cancel: "Отмена".to_owned(),
        status: Box::new(move || {
            let (state, switch) = reader.status();
            NotesStatus {
                on: switch.enabled(),
                needs_consent: !switch.consented(),
                line: status_line(&state).to_owned(),
            }
        }),
        set: Box::new(move |on| writer.set(on)),
    }
}

fn now_ms() -> u64 {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

/// Open the note taker in `data_dir`. The agent starts only if the user agreed before.
///
/// # Errors
///
/// Returns a text if a file or the journal cannot open.
pub(crate) fn open(
    data_dir: &Path,
    activity: Option<Arc<dyn ActivitySink>>,
) -> Result<NoteAgent, String> {
    let folder = data_dir.join("note-taker");
    let app = std::env::current_exe().map_err(|e| e.to_string())?;
    let workspace = prepare(&folder, &app).map_err(|e| e.to_string())?;
    let journal =
        SqliteJournal::open(data_dir.join("transcripts.sqlite")).map_err(|e| e.to_string())?;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("HOME is not set")?;
    let path =
        std::env::var_os("PATH").map_or_default(|value| std::env::split_paths(&value).collect());
    let taker = ClaudeCode::new(RunnerConfig {
        program: None,
        home,
        path,
        workspace,
        model: "haiku".to_owned(),
        // The dev app keeps the stream of the agent, to find out why a batch wrote nothing.
        log: data_dir
            .file_name()
            .is_some_and(|name| name.to_string_lossy().ends_with(".dev"))
            .then(|| folder.join("stream.log")),
    });
    let switch_file = folder.join("switch.json");
    let switch = load_switch(&switch_file);
    let ports = Ports {
        taker: Arc::new(taker),
        journal: Arc::new(journal),
        now_ms: Box::new(now_ms),
        switch_file,
        batches: BatchPolicy::default(),
        restarts: RestartPolicy::default(),
        tick: TICK,
        activity,
    };
    Ok(NoteAgent::start(ports, switch))
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicU64;

    use note_taker_contract::{BatchReport, NoteTakerError, ReportStatus};
    use transcript_journal_contract::NewUtterance;

    use super::*;

    #[derive(Default)]
    struct Script {
        starts: u32,
        sent: u32,
        stopped: u32,
        events: VecDeque<SessionEvent>,
        availability: Option<Availability>,
        fail_start: bool,
    }

    struct FakeTaker(Arc<Mutex<Script>>);

    struct FakeSession(Arc<Mutex<Script>>);

    fn script(s: &Mutex<Script>) -> std::sync::MutexGuard<'_, Script> {
        s.lock().unwrap_or_else(PoisonError::into_inner)
    }

    impl NoteTaker for FakeTaker {
        fn probe(&self) -> Availability {
            script(&self.0).availability.unwrap_or(Availability::Ready)
        }

        fn start(&self) -> Result<Box<dyn NoteTakerSession>, NoteTakerError> {
            let failing = {
                let mut s = script(&self.0);
                s.starts += 1;
                s.fail_start
            };
            if failing {
                return Err(NoteTakerError {
                    reason: "no".to_owned(),
                });
            }
            Ok(Box::new(FakeSession(Arc::clone(&self.0))))
        }
    }

    impl NoteTakerSession for FakeSession {
        fn submit(&mut self, _text: &str) -> Result<(), NoteTakerError> {
            script(&self.0).sent += 1;
            Ok(())
        }

        fn wait(&mut self, _timeout: Duration) -> SessionEvent {
            script(&self.0)
                .events
                .pop_front()
                .unwrap_or(SessionEvent::Quiet)
        }

        fn stop(&mut self) {
            script(&self.0).stopped += 1;
        }
    }

    struct Rig {
        agent: Agent,
        script: Arc<Mutex<Script>>,
        journal: Arc<SqliteJournal>,
        clock: Arc<AtomicU64>,
        told: Arc<Told>,
    }

    /// The happenings that the satellite would see.
    #[derive(Default)]
    struct Told(Mutex<Vec<Happening>>);

    impl ActivitySink for Told {
        fn tell(&self, happening: Happening) {
            self.0.lock().unwrap().push(happening);
        }
    }

    impl Told {
        fn take(&self) -> Vec<Happening> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    impl Rig {
        fn new(switch: Switch) -> Self {
            let script = Arc::new(Mutex::new(Script::default()));
            let journal = Arc::new(SqliteJournal::open_in_memory().unwrap());
            let clock = Arc::new(AtomicU64::new(1_000));
            let now = Arc::clone(&clock);
            let taker: Arc<dyn NoteTaker> = Arc::new(FakeTaker(Arc::clone(&script)));
            let shared_journal: Arc<dyn Journal> = Arc::<SqliteJournal>::clone(&journal);
            let told = Arc::new(Told::default());
            let sink: Arc<dyn ActivitySink> = Arc::<Told>::clone(&told);
            let ports = Ports {
                taker,
                journal: shared_journal,
                now_ms: Box::new(move || now.load(Ordering::Acquire)),
                switch_file: PathBuf::from("/nonexistent/switch.json"),
                batches: BatchPolicy {
                    quiet_ms: 100,
                    longest_wait_ms: 1_000,
                },
                restarts: RestartPolicy {
                    max_batches: 2,
                    token_budget: 1_000,
                    max_age_ms: 100_000,
                },
                tick: Duration::ZERO,
                activity: Some(sink),
            };
            let shared = Arc::new(Mutex::new(Shared {
                switch,
                state: AgentState::Off,
            }));
            Self {
                agent: Agent::new(ports, shared),
                script,
                journal,
                clock,
                told,
            }
        }

        fn turns(&self, count: usize) {
            for n in 0..count {
                self.journal
                    .append(NewUtterance {
                        session_id: "s".to_owned(),
                        channel: "input:mic".to_owned(),
                        started_at_ms: 0,
                        ended_at_ms: 1,
                        text: format!("turn {n}"),
                        language: None,
                        engine: "e".to_owned(),
                    })
                    .unwrap();
            }
        }

        fn advance(&self, ms: u64) {
            self.clock.fetch_add(ms, Ordering::AcqRel);
        }

        fn cursor(&self) -> i64 {
            self.journal.cursor_of(CONSUMER).unwrap().0
        }

        fn state(&self) -> AgentState {
            locked(&self.agent.shared).state.clone()
        }
    }

    fn on() -> Switch {
        Switch::new(true, true)
    }

    fn report(status: ReportStatus, from: i64, to: i64) -> SessionEvent {
        SessionEvent::Report(BatchReport {
            status,
            from_seq: from,
            to_seq: to,
            note_ids: Vec::new(),
            message: String::new(),
        })
    }

    #[test]
    fn nothing_starts_without_consent() {
        for switch in [
            Switch::default(),
            Switch::new(false, true),
            Switch::new(true, false),
        ] {
            let mut rig = Rig::new(switch);
            rig.turns(3);
            rig.advance(10_000);
            rig.agent.step();
            assert_eq!(script(&rig.script).starts, 0, "claude never starts");
            assert_eq!(rig.state(), AgentState::Off, "off");
        }
    }

    #[test]
    fn a_batch_with_only_refused_writes_keeps_its_turns() {
        let mut rig = Rig::new(on());
        rig.agent.step();
        rig.turns(3);
        rig.agent.step();
        rig.advance(150);
        rig.agent.step();
        {
            let mut script = script(&rig.script);
            script
                .events
                .push_back(SessionEvent::Write { refused: true });
            script.events.push_back(report(ReportStatus::Ok, 1, 3));
        };
        rig.agent.step();
        rig.agent.step();
        assert_eq!(rig.cursor(), 0, "the turns wait for the next try");
        assert_eq!(rig.agent.failures, 1, "the refusal counts as a failure");
    }

    #[test]
    fn a_batch_waits_for_quiet_then_moves_the_cursor_on_the_report() {
        let mut rig = Rig::new(on());
        rig.agent.step();
        assert_eq!(rig.state(), AgentState::Running, "running");
        rig.turns(3);
        rig.agent.step();
        assert_eq!(script(&rig.script).sent, 0, "the user may still speak");
        rig.advance(150);
        rig.agent.step();
        assert_eq!(script(&rig.script).sent, 1, "one message for the batch");
        rig.agent.step();
        assert_eq!(
            script(&rig.script).sent,
            1,
            "no second message while the batch runs"
        );
        script(&rig.script)
            .events
            .push_back(report(ReportStatus::Ok, 1, 3));
        rig.agent.step();
        assert_eq!(rig.cursor(), 3, "acked after the report");
        assert_eq!(rig.agent.failures, 0, "no failure");
    }

    #[test]
    fn the_satellite_hears_each_batch_and_how_it_ends() {
        let mut rig = Rig::new(on());
        rig.turns(2);
        rig.agent.step();
        rig.advance(150);
        rig.agent.step();
        script(&rig.script)
            .events
            .push_back(report(ReportStatus::Ok, 1, 2));
        rig.agent.step();
        assert_eq!(
            rig.told.take(),
            [Happening::BatchSent, Happening::BatchNothing],
            "a batch that keeps nothing"
        );
        rig.turns(1);
        rig.agent.step();
        rig.advance(150);
        rig.agent.step();
        script(&rig.script)
            .events
            .push_back(report(ReportStatus::Error, 3, 3));
        rig.agent.step();
        assert_eq!(
            rig.told.take(),
            [Happening::BatchSent, Happening::BatchFailed],
            "a bad report is a failure"
        );
        locked(&rig.agent.shared).switch = Switch::default();
        rig.agent.step();
        rig.agent.step();
        assert_eq!(
            rig.told.take(),
            [Happening::AgentOff],
            "the switch off is told once"
        );
    }

    #[test]
    fn a_partial_report_continues_with_the_rest() {
        let mut rig = Rig::new(on());
        rig.turns(5);
        rig.agent.step();
        rig.advance(150);
        rig.agent.step();
        script(&rig.script)
            .events
            .push_back(report(ReportStatus::Ok, 1, 3));
        rig.agent.step();
        assert_eq!(rig.cursor(), 3, "the agent read three turns");
        rig.advance(150);
        rig.agent.step();
        assert_eq!(
            script(&rig.script).sent,
            2,
            "the rest goes in the next batch"
        );
    }

    #[test]
    fn a_bad_report_restarts_the_session_and_keeps_the_cursor() {
        let mut rig = Rig::new(on());
        rig.turns(3);
        rig.agent.step();
        rig.advance(150);
        rig.agent.step();
        script(&rig.script)
            .events
            .push_back(report(ReportStatus::Error, 1, 3));
        rig.agent.step();
        assert_eq!(rig.cursor(), 0, "no ack");
        assert!(script(&rig.script).stopped >= 1, "the session ended");
        rig.agent.step();
        assert_eq!(script(&rig.script).starts, 1, "waits for the backoff");
        rig.advance(2_100);
        rig.agent.step();
        assert_eq!(
            script(&rig.script).starts,
            2,
            "a new session after the backoff"
        );
    }

    #[test]
    fn a_rate_limit_pauses_the_agent() {
        let mut rig = Rig::new(on());
        rig.agent.step();
        script(&rig.script).events.push_back(SessionEvent::Retry {
            error: "rate_limit".to_owned(),
            delay_ms: 1_000,
        });
        rig.agent.step();
        rig.agent.step();
        assert_eq!(
            rig.state(),
            AgentState::Paused {
                reason: PauseReason::RateLimited
            },
            "paused"
        );
        rig.advance(31_000);
        rig.agent.step();
        assert_eq!(rig.state(), AgentState::Running, "resumed");
    }

    fn answer(text: &str) -> SessionEvent {
        SessionEvent::Answer {
            text: text.to_owned(),
            error: true,
        }
    }

    /// Start a run and send one batch of `turns` turns.
    fn open_batch(rig: &mut Rig, turns: usize) {
        rig.agent.step();
        rig.turns(turns);
        rig.agent.step();
        rig.advance(150);
        rig.agent.step();
        assert!(rig.agent.batch.is_some(), "the batch is open");
    }

    fn paused(rig: &Rig) -> bool {
        rig.state()
            == AgentState::Paused {
                reason: PauseReason::RateLimited,
            }
    }

    #[test]
    fn a_limit_notice_as_the_answer_pauses_and_keeps_the_batch() {
        let mut rig = Rig::new(on());
        open_batch(&mut rig, 3);
        script(&rig.script)
            .events
            .push_back(answer("You've hit your session limit · resets 3pm"));
        rig.agent.step();
        rig.agent.step();
        assert_eq!(rig.cursor(), 0, "never acked");
        assert!(paused(&rig), "paused");
        assert_eq!(script(&rig.script).stopped, 1, "the run ended");
        rig.advance(QUOTA_PAUSE_MS - 1_000);
        rig.agent.step();
        assert!(paused(&rig), "a quota pause is long");
        assert_eq!(script(&rig.script).starts, 1, "no start while paused");
        rig.advance(2_000);
        rig.agent.step();
        assert_eq!(rig.state(), AgentState::Running, "resumed");
        assert_eq!(script(&rig.script).starts, 2, "a fresh run");
    }

    #[test]
    fn a_rejected_limit_event_pauses_until_the_reset() {
        let mut rig = Rig::new(on());
        open_batch(&mut rig, 2);
        let now = rig.clock.load(Ordering::Acquire);
        script(&rig.script).events.push_back(SessionEvent::Limited {
            resets_at_ms: Some(now + 60 * 60 * 1_000),
        });
        rig.agent.step();
        rig.agent.step();
        assert!(paused(&rig), "paused");
        assert_eq!(rig.cursor(), 0, "never acked");
        rig.advance(59 * 60 * 1_000);
        rig.agent.step();
        assert!(paused(&rig), "until the reset");
        rig.advance(2 * 60 * 1_000);
        rig.agent.step();
        assert_eq!(rig.state(), AgentState::Running, "after the reset");
    }

    #[test]
    fn a_far_reset_pauses_at_most_six_hours() {
        let mut rig = Rig::new(on());
        rig.agent.step();
        script(&rig.script).events.push_back(SessionEvent::Limited {
            resets_at_ms: Some(u64::MAX),
        });
        rig.agent.step();
        rig.advance(LONGEST_LIMIT_PAUSE_MS + 1);
        rig.agent.step();
        assert_eq!(rig.state(), AgentState::Running, "tries again");
    }

    #[test]
    fn a_full_context_starts_a_new_run_at_once() {
        let mut rig = Rig::new(on());
        open_batch(&mut rig, 1);
        script(&rig.script)
            .events
            .push_back(report(ReportStatus::Nothing, 1, 1));
        rig.agent.step();
        assert_eq!(rig.cursor(), 1, "the first batch is done");
        rig.turns(1);
        rig.agent.step();
        rig.advance(150);
        rig.agent.step();
        script(&rig.script)
            .events
            .push_back(answer("Prompt is too long"));
        rig.agent.step();
        assert_eq!(rig.cursor(), 1, "the second batch waits");
        assert_eq!(rig.agent.failures, 0, "a rollover is no failure");
        rig.agent.step();
        assert_eq!(script(&rig.script).starts, 2, "a new run, no backoff");
        rig.advance(150);
        rig.agent.step();
        assert_eq!(script(&rig.script).sent, 3, "the batch again");
    }

    #[test]
    fn a_full_context_in_a_new_run_waits_for_the_backoff() {
        let mut rig = Rig::new(on());
        open_batch(&mut rig, 1);
        script(&rig.script)
            .events
            .push_back(answer("Prompt is too long"));
        rig.agent.step();
        rig.agent.step();
        assert_eq!(rig.agent.failures, 1, "a failure");
        assert_eq!(script(&rig.script).starts, 1, "waits");
    }

    #[test]
    fn a_turn_without_a_report_moves_no_cursor() {
        let mut rig = Rig::new(on());
        open_batch(&mut rig, 2);
        script(&rig.script).events.push_back(SessionEvent::Answer {
            text: "I wrote two notes.".to_owned(),
            error: false,
        });
        rig.agent.step();
        assert_eq!(rig.cursor(), 0, "no ack");
        assert_eq!(
            rig.agent.failures, 1,
            "a failure at once, not after 3 minutes"
        );
        assert!(rig.agent.run.is_none(), "the run ended");
    }

    #[test]
    fn the_answer_after_a_report_is_fine() {
        let mut rig = Rig::new(on());
        open_batch(&mut rig, 2);
        {
            let mut script = script(&rig.script);
            script.events.push_back(report(ReportStatus::Nothing, 1, 2));
            script.events.push_back(SessionEvent::Answer {
                text: "Nothing to note.".to_owned(),
                error: false,
            });
        };
        rig.agent.step();
        rig.agent.step();
        assert_eq!(rig.cursor(), 2, "acked");
        assert_eq!(rig.agent.failures, 0, "no failure");
        assert!(rig.agent.run.is_some(), "the run goes on");
    }

    #[test]
    fn a_lost_login_checks_the_login_again() {
        let mut rig = Rig::new(on());
        open_batch(&mut rig, 1);
        script(&rig.script).availability = Some(Availability::NotLoggedIn);
        script(&rig.script)
            .events
            .push_back(answer("Not logged in · Please run /login"));
        rig.agent.step();
        rig.agent.step();
        assert_eq!(rig.state(), AgentState::NotLoggedIn, "the menu says so");
        assert_eq!(rig.cursor(), 0, "no ack");
    }

    #[test]
    fn a_crash_restarts_with_backoff() {
        let mut rig = Rig::new(on());
        rig.agent.step();
        script(&rig.script).events.push_back(SessionEvent::Exited {
            reason: "boom".to_owned(),
        });
        rig.agent.step();
        rig.agent.step();
        assert_eq!(script(&rig.script).starts, 1, "waits");
        rig.advance(2_100);
        rig.agent.step();
        assert_eq!(script(&rig.script).starts, 2, "restarted");
    }

    #[test]
    fn a_missing_program_or_login_shows_in_the_state() {
        let mut rig = Rig::new(on());
        script(&rig.script).availability = Some(Availability::NotInstalled);
        rig.agent.step();
        assert_eq!(rig.state(), AgentState::NotInstalled, "missing");
        assert_eq!(script(&rig.script).starts, 0, "no start");
        script(&rig.script).availability = Some(Availability::NotLoggedIn);
        rig.advance(61_000);
        rig.agent.step();
        assert_eq!(rig.state(), AgentState::NotLoggedIn, "no login");
    }

    #[test]
    fn a_stuck_batch_restarts_the_session() {
        let mut rig = Rig::new(on());
        rig.turns(1);
        rig.agent.step();
        rig.advance(150);
        rig.agent.step();
        rig.advance(BATCH_TIMEOUT_MS + 1);
        rig.agent.step();
        assert!(script(&rig.script).stopped >= 1, "the stuck session ended");
    }

    #[test]
    fn the_session_restarts_after_the_batch_limit() {
        let mut rig = Rig::new(on());
        for round in 0..2 {
            rig.turns(1);
            rig.agent.step();
            rig.advance(150);
            rig.agent.step();
            script(&rig.script).events.push_back(report(
                ReportStatus::Nothing,
                round + 1,
                round + 1,
            ));
            rig.agent.step();
        }
        rig.agent.step();
        assert!(script(&rig.script).stopped >= 1, "ended after 2 batches");
        rig.agent.step();
        assert_eq!(
            script(&rig.script).starts,
            2,
            "fresh session with an empty context"
        );
    }

    #[test]
    fn a_failed_start_waits_before_it_tries_again() {
        let mut rig = Rig::new(on());
        script(&rig.script).fail_start = true;
        rig.agent.step();
        rig.agent.step();
        assert_eq!(script(&rig.script).starts, 1, "one try, then the backoff");
    }
}
