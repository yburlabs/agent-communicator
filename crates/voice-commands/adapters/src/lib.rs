//! The I/O of the `voice-commands` module.
//!
//! This crate implements the traits of `voice-commands` with real files,
//! network, time and the environment.

mod audit;
mod dexter;

pub use audit::SqliteAudit;
pub use dexter::{Dexter, IDLE, Launch};
