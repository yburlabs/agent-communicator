//! The domain and use cases of the `{{project-name}}` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `{{project-name}}-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]
