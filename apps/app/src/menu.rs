//! The main menu: a regular app needs one, so Command-Q quits it.
#![expect(
    unsafe_code,
    reason = "NSMenuItem takes a selector, which AppKit binds as unsafe"
)]

use objc2::rc::Retained;
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSMenu, NSMenuItem};
use objc2_foundation::ns_string;

/// Builds the main menu with one app menu that holds "Quit".
pub fn main_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let quit = NSMenuItem::new(mtm);
    quit.setTitle(ns_string!("Quit AgentCommunicator"));
    quit.setKeyEquivalent(ns_string!("q"));
    // SAFETY: terminate: is an NSApplication action that takes the sender.
    unsafe { quit.setAction(Some(sel!(terminate:))) };
    let app_menu = NSMenu::new(mtm);
    app_menu.addItem(&quit);
    let app_item = NSMenuItem::new(mtm);
    app_item.setSubmenu(Some(&app_menu));
    let bar = NSMenu::new(mtm);
    bar.addItem(&app_item);
    bar
}
