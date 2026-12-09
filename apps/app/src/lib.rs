//! The composition root of the product.
//!
//! [`run`] builds the floating button and runs the macOS event loop.
//! `main.rs` only calls [`run`], so tests can build the whole product.

mod button;
mod geometry;
mod menu;

pub use button::FloatingButton;
pub use menu::main_menu;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

/// Builds the product and runs the macOS event loop until the user quits.
///
/// It returns at once if it is not on the main thread, because `AppKit` runs
/// only there.
pub fn run() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    // A regular app has a Dock icon, and computer use can see it.
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    app.setMainMenu(Some(&main_menu(mtm)));
    let button = FloatingButton::new(mtm);
    button.show();
    app.run();
}
