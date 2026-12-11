//! The I/O of the `dictation` module.
//!
//! This crate implements the traits of `dictation` with real files,
//! processes and devices. A speech engine runs in its own process, the
//! worker. The app and the worker talk over the pipes in [`framing`]; the
//! messages are in [`wire`].

mod capture;
mod changes;
mod file_source;
pub mod framing;
mod microphone;
mod process;
mod process_tap;
mod resample;
mod transport;
pub mod wire;
mod worker;

pub use capture::{CpalAudioSource, available_channels};
pub use changes::AudioChanges;
pub use file_source::FileAudioSource;
pub use process::ProcessRecognizer;
pub use process_tap::set_log as set_tap_log;
pub use worker::{Engine, serve};
