//! The I/O of the `button-look` module.
//!
//! This crate implements the traits of `button-look` with real I/O. Each
//! kind of I/O has its own module: `ledger` keeps the click counter and the
//! key in a file, and `identity` reads the bundle id of the running app.

pub mod appkit;
mod identity;
mod ledger;

pub use identity::{DEV_APP_ID, RELEASE_APP_ID, app_id};
pub use ledger::FileLedger;
