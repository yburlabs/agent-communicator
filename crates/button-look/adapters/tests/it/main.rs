//! Integration tests that build the `AppKit` shell.
//!
//! `AppKit` runs only on the main thread. This binary uses libtest-mimic with
//! one thread instead of libtest, so each test runs on the main thread.

mod button;
mod looks;
mod snapshot;

use std::process::ExitCode;

use libtest_mimic::{Arguments, Trial};

fn main() -> ExitCode {
    let mut args = Arguments::from_args();
    args.test_threads = Some(1);
    let mut trials = button::trials();
    trials.extend(snapshot::trials());
    libtest_mimic::run(&args, trials).exit_code()
}

/// Wraps a test function as a trial with its name.
fn trial(name: &'static str, test: fn() -> Result<(), String>) -> Trial {
    Trial::test(name, move || test().map_err(Into::into))
}

/// Fails with `message` unless `condition` holds.
fn check(condition: bool, message: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message.to_owned())
    }
}
