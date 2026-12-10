//! The macOS shell of the button: a floating Liquid Glass panel that draws
//! one [`ButtonLook`] at a time, built with `AppKit` and Core Animation.
//!
//! [`run`] starts the app and its event loop. [`snapshot()`] draws the
//! button states to PNG files with no screen.

mod button;
mod geometry;
mod menu;
mod render;
mod self_test;
mod snapshot;
mod style;
mod trace;

pub use button::FloatingButton;
use button_look_contract::ButtonLook;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy,
    NSRunningApplication,
};
use objc2_foundation::NSString;
pub use self_test::{Report, self_test};
pub use snapshot::{snapshot, snapshot_looks};

/// Gives looks one at a time: the first look, then one for each click.
pub trait LookSource: core::fmt::Debug {
    /// Gives the look at launch. It always gives one, such as a fallback.
    fn first_look(&mut self) -> ButtonLook;

    /// Gives the look for a click, or `None` to keep the current look.
    fn next_look(&mut self) -> Option<ButtonLook>;
}

/// Brings forward another running copy of the app with `bundle_id`, as
/// when a second launch finds the first copy. Tells if it found one.
#[must_use]
pub fn bring_forward(bundle_id: &str) -> bool {
    let own = NSRunningApplication::currentApplication();
    let others = NSRunningApplication::runningApplicationsWithBundleIdentifier(
        &NSString::from_str(bundle_id),
    );
    others
        .iter()
        // NSRunningApplication equality compares the process.
        .filter(|app| **app != *own && !app.isTerminated())
        .any(|app| app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows))
}

/// Gives the main-thread marker that every `AppKit` call needs.
///
/// # Errors
///
/// Gives an error if it is not on the main thread, because `AppKit` runs
/// only there.
pub fn main_thread() -> Result<MainThreadMarker, String> {
    MainThreadMarker::new().ok_or_else(|| "AppKit runs only on the main thread".to_owned())
}

/// Shows the floating button and runs the macOS event loop until the user
/// quits. With `trace`, every hover, click and look also goes to stderr.
///
/// # Errors
///
/// Gives an error if it is not on the main thread.
pub fn run(source: Box<dyn LookSource>, trace: bool) -> Result<(), String> {
    let mtm = main_thread()?;
    let app = NSApplication::sharedApplication(mtm);
    // A regular app has a Dock icon, and computer use can see it.
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    app.setMainMenu(Some(&menu::main_menu(mtm)));
    let button = FloatingButton::new(mtm, source);
    button.set_trace(trace);
    button.show();
    app.run();
    Ok(())
}
