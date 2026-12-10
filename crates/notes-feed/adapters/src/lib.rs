//! The I/O of the `notes-feed` module.
//!
//! This crate implements the traits of `notes-feed` with real files,
//! network, time and the environment. `appkit` holds the feed panel: a
//! small glass satellite that circles the button and expands into the full
//! feed, and the global shortcut that opens it. `sample` holds fixed notes
//! for snapshots and tests.

pub mod appkit;
pub mod sample;
