//! The I/O of the `speech-out` module.
//!
//! This crate implements the [`speech_out_contract::Speaker`] port. A speech
//! worker process makes the sound, with no network and no files, and the
//! speaker plays it. The bytes between them are in [`framing`] and do not
//! name an engine, so a new engine is a new worker with no change here.

mod apple;
mod apple_sys;
mod catalog;
mod extra;
pub mod framing;
mod packs;
mod playback;
mod resample;
mod serve;
mod speaker;
mod switch;

pub use apple::AppleSpeaker;
pub use catalog::{VoiceSource, load_voices, parse_voices};
pub use extra::{ExtraSpeaker, Files, PackSpeaker, PackSpec};
pub use packs::{Pack, PackState, Packs, RemoteFile, Source, Unpack};
pub use serve::{VoiceHost, serve};
pub use speaker::{ProcessSpeaker, SpeakerConfig};
pub use switch::{ChoiceStore, EngineSwitch};
