//! The domain and use cases of the `button-look` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `button-look-adapters` implements.
//!
//! A look comes only from the installation key and the look
//! serial. No clock and no random source take part, so the same key and
//! serial always give the same look. No 2 serials below `LOOK_COUNT` give
//! the same look, and 2 neighbours always differ in hue, figure family and
//! loop kind.

#![forbid(unsafe_code)]

mod aurora;
mod color;
mod drift;
mod edge;
mod figure;
mod gradient;
mod look;
mod permute;
mod satellite;

pub use edge::{
    EDGE_DEPTH, EDGE_FRAMES, EDGE_POINTS, EDGE_SECONDS, edge, edge_frames, edge_radius,
};
pub use satellite::{FIGURE_SHARE, PLANET_POINTS, Satellite, satellite};

use button_look_contract::{ButtonLook, Color, Curve, LedgerError, LookKey, LookLedger};

/// How many serials have a unique look: about 1.1e17. A serial at or
/// above it repeats an earlier look, so `next_look` refuses it.
pub const LOOK_COUNT: u64 = look::LOOK_COUNT;

/// The look of `serial` for the installation with `key`. Below
/// `LOOK_COUNT`, no 2 serials give the same look.
#[must_use]
pub fn look_for(key: LookKey, serial: u64) -> ButtonLook {
    look::look_for(key, serial)
}

/// `count` points of `curve` at each of `morphs`: 0 is the rest shape
/// (`Span::from`) and 1 the far shape (`Span::to`). The curve is closed,
/// so the point after the last one is the first one.
///
/// Every point is inside the unit circle, with y up, and the widest point
/// of each frame is at 0.97. Every frame has the same number of points,
/// so Core Animation can morph from any frame to any other.
#[must_use]
pub fn figure_frames(curve: &Curve, morphs: &[f64], count: usize) -> Vec<Vec<(f64, f64)>> {
    figure::frames(curve, morphs, count)
}

/// The figure that follows `previous` on hover, at `step` of the look
/// `serial`, and the morph at which to show it, 0 to 1.
///
/// Its family always differs from the family of `previous`, and its
/// parameters come from a hash of the serial and the step. The same
/// arguments always give the same figure.
#[must_use]
pub fn next_figure(previous: &Curve, serial: u64, step: u64) -> (Curve, f64) {
    figure::next(previous, serial, step)
}

/// `color` with its `OKLCH` hue turned by `degrees`. The lightness stays,
/// and the chroma shrinks only if the new hue has less sRGB gamut.
#[must_use]
pub fn rotated(color: Color, degrees: f64) -> Color {
    drift::rotated(color, degrees)
}

/// The 9 frames of one `LoopKind::HueDrift` cycle.
///
/// Frame `k` has the stops turned by `amplitude` times `sin(k * 45°)`. For
/// the hover stops and the amplitude of a look, the hover line keeps a
/// contrast of at least 3:1 to each stop in every frame.
#[must_use]
pub fn hue_drift_frames(stops: &[Color; 3], amplitude: f64) -> [[Color; 3]; 9] {
    drift::frames(stops, amplitude)
}

/// `N` colors in `OKLCH` along the path stop 0, stop 1, stop 2.
///
/// Draw a gradient with these colors, not with the 3 stops: Core
/// Animation blends in sRGB, where far hues meet in mud. Lightness and
/// chroma run in a line, and the hue takes the shorter arc. About 7
/// colors are enough.
#[must_use]
pub fn gradient_colors<const N: usize>(stops: &[Color; 3]) -> [Color; N] {
    gradient::colors(stops)
}

/// Take the next serial from the ledger and return its look.
///
/// # Errors
///
/// Returns the ledger's error if it cannot give a serial, and
/// `LedgerError::Exhausted` from serial `LOOK_COUNT` on.
pub fn next_look(ledger: &mut dyn LookLedger) -> Result<ButtonLook, LedgerError> {
    let serial = ledger.take_next()?;
    if serial >= LOOK_COUNT {
        return Err(LedgerError::Exhausted);
    }
    Ok(look_for(ledger.key(), serial))
}
