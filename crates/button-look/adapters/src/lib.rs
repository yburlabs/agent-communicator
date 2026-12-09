//! The I/O of the `button-look` module.
//!
//! This crate implements the traits of `button-look` with real files,
//! network, time and the environment. Each kind of I/O has its own module.

pub mod appkit;
mod ledger;

pub use ledger::FileLedger;
