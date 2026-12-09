//! The composition root of the product.
//!
//! [`run`] builds the floating button and runs the macOS event loop.
//! `main.rs` only calls [`run`], so tests can build the whole product.

mod button;
mod geometry;
mod menu;
mod snapshot;

pub use button::FloatingButton;
pub use menu::main_menu;
pub use snapshot::snapshot;
use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

/// Builds the product and runs the macOS event loop until the user quits.
///
/// With `--snapshot <dir>`, it draws the button states to PNG files in
/// `<dir>` instead, prints their paths and exits.
///
/// It fails at once if it is not on the main thread, because `AppKit` runs
/// only there.
pub fn run() -> ExitCode {
    let Some(mtm) = MainThreadMarker::new() else {
        return report(Err("AppKit runs only on the main thread".to_owned()));
    };
    let app = NSApplication::sharedApplication(mtm);
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag, dir] = args.as_slice()
        && flag == "--snapshot"
    {
        return report(snapshot(mtm, Path::new(dir)));
    }
    // A regular app has a Dock icon, and computer use can see it.
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    app.setMainMenu(Some(&main_menu(mtm)));
    let button = FloatingButton::new(mtm);
    button.show();
    app.run();
    ExitCode::SUCCESS
}

/// Prints the written paths, or the error, and gives the exit code.
fn report(result: Result<Vec<std::path::PathBuf>, String>) -> ExitCode {
    match result {
        Ok(paths) => {
            let mut out = std::io::stdout().lock();
            for path in paths {
                if writeln!(out, "{}", path.display()).is_err() {
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            // The process ends next, so a failed write has nowhere to go.
            let _ignored: std::io::Result<()> = writeln!(std::io::stderr(), "error: {error}");
            ExitCode::FAILURE
        }
    }
}
