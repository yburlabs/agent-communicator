//! The "notes" switch in the right-click menu: a check mark item, a status
//! line and the consent alert.
//!
//! The app gives the texts and two closures. The menu holds no rule: the app
//! decides what a click does, and the menu only shows the answer.
#![expect(
    unsafe_code,
    reason = "NSMenuItem takes a selector and a target, which AppKit binds as unsafe"
)]

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSControlStateValueOff,
    NSControlStateValueOn, NSMenu, NSMenuItem,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};

/// What the menu shows now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotesStatus {
    /// Whether the switch is on: the item gets a check mark.
    pub on: bool,
    /// Whether a click must ask the user to agree first.
    pub needs_consent: bool,
    /// The text of the status line.
    pub line: String,
}

/// The texts and the closures of the notes switch.
pub struct NotesMenu {
    /// The title of the switch item.
    pub title: String,
    /// The text of the consent alert.
    pub consent_text: String,
    /// The title of the button that agrees.
    pub agree: String,
    /// The title of the button that refuses.
    pub cancel: String,
    /// Gives what the menu shows. It is called each time the menu opens.
    pub status: Box<dyn Fn() -> NotesStatus>,
    /// Turns the switch on or off. It is called with `true` only after the user agreed.
    pub set: Box<dyn Fn(bool)>,
}

impl core::fmt::Debug for NotesMenu {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NotesMenu")
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing rules that this class breaks.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACNotes"]
    #[ivars = NotesMenu]
    #[derive(Debug)]
    pub(crate) struct NotesTarget;

    // SAFETY: the selectors and their argument types match NSMenuItem
    // actions and NSMenuItemValidation.
    impl NotesTarget {
        #[unsafe(method(toggleNotes:))]
        fn toggle_notes(&self, _sender: Option<&AnyObject>) {
            let menu = self.ivars();
            let now = (menu.status)();
            if now.on {
                (menu.set)(false);
            } else if !now.needs_consent || self.ask() {
                (menu.set)(true);
            }
        }

        #[unsafe(method(notesStatus:))]
        fn notes_status(&self, _sender: Option<&AnyObject>) {}

        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> bool {
            let now = (self.ivars().status)();
            if item.action() == Some(sel!(toggleNotes:)) {
                let state = if now.on { NSControlStateValueOn } else { NSControlStateValueOff };
                item.setState(state);
                true
            } else {
                item.setTitle(&NSString::from_str(&now.line));
                false
            }
        }
    }

    // SAFETY: NSObjectProtocol has no extra rules.
    unsafe impl NSObjectProtocol for NotesTarget {}
);

impl NotesTarget {
    /// Show the consent alert. The panel never activates the app, so the
    /// alert would open behind the front app: activate first.
    fn ask(&self) -> bool {
        let menu = self.ivars();
        NSApplication::sharedApplication(self.mtm()).activate();
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(&menu.consent_text));
        alert.addButtonWithTitle(&NSString::from_str(&menu.agree));
        alert.addButtonWithTitle(&NSString::from_str(&menu.cancel));
        alert.runModal() == NSAlertFirstButtonReturn
    }
}

/// Makes the target of the menu items.
pub(crate) fn target(mtm: MainThreadMarker, notes: NotesMenu) -> Retained<NotesTarget> {
    let this = NotesTarget::alloc(mtm).set_ivars(notes);
    // SAFETY: init is the designated initializer of NSObject.
    unsafe { msg_send![super(this), init] }
}

/// Puts the switch, its status line and a separator at the top of `menu`.
pub(crate) fn add_items(mtm: MainThreadMarker, menu: &NSMenu, target: &NotesTarget) {
    let toggle = NSMenuItem::new(mtm);
    toggle.setTitle(&NSString::from_str(&target.ivars().title));
    // SAFETY: NotesTarget has the methods toggleNotes: and notesStatus:.
    unsafe { toggle.setAction(Some(sel!(toggleNotes:))) };
    // SAFETY: the item holds only a weak target, and the button keeps `target`.
    unsafe { toggle.setTarget(Some(target)) };
    let line = NSMenuItem::new(mtm);
    // SAFETY: as above.
    unsafe { line.setAction(Some(sel!(notesStatus:))) };
    // SAFETY: as above.
    unsafe { line.setTarget(Some(target)) };
    menu.insertItem_atIndex(&NSMenuItem::separatorItem(mtm), 0);
    menu.insertItem_atIndex(&line, 0);
    menu.insertItem_atIndex(&toggle, 0);
}
