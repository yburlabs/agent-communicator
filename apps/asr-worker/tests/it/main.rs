//! Integration tests of the worker with the real model.
//!
//! They need the models from `mise run models:fetch` and the macOS `say`
//! command, so `check:asr` runs them, not `check:test`.

mod recognition;
