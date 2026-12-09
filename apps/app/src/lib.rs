//! The composition root of the product.
//!
//! [`run`] wires a look source to the macOS shell and runs it. `main.rs`
//! only calls [`run`], so tests can run the whole product through
//! [`run_with`].

mod fixed;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use button_look_adapters::appkit;
pub use fixed::FixedLooks;

/// Runs the product with the command-line arguments.
pub fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    run_with(&args)
}

/// Runs the product with `args`, the arguments after the program name.
///
/// With `--snapshot <dir>`, it draws the button states to PNG files in
/// `<dir>`, prints their paths and exits. With no arguments, it shows the
/// floating button until the user quits.
pub fn run_with(args: &[String]) -> ExitCode {
    let source = Box::new(FixedLooks::default());
    let result = match args {
        [flag, dir] if flag == "--snapshot" => appkit::snapshot(source, Path::new(dir)),
        [] => appkit::run(source).map(|()| Vec::new()),
        _ => Err("usage: agent-communicator [--snapshot <dir>]".to_owned()),
    };
    report(result)
}

/// Prints the written paths, or the error, and gives the exit code.
fn report(result: Result<Vec<PathBuf>, String>) -> ExitCode {
    match result {
        Ok(paths) => {
            let mut out = std::io::stdout().lock();
            let written = paths
                .iter()
                .all(|path| writeln!(out, "{}", path.display()).is_ok());
            if written {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            // The process ends next, so a failed write has nowhere to go.
            let _ignored: std::io::Result<()> = writeln!(std::io::stderr(), "error: {error}");
            ExitCode::FAILURE
        }
    }
}
