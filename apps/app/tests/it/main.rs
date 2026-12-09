//! Integration tests that run the whole product.
//!
//! `AppKit` runs only on the main thread. This binary uses libtest-mimic with
//! one thread instead of libtest, so each test runs on the main thread.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use button_look_adapters::FileLedger;
use button_look_contract::LedgerError;
use libtest_mimic::{Arguments, Failed, Trial};

fn main() -> ExitCode {
    let mut args = Arguments::from_args();
    args.test_threads = Some(1);
    let trials = vec![
        Trial::test(
            "run::snapshot_writes_the_states",
            snapshot_writes_the_states,
        ),
        Trial::test(
            "run::snapshot_writes_each_serial",
            snapshot_writes_each_serial,
        ),
        Trial::test("run::wrong_arguments_fail", wrong_arguments_fail),
        Trial::test("run::self_test_passes", self_test_passes),
        Trial::test("run::a_second_copy_hands_over", a_second_copy_hands_over),
    ];
    libtest_mimic::run(&args, trials).exit_code()
}

/// A fresh folder for one test.
fn folder(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("agent-communicator-{name}-{}", std::process::id()))
}

fn run(args: &[&str], ledger: Result<FileLedger, LedgerError>) -> ExitCode {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    app::run_with(&args, ledger)
}

fn all_files(dir: &Path, names: &[&str]) -> bool {
    names.iter().all(|name| dir.join(name).is_file())
}

fn snapshot_writes_the_states() -> Result<(), Failed> {
    let dir = folder("states");
    let code = run(
        &["--snapshot", &dir.display().to_string()],
        Err(LedgerError::new("no ledger")),
    );
    let written = all_files(&dir, &["rest.png", "hover.png", "after-click.png"]);
    std::fs::remove_dir_all(&dir)?;
    if code == ExitCode::SUCCESS && written {
        Ok(())
    } else {
        Err("the snapshot did not write 3 states".into())
    }
}

fn snapshot_writes_each_serial() -> Result<(), Failed> {
    let dir = folder("serials");
    let ledger_dir = folder("ledger");
    let ledger = FileLedger::open(&ledger_dir);
    let code = run(
        &[
            "--snapshot",
            &dir.display().to_string(),
            "--serials",
            "3..5",
        ],
        ledger,
    );
    let written = all_files(
        &dir,
        &["3-rest.png", "3-hover.png", "4-rest.png", "4-hover.png"],
    );
    std::fs::remove_dir_all(&dir)?;
    std::fs::remove_dir_all(&ledger_dir)?;
    if code == ExitCode::SUCCESS && written {
        Ok(())
    } else {
        Err("the snapshot did not write each serial".into())
    }
}

fn wrong_arguments_fail() -> Result<(), Failed> {
    let bad_flag = run(&["--nope"], Err(LedgerError::new("no ledger")));
    let bad_range = run(
        &["--snapshot", "unused", "--serials", "9..1"],
        Err(LedgerError::new("no ledger")),
    );
    if bad_flag == ExitCode::FAILURE && bad_range == ExitCode::FAILURE {
        Ok(())
    } else {
        Err("wrong arguments must fail".into())
    }
}

fn self_test_passes() -> Result<(), Failed> {
    if run(&["--self-test"], Err(LedgerError::new("unused"))) == ExitCode::SUCCESS {
        Ok(())
    } else {
        Err("the self-test failed".into())
    }
}

fn a_second_copy_hands_over() -> Result<(), Failed> {
    if run(&[], Err(LedgerError::InUse)) == ExitCode::SUCCESS {
        Ok(())
    } else {
        Err("a second copy did not end at once with success".into())
    }
}
