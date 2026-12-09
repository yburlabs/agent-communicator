//! Integration tests that run the whole product.
//!
//! `AppKit` runs only on the main thread. This binary uses libtest-mimic with
//! one thread instead of libtest, so each test runs on the main thread.

use std::process::ExitCode;

use libtest_mimic::{Arguments, Failed, Trial};

fn main() -> ExitCode {
    let mut args = Arguments::from_args();
    args.test_threads = Some(1);
    let trials = vec![
        Trial::test("run::snapshot_writes_pngs", snapshot_writes_pngs),
        Trial::test("run::wrong_arguments_fail", wrong_arguments_fail),
    ];
    libtest_mimic::run(&args, trials).exit_code()
}

fn snapshot_writes_pngs() -> Result<(), Failed> {
    let dir = std::env::temp_dir().join(format!("agent-communicator-app-{}", std::process::id()));
    let code = app::run_with(&["--snapshot".to_owned(), dir.display().to_string()]);
    let written = ["rest.png", "hover.png", "after-click.png"]
        .iter()
        .all(|name| dir.join(name).is_file());
    std::fs::remove_dir_all(&dir)?;
    if code == ExitCode::SUCCESS && written {
        Ok(())
    } else {
        Err("the snapshot did not write 3 PNG files".into())
    }
}

fn wrong_arguments_fail() -> Result<(), Failed> {
    if app::run_with(&["--nope".to_owned()]) == ExitCode::FAILURE {
        Ok(())
    } else {
        Err("an unknown argument must fail".into())
    }
}
