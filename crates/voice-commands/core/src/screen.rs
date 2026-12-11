//! The on-screen part of a command: a bounded walk over the page that the app opened.
//!
//! The app writes each step. The model only says where to click. It never
//! types and never gets words from the user. The model does not scroll: in a
//! dry run it scrolled 0 of 5 times and never stopped. So the app scrolls
//! with a fixed step, and the model clicks.

use voice_commands_contract::{
    AuditEntry, Cancel, CommandError, Decision, Pilot, Point, Rect, Unavailable,
};

/// The most actions (clicks and scrolls) in one run.
pub const MAX_ACTIONS: usize = 30;

/// The longest run, in milliseconds.
pub const MAX_MS: i64 = 120_000;

/// How many times the model can look for the consent banner.
const BANNER_LOOKS: usize = 3;

/// How many fixed scroll steps bring the forecast into view.
const SCROLL_STEPS: usize = 2;

/// Lines for one scroll step. A negative number scrolls down.
const SCROLL_LINES: i32 = -8;

/// The instruction for the model. The app writes it: no user words go in.
const REJECT_BANNER: &str =
    "Click the button that rejects all cookies, if a cookie banner is shown.";

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The steps ended.
    Done,
    /// The user said stop.
    Cancelled,
    /// The run hit the limit on actions or time.
    Budget,
    /// The model chose a point outside the window. The run stopped.
    Refused,
    /// The app cannot use the screen.
    Unavailable(Unavailable),
    /// A port failed.
    Failed(String),
}

impl Outcome {
    /// The words for the audit.
    #[must_use]
    pub fn word(&self) -> String {
        match self {
            Self::Done => "done".to_owned(),
            Self::Cancelled => "cancelled".to_owned(),
            Self::Budget => "budget".to_owned(),
            Self::Refused => "refused: point outside the window".to_owned(),
            Self::Unavailable(why) => format!("unavailable: {}", why.word()),
            Self::Failed(why) => format!("failed: {why}"),
        }
    }
}

/// Who asked, for the audit rows of the actions.
pub(crate) struct Asker<'a> {
    pub channel: &'a str,
    pub heard: &'a str,
}

struct Run<'a> {
    pilot: &'a Pilot,
    cancel: &'a Cancel,
    asker: &'a Asker<'a>,
    audit: &'a dyn Fn(&AuditEntry),
    started_ms: i64,
    actions: usize,
}

impl Run<'_> {
    /// Tells why the run must stop now, if it must.
    fn halt(&self) -> Option<Outcome> {
        if self.cancel.is_cancelled() {
            return Some(Outcome::Cancelled);
        }
        let used = self.pilot.clock.now_ms().saturating_sub(self.started_ms);
        (self.actions >= MAX_ACTIONS || used >= MAX_MS).then_some(Outcome::Budget)
    }

    fn row(&self, command: &str, at: Point, result: &str) {
        (self.audit)(&AuditEntry {
            at_ms: self.pilot.clock.now_ms(),
            channel: self.asker.channel.to_owned(),
            heard: self.asker.heard.to_owned(),
            command: command.to_owned(),
            argument: format!("{},{}", at.x, at.y),
            result: result.to_owned(),
        });
    }

    fn click(&mut self, at: Point, window: Rect) -> Result<(), CommandError> {
        self.actions += 1;
        let done = self.pilot.hands.click(at, window);
        self.row(
            "screen_click",
            at,
            if done.is_ok() { "ok" } else { "failed" },
        );
        done
    }

    fn scroll(&mut self, window: Rect) -> Result<(), CommandError> {
        self.actions += 1;
        let at = window.center();
        let done = self.pilot.hands.scroll(at, SCROLL_LINES, window);
        self.row(
            "screen_scroll",
            at,
            if done.is_ok() { "ok" } else { "failed" },
        );
        done
    }

    /// The window now. It can move between steps, so each action reads it again.
    fn window(&self) -> Result<Rect, Outcome> {
        self.pilot
            .screen
            .window()
            .ok_or(Outcome::Unavailable(Unavailable::NoWindow))
    }

    fn banner(&mut self) -> Result<(), Outcome> {
        for _ in 0..BANNER_LOOKS {
            if let Some(stop) = self.halt() {
                return Err(stop);
            }
            let window = self.window()?;
            let frame = self.pilot.screen.look(window, self.cancel).map_err(fail)?;
            let decision = self
                .pilot
                .model
                .decide(&frame, REJECT_BANNER, self.cancel)
                .map_err(fail)?;
            let Decision::Click(inside) = decision else {
                return Ok(());
            };
            let at = Point {
                x: frame.rect.x.saturating_add(inside.x),
                y: frame.rect.y.saturating_add(inside.y),
            };
            // The window can move while the model thinks: check the fresh one.
            if self.cancel.is_cancelled() {
                return Err(Outcome::Cancelled);
            }
            let fresh = self.window()?;
            let inside_picture = inside.x >= 0
                && inside.y >= 0
                && inside.x < frame.rect.width
                && inside.y < frame.rect.height;
            if !inside_picture || !fresh.contains(at) || fresh != frame.rect {
                self.row("screen_click", at, "refused");
                return Err(Outcome::Refused);
            }
            self.click(at, fresh).map_err(fail)?;
        }
        Ok(())
    }

    fn scrolls(&mut self) -> Result<(), Outcome> {
        for _ in 0..SCROLL_STEPS {
            if let Some(stop) = self.halt() {
                return Err(stop);
            }
            let window = self.window()?;
            self.scroll(window).map_err(fail)?;
        }
        Ok(())
    }
}

fn fail(error: CommandError) -> Outcome {
    match error {
        CommandError::Cancelled => Outcome::Cancelled,
        other @ (CommandError::UnknownPlace | CommandError::Failed(_)) => {
            Outcome::Failed(other.to_string())
        }
    }
}

/// Walk the page: reject the cookie banner, then scroll to the forecast.
///
/// It always releases the hands at the end. Each action is one audit row.
pub(crate) fn walk(
    pilot: &Pilot,
    cancel: &Cancel,
    asker: &Asker<'_>,
    audit: &dyn Fn(&AuditEntry),
) -> Outcome {
    if let Err(why) = pilot.screen.ready() {
        return Outcome::Unavailable(why);
    }
    let mut run = Run {
        pilot,
        cancel,
        asker,
        audit,
        started_ms: pilot.clock.now_ms(),
        actions: 0,
    };
    let result = run.banner().and_then(|()| run.scrolls());
    pilot.hands.release_all();
    result.map_or_else(|stop| stop, |()| Outcome::Done)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};

    use voice_commands_contract::{Clock, Frame, Hands, Model, Screen};

    use super::*;

    const WINDOW: Rect = Rect {
        x: 100,
        y: 50,
        width: 800,
        height: 600,
    };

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

    struct FakeScreen {
        ready: Result<(), Unavailable>,
        window: Mutex<Option<Rect>>,
    }

    impl Screen for FakeScreen {
        fn ready(&self) -> Result<(), Unavailable> {
            self.ready
        }

        fn window(&self) -> Option<Rect> {
            *self.window.lock().unwrap_or_else(PoisonError::into_inner)
        }

        fn look(&self, window: Rect, _c: &Cancel) -> Result<Frame, CommandError> {
            Ok(Frame {
                rect: window,
                png: vec![1],
            })
        }
    }

    struct FakeModel {
        answers: Mutex<Vec<Decision>>,
        asked: Mutex<Vec<String>>,
        on_decide: Option<Box<dyn Fn() + Send + Sync>>,
    }

    impl Model for FakeModel {
        fn decide(
            &self,
            _f: &Frame,
            instruction: &str,
            _c: &Cancel,
        ) -> Result<Decision, CommandError> {
            self.asked
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(instruction.to_owned());
            if let Some(hook) = &self.on_decide {
                hook();
            }
            Ok(self
                .answers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop()
                .unwrap_or(Decision::Done))
        }
    }

    struct FakeHands(Arc<Log>);

    impl Hands for FakeHands {
        fn click(&self, at: Point, _w: Rect) -> Result<(), CommandError> {
            self.0.add(format!("click {},{}", at.x, at.y));
            Ok(())
        }

        fn scroll(&self, at: Point, dy: i32, _w: Rect) -> Result<(), CommandError> {
            self.0.add(format!("scroll {},{} {dy}", at.x, at.y));
            Ok(())
        }

        fn release_all(&self) {
            self.0.add("release");
        }
    }

    /// Each reading of the clock moves it by `step` milliseconds.
    struct Ticking(AtomicI64, i64);

    impl Clock for Ticking {
        fn now_ms(&self) -> i64 {
            self.0.fetch_add(self.1, Ordering::SeqCst)
        }
    }

    struct Setup {
        pilot: Pilot,
        log: Arc<Log>,
        model: Arc<FakeModel>,
        screen: Arc<FakeScreen>,
    }

    fn setup(answers: Vec<Decision>, step_ms: i64) -> Setup {
        let log = Arc::new(Log::default());
        let model = Arc::new(FakeModel {
            answers: Mutex::new(answers.into_iter().rev().collect()),
            asked: Mutex::default(),
            on_decide: None,
        });
        let screen = Arc::new(FakeScreen {
            ready: Ok(()),
            window: Mutex::new(Some(WINDOW)),
        });
        let pilot = Pilot {
            screen: Arc::<FakeScreen>::clone(&screen),
            model: Arc::<FakeModel>::clone(&model),
            hands: Arc::new(FakeHands(Arc::clone(&log))),
            clock: Arc::new(Ticking(AtomicI64::new(0), step_ms)),
        };
        Setup {
            pilot,
            log,
            model,
            screen,
        }
    }

    fn walk_it(setup: &Setup, cancel: &Cancel) -> (Outcome, Vec<AuditEntry>) {
        let rows = Mutex::new(Vec::new());
        let asker = Asker {
            channel: "input:mic",
            heard: "погода",
        };
        let outcome = walk(&setup.pilot, cancel, &asker, &|entry| {
            rows.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(entry.clone());
        });
        (outcome, rows.into_inner().unwrap_or_default())
    }

    #[test]
    fn the_app_scrolls_and_the_model_clicks_inside_the_window() {
        let s = setup(vec![Decision::Click(Point { x: 10, y: 20 })], 1);
        let (outcome, rows) = walk_it(&s, &Cancel::new());
        assert_eq!(outcome, Outcome::Done);
        assert_eq!(
            s.log.lines(),
            [
                "click 110,70",
                "scroll 500,350 -8",
                "scroll 500,350 -8",
                "release"
            ]
        );
        let commands: Vec<_> = rows.iter().map(|r| r.command.as_str()).collect();
        assert_eq!(commands, ["screen_click", "screen_scroll", "screen_scroll"]);
        assert_eq!(rows[0].argument, "110,70");
    }

    #[test]
    fn the_instruction_is_the_fixed_text_of_the_app() {
        let s = setup(vec![], 1);
        walk_it(&s, &Cancel::new());
        let asked = s.model.asked.lock().unwrap().clone();
        assert_eq!(asked, [REJECT_BANNER]);
    }

    #[test]
    fn a_point_outside_the_picture_is_refused_and_stops_the_run() {
        for bad in [
            Point { x: -1, y: 5 },
            Point { x: 5, y: -1 },
            Point { x: 800, y: 5 },
            Point { x: 5, y: 600 },
            Point {
                x: i32::MAX,
                y: i32::MAX,
            },
        ] {
            let s = setup(vec![Decision::Click(bad)], 1);
            let (outcome, rows) = walk_it(&s, &Cancel::new());
            assert_eq!(outcome, Outcome::Refused, "{bad:?}");
            assert_eq!(s.log.lines(), ["release"], "no click, no scroll: {bad:?}");
            assert_eq!(rows[0].result, "refused");
        }
    }

    #[test]
    fn a_window_that_moved_while_the_model_thought_refuses_the_click() {
        let s = setup(vec![Decision::Click(Point { x: 10, y: 10 })], 1);
        let screen = Arc::clone(&s.screen);
        // Replace the model with one that moves the window while it decides.
        let moving = Arc::new(FakeModel {
            answers: Mutex::new(vec![Decision::Click(Point { x: 10, y: 10 })]),
            asked: Mutex::default(),
            on_decide: Some(Box::new(move || {
                *screen.window.lock().unwrap() = Some(Rect { x: 900, ..WINDOW });
            })),
        });
        let pilot = Pilot {
            model: moving,
            ..s.pilot.clone()
        };
        let s = Setup { pilot, ..s };
        let (outcome, _) = walk_it(&s, &Cancel::new());
        assert_eq!(outcome, Outcome::Refused);
        assert_eq!(s.log.lines(), ["release"]);
    }

    #[test]
    fn stop_ends_the_run_and_releases_the_hands() {
        let s = setup(vec![], 1);
        let cancel = Cancel::new();
        cancel.cancel();
        let (outcome, rows) = walk_it(&s, &cancel);
        assert_eq!(outcome, Outcome::Cancelled);
        assert_eq!(s.log.lines(), ["release"]);
        assert_eq!(rows.len(), 0);
    }

    #[test]
    fn the_time_limit_ends_the_run() {
        // Each clock reading costs a minute: the run is over after two.
        let s = setup(vec![], 60_000);
        let (outcome, _) = walk_it(&s, &Cancel::new());
        assert_eq!(outcome, Outcome::Budget);
        assert_eq!(s.log.lines(), ["release"]);
    }

    #[test]
    fn the_action_limit_is_thirty() {
        assert_eq!(MAX_ACTIONS, 30);
        let s = setup(vec![], 1);
        let mut run = Run {
            pilot: &s.pilot,
            cancel: &Cancel::new(),
            asker: &Asker {
                channel: "input:mic",
                heard: "x",
            },
            audit: &|_| {},
            started_ms: 0,
            actions: MAX_ACTIONS,
        };
        assert_eq!(run.halt(), Some(Outcome::Budget));
        run.actions = MAX_ACTIONS - 1;
        assert_eq!(run.halt(), None);
    }

    #[test]
    fn without_the_screen_the_run_does_nothing() {
        let mut s = setup(vec![], 1);
        let screen = Arc::new(FakeScreen {
            ready: Err(Unavailable::NoAccessibility),
            window: Mutex::new(Some(WINDOW)),
        });
        s.pilot.screen = screen;
        let (outcome, rows) = walk_it(&s, &Cancel::new());
        assert_eq!(outcome, Outcome::Unavailable(Unavailable::NoAccessibility));
        assert_eq!((s.log.lines().len(), rows.len()), (0, 0));
    }

    #[test]
    fn no_window_is_unavailable() {
        let s = setup(vec![], 1);
        *s.screen.window.lock().unwrap() = None;
        let (outcome, _) = walk_it(&s, &Cancel::new());
        assert_eq!(outcome, Outcome::Unavailable(Unavailable::NoWindow));
    }
}
