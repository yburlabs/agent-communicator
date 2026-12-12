//! The satellite shows the app's work: listening, the agent's batches and
//! how they end, and it follows the button when the button moves.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use libtest_mimic::Trial;
use notes_feed::{Change, Cue, Mood};
use notes_feed_adapters::appkit::{FeedPanel, FeedParts, Stage, main_thread};
use notes_feed_adapters::sample::SampleStore;
use notes_feed_contract::{Happening, SatelliteLook, Shed};
use objc2_foundation::{NSDate, NSPoint, NSRect, NSRunLoop, NSSize};

use crate::{check, trial};

/// 2026-12-10 13:00 in Berlin.
const NOW: i64 = 1_796_904_000_000;

pub(crate) fn trials() -> Vec<Trial> {
    vec![
        trial(
            "listening_shows_the_satellite_and_stopping_hides_it",
            listening_shows_the_satellite_and_stopping_hides_it,
        ),
        trial(
            "the_figure_sheds_each_pulse_in_step",
            the_figure_sheds_each_pulse_in_step,
        ),
        trial(
            "the_beat_quickens_lands_and_settles",
            the_beat_quickens_lands_and_settles,
        ),
        trial(
            "a_failure_shows_a_dot_until_a_batch_lands",
            a_failure_shows_a_dot_until_a_batch_lands,
        ),
        trial(
            "reduce_motion_keeps_the_satellite_still",
            reduce_motion_keeps_the_satellite_still,
        ),
        trial(
            "hover_while_listening_lets_the_pointer_catch_the_orb",
            hover_while_listening_lets_the_pointer_catch_the_orb,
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

/// A look with a loop of 1.8 s, so the beat takes 1.8 s.
fn look() -> SatelliteLook {
    SatelliteLook {
        colors: vec![(0.5, 0.5, 0.8), (0.55, 0.5, 0.8), (0.6, 0.5, 0.8)],
        pulse_colors: vec![(0.6, 0.6, 0.95), (0.7, 0.6, 0.95), (0.8, 0.6, 0.95)],
        angle_deg: 30.0,
        tint_alpha: 0.25,
        line: (1.0, 1.0, 1.0),
        shadow: ((0.1, 0.1, 0.2), 0.3, 0.1),
        loop_seconds: 1.8,
        planet: Vec::new(),
        planet_line_width: 0.06,
        figure_reach: 0.5,
        edge: (0..3)
            .map(|frame| {
                (0..24)
                    .map(|point| {
                        let angle = f64::from(point) * core::f64::consts::TAU / 24.0;
                        let radius =
                            0.02f64.mul_add(3.0f64.mul_add(angle, f64::from(frame)).sin(), 0.97);
                        (radius * angle.cos(), radius * angle.sin())
                    })
                    .collect()
            })
            .collect(),
        edge_seconds: 18.0,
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
    panel.set_satellite_look(look());
    Ok(panel)
}

/// Tells `panel` what happened. A test that checks only the panel after it
/// needs no change.
fn tell(panel: &FeedPanel, happening: &Happening) -> Change {
    panel.tell(happening)
}

fn listening_shows_the_satellite_and_stopping_hides_it() -> Result<(), String> {
    let panel = panel(false)?;
    check(!panel.satellite_shows(), "the satellite starts hidden")?;
    let change = tell(&panel, &Happening::ListeningStarted);
    check(change.scene.held, "listening holds the satellite")?;
    check(
        panel.satellite_shows() && panel.stage() == Stage::Hidden && panel.is_orbiting(),
        "the satellite shows by itself and circles the button",
    )?;
    check(
        panel
            .satellite_beat()
            .is_some_and(|beat| (beat - 1.8).abs() < 1e-9),
        &format!("it beats with the button: {:?}", panel.satellite_beat()),
    )?;
    check(
        !panel.is_polling() && panel.monitors() == 0,
        "a satellite by itself runs no timer and no monitor",
    )?;
    let heard = tell(&panel, &Happening::Heard);
    check(heard.cues == [Cue::Ripple], "new words send a faint pulse")?;
    let committed = tell(&panel, &Happening::Committed);
    check(
        committed.cues == [Cue::Spark],
        "a turn sends a bright pulse",
    )?;
    tell(&panel, &Happening::ListeningStopped);
    check(
        !panel.satellite_shows() && panel.satellite_beat().is_none(),
        "with no motion to finish, the satellite hides at once and stops its beat",
    )?;
    check(
        tell(&panel, &Happening::Heard).cues.is_empty(),
        "a partial after the end shows nothing",
    )
}

/// Keeps each shed that `panel` asks of the button's figure.
fn sheds(panel: &FeedPanel) -> Rc<RefCell<Vec<Shed>>> {
    let kept = Rc::new(RefCell::new(Vec::new()));
    let keep = Rc::clone(&kept);
    panel.set_on_shed(Box::new(move |shed| keep.borrow_mut().push(shed)));
    kept
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn the_figure_sheds_each_pulse_in_step() -> Result<(), String> {
    let panel = panel(false)?;
    let kept = sheds(&panel);
    tell(&panel, &Happening::ListeningStarted);
    let beat = kept.borrow().last().copied();
    check(
        matches!(beat, Some(Shed::Beat { every, rise, strength, .. })
            if same(every, 1.8) && same(rise, 0.12 * 1.8) && same(strength, 0.5)),
        &format!("the figure throbs at each beat: {beat:?}"),
    )?;
    let before = panel.motions();
    tell(&panel, &Happening::Committed);
    check(
        panel.motions() == before + 2,
        &format!(
            "a turn's packet flies and lands: {}",
            panel.motions() - before
        ),
    )?;
    let turn = kept.borrow().last().copied();
    check(
        matches!(turn, Some(Shed::Once { rise, strength, .. })
            if same(rise, 0.12) && same(strength, 1.0)),
        &format!("the figure throbs hard as it sheds it: {turn:?}"),
    )?;
    tell(&panel, &Happening::Heard);
    let small = kept.borrow().last().copied();
    check(
        panel.motions() == before + 4
            && matches!(small, Some(Shed::Once { strength, .. }) if same(strength, 0.25)),
        &format!("new words shed a small pulse with a light throb: {small:?}"),
    )?;
    tell(&panel, &Happening::BatchSent);
    let busy = kept.borrow().last().copied();
    check(
        matches!(busy, Some(Shed::Beat { every, .. }) if same(every, 0.9)),
        &format!("a busy agent sheds twice as fast: {busy:?}"),
    )?;
    tell(&panel, &Happening::BatchNothing);
    tell(&panel, &Happening::ListeningStopped);
    panel.finish_linger();
    check(
        kept.borrow().last() == Some(&Shed::Stop),
        "the throbs stop as the satellite hides",
    )
}

fn the_beat_quickens_lands_and_settles() -> Result<(), String> {
    let panel = panel(false)?;
    tell(&panel, &Happening::ListeningStarted);
    check(panel.satellite_mood() == Mood::Calm, "it starts calm")?;
    tell(&panel, &Happening::BatchSent);
    check(
        panel.satellite_mood() == Mood::Busy
            && panel
                .satellite_beat()
                .is_some_and(|beat| (beat - 0.9).abs() < 1e-9),
        &format!(
            "the agent works: the beat is twice as fast: {:?}",
            panel.satellite_beat()
        ),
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
    check(panel.satellite_mood() == Mood::Calm, "the beat calms down")?;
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
    check(panel.satellite_trouble(), "a failure shows the amber dot")?;
    check(panel.satellite_mood() == Mood::Calm, "it stops thinking")?;
    tell(&panel, &Happening::BatchSent);
    check(
        panel.satellite_trouble(),
        "the dot stays while the agent tries again",
    )?;
    tell(&panel, &Happening::BatchNothing);
    check(
        !panel.satellite_trouble(),
        "a batch that ends well clears it",
    )?;
    tell(&panel, &Happening::AgentPaused);
    check(panel.satellite_trouble(), "a limit pause shows it too")?;
    tell(&panel, &Happening::AgentOff);
    check(
        !panel.satellite_trouble(),
        "an agent that is off is no trouble",
    )
}

fn reduce_motion_keeps_the_satellite_still() -> Result<(), String> {
    let panel = panel(true)?;
    tell(&panel, &Happening::ListeningStarted);
    check(
        panel.satellite_shows() && !panel.is_orbiting() && panel.satellite_beat().is_none(),
        "a still satellite neither circles nor beats",
    )?;
    tell(&panel, &Happening::BatchSent);
    check(
        panel.satellite_mood() == Mood::Busy && panel.satellite_beat().is_none(),
        "busy, with no motion",
    )?;
    tell(&panel, &Happening::Committed);
    check(panel.motions() == 0, "no pulse flies")?;
    tell(&panel, &Happening::Heard);
    check(panel.motions() == 0, "no faint pulse either")?;
    tell(&panel, &Happening::BatchWrote { notes: Vec::new() });
    check(panel.motions() == 0, "a bloom is only a tint")?;
    let kept = sheds(&panel);
    tell(&panel, &Happening::Committed);
    check(
        kept.borrow().iter().all(|shed| matches!(shed, Shed::Stop)),
        &format!("the figure never throbs: {:?}", kept.borrow()),
    )
}

fn hover_while_listening_lets_the_pointer_catch_the_orb() -> Result<(), String> {
    let panel = panel(false)?;
    tell(&panel, &Happening::ListeningStarted);
    panel.button_hover(true, button());
    check(
        panel.stage() == Stage::Mini && panel.is_orbiting(),
        "the orb circles while the pointer is on the button",
    )?;
    panel.button_hover(false, button());
    check(
        !panel.is_orbiting() && panel.satellite_beat().is_some(),
        "off the button it rests, so the pointer can catch it, and still beats",
    )?;
    panel.finish_timers();
    check(
        panel.stage() == Stage::Hidden && panel.satellite_shows() && panel.is_orbiting(),
        "after the hover the satellite stays and circles again",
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
    // Under Reduce Motion the satellite rests, so it parks again.
    let still = self::panel(true)?;
    still.button_moved(moved);
    tell(&still, &Happening::ListeningStarted);
    let parked = offset(&still, moved);
    let left = NSRect::new(NSPoint::new(20.0, 420.0), button().size);
    still.button_moved(left);
    let at_left = offset(&still, left);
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
