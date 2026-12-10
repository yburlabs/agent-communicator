//! The public contract of the `agent-gateway` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::fmt;

/// How many items a call returns when the agent gives no limit.
pub const DEFAULT_LIMIT: usize = 50;
/// The most items one call returns.
pub const MAX_LIMIT: usize = 200;
/// The longest time in seconds that `wait_for_transcripts` waits.
pub const MAX_WAIT_SECONDS: u64 = 55;

/// Why a gateway call failed. The text goes to the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewayError {
    /// What went wrong and what to change.
    pub reason: String,
}

impl fmt::Display for GatewayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for GatewayError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_error_shows_its_reason() {
        let error = GatewayError {
            reason: "bad".to_owned(),
        };
        assert_eq!(error.to_string(), "bad", "reason");
    }
}
