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
mod look;
mod permute;
mod symbols;

use button_look_contract::{ButtonLook, LedgerError, LookKey, LookLedger};

/// The look of `serial` for the installation with `key`.
#[must_use]
pub fn look_for(key: LookKey, serial: u64) -> ButtonLook {
    look::look_for(key, serial)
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
