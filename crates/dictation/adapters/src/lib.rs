//! The I/O of the `dictation` module.
//!
//! This crate implements the traits of `dictation` with real files,
//! processes and devices. A speech engine runs in its own process, the
//! worker. The app and the worker talk over the pipes in [`framing`]; the
//! messages are in [`wire`].

mod file_source;
pub mod framing;
mod process;
pub mod wire;
mod worker;

pub use file_source::FileAudioSource;
pub use process::ProcessRecognizer;
pub use worker::{Engine, serve};
