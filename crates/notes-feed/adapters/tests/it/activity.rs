//! The satellite shows the app's work: listening, the agent's batches and
//! how they end, and it follows the button when the button moves.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use libtest_mimic::Trial;
use notes_feed::{Change, Cue, Mood};
use notes_feed_adapters::appkit::{FeedPanel, FeedParts, Stage, main_thread};
use notes_feed_adapters::sample::SampleStore;
use notes_feed_contract::{Happening, MoonFigure};
use objc2_foundation::{NSDate, NSPoint, NSRect, NSRunLoop, NSSize};

use crate::{check, trial};

/// 2026-12-10 13:00 in Berlin.
const NOW: i64 = 1_796_904_000_000;

pub(crate) fn trials() -> Vec<Trial> {
    vec![
        trial(
            "listening_parks_the_satellite_and_stopping_hides_it",
            listening_parks_the_satellite_and_stopping_hides_it,
        ),
        trial(
            "the_figure_thinks_lands_and_settles",
            the_figure_thinks_lands_and_settles,
        ),
        trial(
            "a_failure_shows_a_dot_until_a_batch_lands",
            a_failure_shows_a_dot_until_a_batch_lands,
        ),
        trial(
            "reduce_motion_keeps_the_figure_still",
            reduce_motion_keeps_the_figure_still,
        ),
        trial(
            "hover_while_listening_does_not_orbit_or_hide",
            hover_while_listening_does_not_orbit_or_hide,
        ),
        trial(
            "the_satellite_follows_a_moving_button",
            the_satellite_follows_a_moving_button,
        ),
        trial(
            "the_full_feed_follows_a_moving_button",
            the_full_feed_follows_a_moving_button,
        ),
        trial(
            "the_sink_brings_happenings_to_the_main_thread",
            the_sink_brings_happenings_to_the_main_thread,
        ),
    ]
}

const fn button() -> NSRect {
    NSRect::new(NSPoint::new(1200.0, 300.0), NSSize::new(64.0, 64.0))
}

/// A small figure: a circle and a square, of the same number of points.
fn figure() -> MoonFigure {
    let circle: Vec<(f64, f64)> = (0..24)
        .map(|step| {
            let angle = f64::from(step) * core::f64::consts::TAU / 24.0;
            (angle.cos(), angle.sin())
        })
        .collect();
    let square: Vec<(f64, f64)> = circle
        .iter()
        .map(|&(x, y)| (x.signum() * 0.8, y.signum() * 0.8))
        .collect();
    MoonFigure {
        calm: circle.clone(),
        calm_drift: square.clone(),
        busy: square.clone(),
        busy_drift: circle,
        bloom: square,
        planet: Vec::new(),
        line: (1.0, 1.0, 1.0),
        line_width: 0.1,
        planet_line_width: 0.06,
        shadow: ((0.1, 0.1, 0.2), 0.3, 0.1),
        tint: ((0.3, 0.3, 0.6), 0.25),
    }
}

fn panel(reduce: bool) -> Result<FeedPanel, String> {
    let panel = FeedPanel::new(
        main_thread()?,
        FeedParts {
            store: Box::new(SampleStore::with_notes(NOW)),
            taker_on: Box::new(|| true),
            remember_size: false,
            speaker: None,
        },
    );
    panel.set_invisible();
    panel.set_now(NOW);
    panel.set_reduce_motion(Some(reduce));
    // A fixed screen, so the places are the same with no window server.
    panel.set_screen(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(1440.0, 875.0),
    ));
    panel.set_button(button());
    panel.set_moon(figure());
    Ok(panel)
}

/// Tells `panel` what happened. A test that checks only the panel after it
/// needs no change.
fn tell(panel: &FeedPanel, happening: &Happening) -> Change {
    panel.tell(happening)
}

fn listening_parks_the_satellite_and_stopping_hides_it() -> Result<(), String> {
    let panel = panel(false)?;
    check(!panel.satellite_shows(), "the satellite starts hidden")?;
    let change = tell(&panel, &Happening::ListeningStarted);
    check(change.scene.held, "listening holds the satellite")?;
    check(
        panel.satellite_shows() && panel.stage() == Stage::Hidden && !panel.is_orbiting(),
        "the satellite shows by itself, parked",
    )?;
    check(
        !panel.is_polling() && panel.monitors() == 0,
        "a parked satellite runs no timer and no monitor",
    )?;
    let heard = tell(&panel, &Happening::Heard);
    check(heard.cues == [Cue::Ripple], "a partial ripples")?;
    let committed = tell(&panel, &Happening::Committed);
    check(committed.cues == [Cue::Spark], "a commit sends a spark")?;
    tell(&panel, &Happening::ListeningStopped);
    check(
        !panel.satellite_shows(),
        "with no motion to finish, the satellite hides at once",
    )?;
    check(
        tell(&panel, &Happening::Heard).cues.is_empty(),
        "a partial after the end shows nothing",
    )
}

fn the_figure_thinks_lands_and_settles() -> Result<(), String> {
    let panel = panel(false)?;
    tell(&panel, &Happening::ListeningStarted);
    check(
        panel.moon_mood() == Mood::Calm && panel.moon_drifts(),
        "a calm figure drifts slowly",
    )?;
    tell(&panel, &Happening::BatchSent);
    check(
        panel.moon_mood() == Mood::Busy && panel.moon_drifts(),
        "the agent works: the figure gains loops",
    )?;
    tell(&panel, &Happening::ListeningStopped);
    check(
        panel.satellite_shows(),
        "a batch in flight keeps the satellite after the user stops",
    )?;
    let landed = tell(
        &panel,
        &Happening::BatchWrote {
            notes: vec!["01J0000000000000000000NOTE".to_owned()],
        },
    );
    check(
        matches!(landed.cues.as_slice(), [Cue::Bloom { notes }] if notes.len() == 1),
        "a written note blooms",
    )?;
    check(panel.moon_mood() == Mood::Calm, "the figure calms down")?;
    check(
        panel.satellite_shows(),
        "the satellite lingers while the bloom plays",
    )?;
    panel.finish_linger();
    check(!panel.satellite_shows(), "then it hides")?;
    tell(&panel, &Happening::BatchSent);
    let nothing = tell(&panel, &Happening::BatchNothing);
    check(nothing.cues == [Cue::Settle], "nothing to keep settles")
}

fn a_failure_shows_a_dot_until_a_batch_lands() -> Result<(), String> {
    let panel = panel(false)?;
    tell(&panel, &Happening::ListeningStarted);
    tell(&panel, &Happening::BatchSent);
    tell(&panel, &Happening::BatchFailed);
    check(panel.moon_trouble(), "a failure shows the amber dot")?;
    check(panel.moon_mood() == Mood::Calm, "it stops thinking")?;
    tell(&panel, &Happening::BatchSent);
    check(
        panel.moon_trouble(),
        "the dot stays while the agent tries again",
    )?;
    tell(&panel, &Happening::BatchNothing);
    check(!panel.moon_trouble(), "a batch that ends well clears it")?;
    tell(&panel, &Happening::AgentPaused);
    check(panel.moon_trouble(), "a limit pause shows it too")?;
    tell(&panel, &Happening::AgentOff);
    check(!panel.moon_trouble(), "an agent that is off is no trouble")
}

fn reduce_motion_keeps_the_figure_still() -> Result<(), String> {
    let panel = panel(true)?;
    tell(&panel, &Happening::ListeningStarted);
    check(!panel.moon_drifts(), "a still figure does not drift")?;
    tell(&panel, &Happening::BatchSent);
    check(
        panel.moon_mood() == Mood::Busy && !panel.moon_drifts(),
        "busy shows a new figure, with no motion",
    )?;
    tell(&panel, &Happening::Committed);
    check(panel.motions() == 0, "no spark flies")?;
    tell(&panel, &Happening::Heard);
    check(panel.motions() == 0, "no ripple grows")
}

fn hover_while_listening_does_not_orbit_or_hide() -> Result<(), String> {
    let panel = panel(false)?;
    tell(&panel, &Happening::ListeningStarted);
    panel.button_hover(true, button());
    check(
        panel.stage() == Stage::Mini && !panel.is_orbiting(),
        "the orb stays parked while the user listens",
    )?;
    panel.button_hover(false, button());
    panel.finish_timers();
    check(
        panel.stage() == Stage::Hidden && panel.satellite_shows(),
        "after the hover the satellite stays",
    )?;
    check(
        panel.monitors() == 0 && !panel.is_polling(),
        "and its monitors and timer stop",
    )
}

/// The middle of `rect`.
fn middle(rect: NSRect) -> (f64, f64) {
    (
        rect.origin.x + rect.size.width / 2.0,
        rect.origin.y + rect.size.height / 2.0,
    )
}

/// The orb's middle, from the button's middle.
fn offset(panel: &FeedPanel, button: NSRect) -> (f64, f64) {
    let (ox, oy) = middle(panel.orb_frame());
    let (bx, by) = middle(button);
    (ox - bx, oy - by)
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.5
}

fn the_satellite_follows_a_moving_button() -> Result<(), String> {
    let panel = panel(false)?;
    panel.button_hover(true, button());
    check(panel.is_orbiting(), "the orb circles the button")?;
    let before = offset(&panel, button());
    let moved = NSRect::new(NSPoint::new(900.0, 420.0), button().size);
    panel.button_moved(moved);
    check(
        near(offset(&panel, moved), before),
        "a circling orb moves with the button, in the same call",
    )?;
    check(panel.is_orbiting(), "and keeps circling")?;
    let (wx, wy) = middle(panel.satellite_frame());
    let (bx, by) = middle(moved);
    check(
        // A window frame snaps to whole points.
        (wx - bx).abs() <= 1.0 && (wy - by).abs() <= 1.0,
        &format!(
            "the orbit's window is around the new place: {:?}",
            panel.satellite_frame()
        ),
    )?;
    panel.collapse();
    tell(&panel, &Happening::ListeningStarted);
    let parked = offset(&panel, moved);
    let left = NSRect::new(NSPoint::new(20.0, 420.0), button().size);
    panel.button_moved(left);
    let at_left = offset(&panel, left);
    check(
        at_left.0 > 0.0 && parked.0 < 0.0,
        &format!("at the left edge the orb parks on the right: {parked:?} then {at_left:?}"),
    )
}

fn the_full_feed_follows_a_moving_button() -> Result<(), String> {
    let panel = panel(false)?;
    panel.open();
    let before = panel.placed_frame();
    check(
        before.origin.x > 0.0 && before.origin.y > 0.0,
        &format!("the panel opens on the fixed screen: {before:?}"),
    )?;
    let moved = NSRect::new(NSPoint::new(1100.0, 250.0), button().size);
    panel.button_moved(moved);
    let after = panel.placed_frame();
    check(
        // The panel stays inside the screen, so only its side follows here.
        (after.origin.x - before.origin.x + 100.0).abs() < 0.5,
        &format!("the panel moves with the button: {before:?} then {after:?}"),
    )
}

fn the_sink_brings_happenings_to_the_main_thread() -> Result<(), String> {
    let panel = panel(false)?;
    let heard = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&heard);
    let sink = panel.sink(Box::new(move |happening, change| {
        log.borrow_mut()
            .push((happening.clone(), change.scene.held));
    }));
    let worker = Arc::clone(&sink);
    std::thread::spawn(move || {
        worker.tell(Happening::ListeningStarted);
        worker.tell(Happening::Committed);
    })
    .join()
    .map_err(|panic| format!("the worker thread failed: {panic:?}"))?;
    check(
        heard.borrow().is_empty(),
        "nothing runs on the worker thread",
    )?;
    NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.1));
    check(
        *heard.borrow()
            == [
                (Happening::ListeningStarted, true),
                (Happening::Committed, true),
            ],
        &format!("the main thread hears both, in order: {:?}", heard.borrow()),
    )?;
    check(panel.satellite_shows(), "and the satellite shows")
}
