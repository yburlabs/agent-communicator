//! The macOS shell of the button: a floating Liquid Glass panel that draws
//! one [`ButtonLook`] at a time, built with `AppKit` and Core Animation.
//!
//! [`run`] starts the app and its event loop. [`snapshot()`] draws the
//! button states to PNG files with no screen.

mod action_menu;
mod alert;
mod aurora;
mod button;
mod choice_menu;
mod command_menu;
mod figure;
mod geometry;
mod menu;
mod notes_menu;
mod render;
mod self_test;
mod snapshot;
mod style;
mod text_menu;
mod toggle_menu;
mod trace;
mod updater;

pub use action_menu::{ActionItem, ActionMenu};
pub use alert::Alert;
pub use button::FloatingButton;
use button_look_contract::ButtonLook;
pub use choice_menu::{ChoiceConfirm, ChoiceEntry, ChoiceMenu, Confirm};
pub use command_menu::CommandItem;
pub use notes_menu::{NotesMenu, NotesStatus};
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy,
    NSRunningApplication,
};
use objc2_foundation::NSString;
pub use self_test::{Report, self_test};
pub use snapshot::{snapshot, snapshot_looks};
pub use text_menu::TextMenu;
pub use toggle_menu::ToggleMenu;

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
/// In the app bundle, Sparkle also checks for updates once a day.
///
/// # Errors
///
/// Gives an error if it is not on the main thread.
pub fn run(source: Box<dyn LookSource>, trace: bool) -> Result<(), String> {
    run_with_setup(source, trace, Box::new(|_button| {}))
}

/// Like [`run`], and calls `setup` with the button before the event loop
/// starts, so the caller can hook into listening and the sound level.
///
/// # Errors
///
/// Gives an error if it is not on the main thread.
pub fn run_with_setup(
    source: Box<dyn LookSource>,
    trace: bool,
    setup: Box<dyn FnOnce(&FloatingButton)>,
) -> Result<(), String> {
    let mtm = main_thread()?;
    let app = NSApplication::sharedApplication(mtm);
    // A regular app has a Dock icon, and computer use can see it.
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let bar = menu::main_menu(mtm);
    app.setMainMenu(Some(&bar));
    let button = FloatingButton::new(mtm, source);
    button.set_trace(trace);
    setup(&button);
    // The menu items hold only a weak reference, so this binding keeps the
    // updater until the app quits.
    let updates = updater::start(mtm, trace);
    if let Some(updates) = &updates {
        if let Some(app_menu) = menu::app_menu(&bar) {
            menu::add_check_for_updates(mtm, &app_menu, updates);
        }
        button.add_check_for_updates(updates);
    }
    button.show();
    app.run();
    Ok(())
}
