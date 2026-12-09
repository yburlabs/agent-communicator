//! The menus: the main menu, so Command-Q quits, and the right-click menu
//! of the button.
#![expect(
    unsafe_code,
    reason = "NSMenuItem takes a selector, which AppKit binds as unsafe"
)]

use objc2::rc::Retained;
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSMenu, NSMenuItem};
use objc2_foundation::ns_string;

/// Builds the "Quit" item. It sends terminate: up the responder chain to
/// the app.
fn quit_item(mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let quit = NSMenuItem::new(mtm);
    quit.setTitle(ns_string!("Quit AgentCommunicator"));
    quit.setKeyEquivalent(ns_string!("q"));
    // SAFETY: terminate: is an NSApplication action that takes the sender.
    unsafe { quit.setAction(Some(sel!(terminate:))) };
    quit
}

/// Builds the main menu with one app menu that holds "Quit".
pub(crate) fn main_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let app_menu = NSMenu::new(mtm);
    app_menu.addItem(&quit_item(mtm));
    let app_item = NSMenuItem::new(mtm);
    app_item.setSubmenu(Some(&app_menu));
    let bar = NSMenu::new(mtm);
    bar.addItem(&app_item);
    bar
}

/// Builds the right-click menu of the button.
pub(crate) fn context_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let menu = NSMenu::new(mtm);
    menu.addItem(&quit_item(mtm));
    menu
}
