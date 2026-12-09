//! The domain and use cases of the `button-look` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `button-look-adapters` implements.
//!
//! The look of a click comes only from the installation key and the click
//! serial. No clock and no random source take part, so the same key and
//! serial always give the same look. No 2 serials give the same look, and
//! 2 neighbours always differ in hue, symbol and loop kind.

mod color;
mod drift;
mod look;
mod permute;
mod symbols;

use button_look_contract::{ButtonLook, Color, LedgerError, LookKey, LookLedger};

/// The look of `serial` for the installation with `key`.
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

/// Take the next serial from the ledger and return its look.
///
/// # Errors
///
/// Returns the ledger's error if it cannot give a serial.
pub fn next_look(ledger: &mut dyn LookLedger) -> Result<ButtonLook, LedgerError> {
    let serial = ledger.take_next()?;
    Ok(look_for(ledger.key(), serial))
}
