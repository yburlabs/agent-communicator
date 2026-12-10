//! The I/O of the `button-look` module.
//!
//! This crate implements the traits of `button-look` with real I/O. Each
//! kind of I/O has its own module: `ledger` keeps the click counter and the
//! key in a file.

pub mod appkit;
mod ledger;

pub use ledger::FileLedger;
