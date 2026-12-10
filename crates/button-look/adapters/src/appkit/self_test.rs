//! A self-test that drives the real panel with synthetic mouse events and
//! checks the state after each step.
#![expect(
    unsafe_code,
    reason = "NSEvent builds enter and exit events only through an unsafe call"
)]

use std::time::{Duration, Instant};

use button_look_contract::LoopKind;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventModifierFlags, NSEventType,
};
use objc2_foundation::{NSDate, NSPoint, NSRunLoop};
use objc2_quartz_core::CATransaction;

use super::aurora::Mode;
use super::button::FloatingButton;
use super::geometry::PANEL_SIDE;
use super::{LookSource, main_thread};

/// How close two alphas or scales must be to count as equal.
const TOLERANCE: f64 = 0.01;
/// How long a value must stay at its target to count as settled.
const SETTLED: Duration = Duration::from_millis(250);
/// The longest wait for a spring to settle.
const PATIENCE: Duration = Duration::from_secs(3);

/// The outcome of [`self_test`]: one line for each check.
#[derive(Debug, Default)]
pub struct Report {
    /// Tells if every check passed.
    pub passed: bool,
    /// One line for each check, which starts with PASS or FAIL.
    pub lines: Vec<String>,
}

impl Report {
    fn check(&mut self, passed: bool, what: &str) {
        self.passed &= passed;
        let mark = if passed { "PASS" } else { "FAIL" };
        self.lines.push(format!("{mark} {what}"));
    }
}

/// Shows the real panel with looks from `source` and checks each state.
///
/// It feeds the panel synthetic mouse events and checks the state after
/// each step: rest, hover, a click that starts listening, a drag, a click
/// that ends it and rest again.
///
/// The user sees the panel only if `seen`. A test passes `false`, so no
/// panel shows on the user's screen.
///
/// # Errors
///
/// Gives an error if it is not on the main thread or `AppKit` refuses to
/// make an event.
pub fn self_test(source: Box<dyn LookSource>, seen: bool) -> Result<Report, String> {
    let mtm = main_thread()?;
    NSApplication::sharedApplication(mtm)
        .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let button = FloatingButton::new(mtm, source);
    if !seen {
        button.hide_from_user();
    }
    // Test the full motion, whatever the system setting.
    button.set_reduce_motion(Some(false));
    button.show();
    let mut report = Report {
        passed: true,
        lines: Vec::new(),
    };
    report.check(button.is_visible(), "the panel is on screen");
    pump(Duration::from_millis(300));
    check_rest(&button, &mut report, "launch");

    let view = button.responder();
    let center = center_of(&button);
    view.mouseEntered(&*enter_exit(NSEventType::MouseEntered, center)?);
    check_hover(&button, &mut report);

    let before = button.state();
    view.mouseDown(&*mouse(NSEventType::LeftMouseDown, center)?);
    view.mouseUp(&*mouse(NSEventType::LeftMouseUp, center)?);
    // Count the particles before the run loop commits them: a session with
    // no display, such as a background login, ends the burst at the commit.
    let particles = button.burst_particles();
    pump(Duration::from_millis(100));
    let after = button.state();
    report.check(
        after.serial != before.serial,
        &format!("click: serial {} -> {}", before.serial, after.serial),
    );
    report.check(
        after.figure == before.figure && after.steps == before.steps && after.drawn,
        &format!("click: the {} figure on screen freezes", after.figure),
    );
    report.check(
        (20..=40).contains(&particles),
        &format!("click: a burst of {particles} particles"),
    );
    report.check(after.mode == Mode::Listening, "click: the button listens");
    report.check(
        after.loops == 0 && after.flows > 0 && after.figure_flows == 3,
        &format!(
            "click: the aurora swirls ({} flows), the still figure runs its comet and turns ({} flows), and no hover loop runs",
            after.flows, after.figure_flows
        ),
    );

    let start = button.frame().origin;
    let moved = NSPoint::new(center.x + 40.0, center.y + 30.0);
    view.mouseDown(&*mouse(NSEventType::LeftMouseDown, center)?);
    view.mouseDragged(&*mouse(NSEventType::LeftMouseDragged, moved)?);
    view.mouseUp(&*mouse(NSEventType::LeftMouseUp, moved)?);
    pump(Duration::from_millis(100));
    let end = button.frame().origin;
    report.check(
        button.state().serial == after.serial,
        &format!("drag: serial {} stays", after.serial),
    );
    report.check(
        close(end.x - start.x, 40.0) && close(end.y - start.y, 30.0),
        &format!(
            "drag: the panel moves by ({:.0}, {:.0})",
            end.x - start.x,
            end.y - start.y
        ),
    );

    check_listening_ends(&button, &mut report, center, after.serial)?;

    view.mouseExited(&*enter_exit(NSEventType::MouseExited, center)?);
    let settled = settle(|| button.state().shown_scale, 1.0);
    report.check(
        settled.is_some(),
        &format!("hover out: the scale settles to 1 {}", took(settled)),
    );
    check_rest(&button, &mut report, "hover out");
    Ok(report)
}

/// Clicks again while the button listens: listening ends and the look stays.
fn check_listening_ends(
    button: &FloatingButton,
    report: &mut Report,
    center: NSPoint,
    serial: u64,
) -> Result<(), String> {
    let view = button.responder();
    view.mouseDown(&*mouse(NSEventType::LeftMouseDown, center)?);
    view.mouseUp(&*mouse(NSEventType::LeftMouseUp, center)?);
    pump(Duration::from_millis(100));
    let stopped = button.state();
    report.check(
        stopped.mode == Mode::Hover,
        "click again: the button stops listening",
    );
    report.check(
        stopped.serial == serial,
        &format!("click again: serial {serial} stays"),
    );
    report.check(
        stopped.loops > 0,
        &format!("click again: the hover loops run again ({})", stopped.loops),
    );
    Ok(())
}

fn check_rest(button: &FloatingButton, report: &mut Report, step: &str) {
    let state = button.state();
    let look = button.look();
    report.check(!state.glass_regular, &format!("{step}: the glass is clear"));
    report.check(
        state.mode == Mode::Idle && state.loops == 0,
        &format!("{step}: no listening and no hover loop"),
    );
    report.check(
        state.flows > 0,
        &format!("{step}: the aurora drifts slowly ({} flows)", state.flows),
    );
    report.check(
        state.drawn && state.figure_flows == 2,
        &format!(
            "{step}: the {} figure morphs slowly ({} flows)",
            state.figure, state.figure_flows
        ),
    );
    report.check(
        close(state.glass_alpha, 0.6),
        &format!("{step}: glass alpha {:.2} is 0.60", state.glass_alpha),
    );
    report.check(
        close(state.tint_alpha, look.material.rest_tint_alpha),
        &format!(
            "{step}: tint alpha {:.2} is {:.2}",
            state.tint_alpha, look.material.rest_tint_alpha
        ),
    );
    report.check(
        close(state.figure_alpha, 1.0),
        &format!("{step}: figure alpha {:.2} is 1", state.figure_alpha),
    );
}

fn check_hover(button: &FloatingButton, report: &mut Report) {
    let look = button.look();
    let target = look.material.hover_scale;
    // A pulse loop multiplies the same scale, so the scale on screen moves
    // by up to its amplitude times the hover scale while the pointer stays.
    let pulse: f64 = [Some(look.animation.primary), look.animation.secondary]
        .into_iter()
        .flatten()
        .filter(|motion| motion.kind == LoopKind::Pulse)
        .map(|motion| motion.amplitude.abs())
        .fold(0.0, |total, amplitude| total + amplitude);
    let ended = wait_until(|| !button.state().springing);
    let state = button.state();
    report.check(
        ended.is_some() && close(state.model_scale, target),
        &format!(
            "hover in: the spring ends at scale {target:.3} {}",
            took(ended)
        ),
    );
    report.check(
        (state.shown_scale - target).abs() <= pulse.mul_add(target, TOLERANCE),
        &format!(
            "hover in: the scale on screen {:.3} is {target:.3} ± {pulse:.3} of pulse",
            state.shown_scale
        ),
    );
    report.check(
        state.center_drift < 0.5,
        &format!(
            "hover in: the glass scales about its center (drift {:.2} pt)",
            state.center_drift
        ),
    );
    report.check(state.glass_regular, "hover in: the glass is regular");
    report.check(
        close(state.glass_alpha, 1.0),
        &format!("hover in: glass alpha {:.2} is 1", state.glass_alpha),
    );
    report.check(
        close(state.tint_alpha, look.material.hover_opacity),
        &format!(
            "hover in: tint alpha {:.2} is {:.2}",
            state.tint_alpha, look.material.hover_opacity
        ),
    );
    report.check(
        close(state.figure_alpha, 1.0),
        &format!("hover in: figure alpha {:.2} is 1", state.figure_alpha),
    );
    report.check(
        state.figure_flows == 2 && state.steps >= 1,
        &format!(
            "hover in: the comet runs ({} flows) and the figure melts into a {} ({} steps)",
            state.figure_flows, state.figure, state.steps
        ),
    );
    report.check(
        state.loops > 0,
        &format!("hover in: {} loops run", state.loops),
    );
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < TOLERANCE
}

fn took(settled: Option<Duration>) -> String {
    settled.map_or_else(
        || format!("(not within {} s)", PATIENCE.as_secs()),
        |time| format!("in {} ms", time.as_millis()),
    )
}

/// The center of the glass in screen points.
fn center_of(button: &FloatingButton) -> NSPoint {
    let origin = button.frame().origin;
    NSPoint::new(origin.x + PANEL_SIDE / 2.0, origin.y + PANEL_SIDE / 2.0)
}

/// Runs the main run loop for `time`, so animations commit and advance.
fn pump(time: Duration) {
    CATransaction::flush();
    let end = Instant::now() + time;
    let run_loop = NSRunLoop::currentRunLoop();
    while Instant::now() < end {
        run_loop.runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.01));
    }
}

/// Waits until `done`. Gives the time it took, or `None` after [`PATIENCE`].
fn wait_until(done: impl Fn() -> bool) -> Option<Duration> {
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        pump(Duration::from_millis(10));
        if done() {
            return Some(start.elapsed());
        }
    }
    None
}

/// Waits until `value` stays at `target` for [`SETTLED`]. Gives the time
/// it took, or `None` after [`PATIENCE`].
fn settle(value: impl Fn() -> f64, target: f64) -> Option<Duration> {
    let start = Instant::now();
    let mut since: Option<Instant> = None;
    while start.elapsed() < PATIENCE {
        pump(Duration::from_millis(10));
        if close(value(), target) {
            let first = *since.get_or_insert_with(Instant::now);
            if first.elapsed() >= SETTLED {
                return Some(first - start);
            }
        } else {
            since = None;
        }
    }
    None
}

/// A mouse event with no window, so its location is in screen points.
fn mouse(kind: NSEventType, at: NSPoint) -> Result<Retained<NSEvent>, String> {
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        at,
        NSEventModifierFlags::empty(),
        0.0,
        0,
        None,
        0,
        1,
        1.0,
    )
    .ok_or_else(|| format!("AppKit made no {kind:?} event"))
}

/// An enter or exit event at `at`, in screen points, with no window.
fn enter_exit(kind: NSEventType, at: NSPoint) -> Result<Retained<NSEvent>, String> {
    // SAFETY: the user data pointer may be null, and AppKit never reads it.
    unsafe {
        NSEvent::enterExitEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_trackingNumber_userData(
            kind,
            at,
            NSEventModifierFlags::empty(),
            0.0,
            0,
            None,
            0,
            0,
            core::ptr::null_mut(),
        )
    }
    .ok_or_else(|| format!("AppKit made no {kind:?} event"))
}
