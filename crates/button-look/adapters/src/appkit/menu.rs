//! The menus: the main menu, so Command-Q quits, and the right-click menu
//! of the button. With an updater, both also get "Check for Updates…".
#![expect(
    unsafe_code,
    reason = "NSMenuItem takes a selector, which AppKit binds as unsafe"
)]

use objc2::rc::Retained;
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSMenu, NSMenuItem};
use objc2_foundation::ns_string;

use super::updater::{Updates, check_item};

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

/// Puts "Check for Updates…" and a separator at the top of `menu`, as in
/// the app menu of most Mac apps.
pub(crate) fn add_check_for_updates(mtm: MainThreadMarker, menu: &NSMenu, updates: &Updates) {
    menu.insertItem_atIndex(&NSMenuItem::separatorItem(mtm), 0);
    menu.insertItem_atIndex(&check_item(mtm, updates), 0);
}

/// Gives the app menu: the submenu of the first item in the main menu.
pub(crate) fn app_menu(bar: &NSMenu) -> Option<Retained<NSMenu>> {
    bar.itemAtIndex(0).and_then(|item| item.submenu())
}
