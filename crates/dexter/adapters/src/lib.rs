//! The I/O of the `dexter` module.
//!
//! This crate implements the traits of `dexter-contract` with a sandboxed
//! worker process.

mod dexter;

pub use dexter::{Dexter, IDLE, Launch};
