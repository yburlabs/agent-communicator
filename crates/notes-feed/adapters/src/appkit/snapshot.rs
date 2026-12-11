//! Draws the feed panel to PNG files in light and dark mode, so a person
//! or a test can see it with no screen. Liquid Glass does not draw
//! offscreen, so the snapshots show the solid backdrop of Reduce
//! Transparency in its place.

use std::path::{Path, PathBuf};

use objc2::MainThreadMarker;
use objc2_foundation::{NSPoint, NSRect, NSSize};

use notes_feed::{Emit, kind_style};
use notes_feed_contract::{Happening, SatelliteLook};

use super::art::Pose;
use super::panel::{FeedPanel, FeedParts};
use super::widgets::tint_color;
use std::sync::Arc;

use speech_out_contract::{Speaker, SpeechEvent};

use crate::sample::{SampleSpeaker, SampleStore};

/// 2026-12-10 13:00 in Berlin, so the snapshots never change.
const NOW: i64 = 1_796_904_000_000;

/// The glass circle of a button at the right edge of the screen, as the app
/// places it, at its real size.
const fn button() -> NSRect {
    NSRect::new(NSPoint::new(1360.0, 300.0), NSSize::new(60.0, 60.0))
}

fn panel(mtm: MainThreadMarker, store: SampleStore, taker_on: bool, dark: bool) -> FeedPanel {
    panel_with(mtm, store, taker_on, dark, None)
}

fn panel_with(
    mtm: MainThreadMarker,
    store: SampleStore,
    taker_on: bool,
    dark: bool,
    speaker: Option<Arc<SampleSpeaker>>,
) -> FeedPanel {
    let panel = FeedPanel::new(
        mtm,
        FeedParts {
            store: Box::new(store),
            taker_on: Box::new(move || taker_on),
            remember_size: false,
            speaker: speaker.map(|speaker| -> Arc<dyn Speaker> { speaker }),
        },
    );
    panel.set_invisible();
    panel.set_now(NOW);
    panel.set_dark(Some(dark));
    panel.use_solid_fill(true);
    panel
}

fn write(panel: &FeedPanel, dir: &Path, name: &str) -> Result<PathBuf, String> {
    let png = panel
        .render_png()
        .ok_or_else(|| format!("AppKit cannot draw {name}"))?;
    let path = dir.join(format!("{name}.png"));
    std::fs::write(&path, png)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    Ok(path)
}

/// Writes the snapshots of the feed into `dir`, in light and dark mode.
///
/// They show the satellite, the feed, the dash under the pointer, an
/// expanded note while another plays, a search, and the satellite and the
/// feed with no notes and the note taker off.
///
/// # Errors
///
/// Gives an error if it is not on the main thread, if `AppKit` cannot draw
/// the panel or if a file cannot be written.
pub fn snapshot_feed(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mtm = super::main_thread()?;
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let mut paths = Vec::new();
    for (dark, mode) in [(false, "light"), (true, "dark")] {
        let speaker = Arc::new(SampleSpeaker::default());
        let feed = panel_with(
            mtm,
            SampleStore::with_notes(NOW),
            true,
            dark,
            Some(Arc::clone(&speaker)),
        );
        feed.button_hover(true, button());
        paths.push(write(&feed, dir, &format!("feed-satellite-{mode}"))?);
        feed.open();
        paths.push(write(&feed, dir, &format!("feed-full-{mode}"))?);
        feed.hover_dash(true);
        paths.push(write(&feed, dir, &format!("feed-dash-{mode}"))?);
        feed.hover_dash(false);
        if !feed.click_play(1) {
            return Err("the sample card has no play button".to_owned());
        }
        speaker.send(SpeechEvent::Sentence { index: 1, count: 3 });
        feed.drain_speech();
        feed.click_card(0);
        if !feed.click_in_card(0, "Источник") {
            return Err("the sample card has no «Источник» button".to_owned());
        }
        paths.push(write(&feed, dir, &format!("feed-expanded-{mode}"))?);
        feed.search("релиз");
        paths.push(write(&feed, dir, &format!("feed-search-{mode}"))?);
        feed.collapse();
        let off = panel(mtm, SampleStore::empty(), false, dark);
        off.button_hover(true, button());
        paths.push(write(&off, dir, &format!("feed-satellite-empty-{mode}"))?);
        off.open();
        paths.push(write(&off, dir, &format!("feed-off-{mode}"))?);
        off.collapse();
    }
    Ok(paths)
}

/// Tells `feed` what happened, and fails if the satellite shows nothing.
fn act(feed: &FeedPanel, happening: &Happening) -> Result<(), String> {
    let change = feed.tell(happening);
    if change.scene.held || change.scene.trouble || !change.cues.is_empty() {
        Ok(())
    } else {
        Err(format!("the satellite shows nothing for {happening:?}"))
    }
}

/// Writes the satellite in each state of the app's work into `dir`, in
/// light and dark mode, with the colors and the tempo of `look`.
///
/// The motions are frame sequences:
/// - `satellite-cycle-01` to `-12`: one pulse of the beat, from the shed to
///   the landing. The figure throbs and a packet peels off its line, runs
///   out through the glass, flashes on its edge, flies to the orb and
///   enters it: a ring opens around the mark and the glass glows.
/// - `satellite-turn-1` to `-4`: the big pulse of a turn.
/// - `satellite-heard-1` to `-3`: a small pulse for new words.
/// - `satellite-note-1` to `-4`: a pulse in the color of an idea, which
///   blooms.
///
/// The states are `satellite-rest`, `satellite-busy`, `satellite-settle`,
/// `satellite-trouble` and `satellite-still`, under Reduce Motion.
///
/// # Errors
///
/// Gives an error if it is not on the main thread, if `AppKit` cannot draw
/// the satellite or if a file cannot be written.
pub fn snapshot_satellite(dir: &Path, look: &SatelliteLook) -> Result<Vec<PathBuf>, String> {
    let mtm = super::main_thread()?;
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let mut paths = Vec::new();
    for (dark, mode) in [(false, "light"), (true, "dark")] {
        let feed = panel(mtm, SampleStore::with_notes(NOW), true, dark);
        feed.set_satellite_look(look.clone());
        feed.set_button(button());
        let mut shot = |name: &str| -> Result<(), String> {
            paths.push(write(&feed, dir, &format!("satellite-{name}-{mode}"))?);
            Ok(())
        };
        act(&feed, &Happening::ListeningStarted)?;
        shot("rest")?;
        let cycle = [
            0.03, 0.07, 0.12, 0.17, 0.22, 0.27, 0.33, 0.4, 0.47, 0.53, 0.64, 0.8,
        ];
        for (step, p) in cycle.into_iter().enumerate() {
            feed.pose(&Pose::Shed(Emit::Beat, p, None));
            shot(&format!("cycle-{:02}", step + 1))?;
        }
        for (step, p) in [0.12, 0.28, 0.42, 0.68].into_iter().enumerate() {
            feed.pose(&Pose::Shed(Emit::Turn, p, None));
            shot(&format!("turn-{}", step + 1))?;
        }
        for (step, p) in [0.12, 0.3, 0.45].into_iter().enumerate() {
            feed.pose(&Pose::Shed(Emit::Heard, p, None));
            shot(&format!("heard-{}", step + 1))?;
        }
        feed.clear_poses();
        act(&feed, &Happening::BatchSent)?;
        feed.pose(&Pose::Shed(Emit::Beat, 0.4, None));
        shot("busy")?;
        act(&feed, &Happening::BatchWrote { notes: Vec::new() })?;
        let idea = tint_color(kind_style("idea").tint);
        for (step, p) in [0.12, 0.4, 0.66, 0.85].into_iter().enumerate() {
            feed.pose(&Pose::Shed(Emit::Note, p, Some(idea.clone())));
            shot(&format!("note-{}", step + 1))?;
        }
        feed.pose(&Pose::Settle(0.4));
        shot("settle")?;
        feed.clear_poses();
        act(&feed, &Happening::BatchFailed)?;
        shot("trouble")?;
        let still = panel(mtm, SampleStore::with_notes(NOW), true, dark);
        still.set_reduce_motion(Some(true));
        still.set_satellite_look(look.clone());
        still.set_button(button());
        act(&still, &Happening::ListeningStarted)?;
        act(&still, &Happening::BatchSent)?;
        paths.push(write(&still, dir, &format!("satellite-still-{mode}"))?);
    }
    Ok(paths)
}
