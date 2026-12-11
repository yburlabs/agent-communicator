//! The I/O of the `model-registry` module.
//!
//! This crate reads the catalog (`models.toml`) and installs models: the
//! `Download` backend runs `curl`, checks each SHA-256 and unpacks the files.
//! [`Registry`] implements `ModelStore`.

// An adapters crate has no `#![forbid(unsafe_code)]`: it may need unsafe code.

mod catalog;
mod download;
mod registry;

pub use catalog::parse;
pub use download::Tools;
pub use registry::Registry;
