//! Event logs, so a person or a tool can match the screen to the serials.
//!
//! Each mouse press and click goes to the unified log with `NSLog`, which
//! `log stream` shows. With `--trace`, every hover, click and look also goes
//! to stderr.
#![expect(
    unsafe_code,
    reason = "NSLog is a C variadic function with no binding in objc2-foundation"
)]

use std::io::Write as _;

use objc2_foundation::{NSString, ns_string};

unsafe extern "C" {
    /// Foundation's logger. The format must take exactly the arguments given.
    fn NSLog(format: &NSString, ...);
}

/// Writes `message` to the unified log, and also to stderr if `trace`.
pub(crate) fn event(message: &str, trace: bool) {
    let text = NSString::from_str(message);
    // SAFETY: the format "%@" takes exactly one object, and `text` is one.
    unsafe { NSLog(ns_string!("AgentCommunicator: %@"), &*text) };
    if trace {
        detail(message, true);
    }
}

/// Writes `message` to stderr if `trace`, and nowhere else.
pub(crate) fn detail(message: &str, trace: bool) {
    if trace {
        // A trace line is only a help; a closed stderr must not stop the app.
        let _ignored: std::io::Result<()> = writeln!(std::io::stderr(), "trace: {message}");
    }
}
