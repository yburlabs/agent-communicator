//! The I/O of the `voice-commands` module.
//!
//! This crate implements the traits of `voice-commands` with real files,
//! network, time and the environment.

mod audit;
mod browser;
mod dexter;
mod meteo;
mod worker;

pub use audit::{FileSettings, SqliteAudit};
pub use browser::ChromeBrowser;
pub use dexter::{Dexter, IDLE, Launch};
pub use meteo::OpenMeteo;
pub use worker::Worker;
