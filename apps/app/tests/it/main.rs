//! Integration tests that run the whole product.
//!
//! `AppKit` runs only on the main thread. This binary uses libtest-mimic with
//! one thread instead of libtest, so each test runs on the main thread.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use app::Ledgers;
use button_look_adapters::FileLedger;
use button_look_contract::{LedgerError, LookKey};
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

/// The app id of the test ledgers. No app has it, so a hand-over never
/// brings the user's own copy forward.
const NO_SUCH_APP: &str = "com.example.no-such-app";

/// A fresh folder for one test.
fn folder(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("agent-communicator-{name}-{}", std::process::id()))
}

/// A ledger in a test folder.
struct At(PathBuf);

impl Ledgers for At {
    fn open(&self) -> Result<FileLedger, LedgerError> {
        FileLedger::open(&self.0)
    }

    fn read_key(&self) -> Result<Option<LookKey>, LedgerError> {
        FileLedger::read_key(&self.0)
    }

    fn app_id(&self) -> String {
        NO_SUCH_APP.to_owned()
    }
}

/// A ledger that always fails with its error.
struct Failing(LedgerError);

impl Ledgers for Failing {
    fn open(&self) -> Result<FileLedger, LedgerError> {
        Err(self.0.clone())
    }

    fn read_key(&self) -> Result<Option<LookKey>, LedgerError> {
        Err(self.0.clone())
    }

    fn app_id(&self) -> String {
        NO_SUCH_APP.to_owned()
    }
}

fn run(args: &[&str], ledgers: &dyn Ledgers) -> ExitCode {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    app::run_with(&args, ledgers)
}

fn all_files(dir: &Path, names: &[&str]) -> bool {
    names.iter().all(|name| dir.join(name).is_file())
}

fn snapshot_writes_the_states() -> Result<(), Failed> {
    let dir = folder("states");
    let code = run(
        &["--snapshot", &dir.display().to_string()],
        &Failing(LedgerError::new("no ledger")),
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
    // The live copy holds the lock; the snapshot still reads the key.
    let _held = FileLedger::open(&ledger_dir)?;
    let code = run(
        &[
            "--snapshot",
            &dir.display().to_string(),
            "--serials",
            "3..5",
        ],
        &At(ledger_dir.clone()),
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
    let bad_flag = run(&["--nope"], &Failing(LedgerError::new("no ledger")));
    let bad_range = run(
        &["--snapshot", "unused", "--serials", "9..1"],
        &Failing(LedgerError::new("no ledger")),
    );
    if bad_flag == ExitCode::FAILURE && bad_range == ExitCode::FAILURE {
        Ok(())
    } else {
        Err("wrong arguments must fail".into())
    }
}

fn self_test_passes() -> Result<(), Failed> {
    // --invisible: the panel shows nothing on the user's screen.
    let args = ["--self-test", "--invisible"];
    if run(&args, &Failing(LedgerError::new("unused"))) == ExitCode::SUCCESS {
        Ok(())
    } else {
        Err("the self-test failed".into())
    }
}

fn a_second_copy_hands_over() -> Result<(), Failed> {
    if run(&[], &Failing(LedgerError::InUse)) == ExitCode::SUCCESS {
        Ok(())
    } else {
        Err("a second copy did not end at once with success".into())
    }
}
