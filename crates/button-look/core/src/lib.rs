//! The domain and use cases of the `button-look` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `button-look-adapters` implements.
//!
//! The look of a click comes only from the installation key and the click
//! serial. No clock and no random source take part, so the same key and
//! serial always give the same look. No 2 serials below `LOOK_COUNT` give
//! the same look, and 2 neighbours always differ in hue, symbol and loop
//! kind.

#![forbid(unsafe_code)]

mod color;
mod drift;
mod gradient;
mod look;
mod permute;
mod symbols;

use button_look_contract::{ButtonLook, Color, LedgerError, LookKey, LookLedger};

/// How many serials have a unique look: about 1.1e17. A serial at or
/// above it repeats an earlier look, so `next_look` refuses it.
pub const LOOK_COUNT: u64 = look::LOOK_COUNT;

/// The look of `serial` for the installation with `key`. Below
/// `LOOK_COUNT`, no 2 serials give the same look.
#[must_use]
pub fn look_for(key: LookKey, serial: u64) -> ButtonLook {
    look::look_for(key, serial)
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
/// the hover stops and the amplitude of a look, the hover glyph keeps a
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
