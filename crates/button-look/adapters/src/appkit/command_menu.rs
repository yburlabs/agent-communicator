//! A plain item in the right-click menu that runs an action, such as
//! «Лента заметок», with the key of its global shortcut.
#![expect(
    unsafe_code,
    reason = "NSMenuItem takes a selector and a target, which AppKit binds as unsafe"
)]

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSEventModifierFlags, NSMenu, NSMenuItem};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};

/// The text and the action of a menu item.
pub struct CommandItem {
    /// The title of the item.
    pub title: String,
    /// The key of the item's global shortcut Control-Option-key, such as
    /// `n`, shown at the right of the item. Empty shows no key.
    pub shortcut_key: String,
    /// Runs when the user chooses the item.
    pub action: Box<dyn Fn()>,
}

impl core::fmt::Debug for CommandItem {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CommandItem")
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing rules that this class breaks.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACCommand"]
    #[ivars = CommandItem]
    #[derive(Debug)]
    pub(crate) struct CommandTarget;

    // SAFETY: the selector and its argument type match an NSMenuItem action.
    impl CommandTarget {
        #[unsafe(method(runCommand:))]
        fn run_command(&self, _sender: Option<&AnyObject>) {
            (self.ivars().action)();
        }
    }

    // SAFETY: NSObjectProtocol has no extra rules.
    unsafe impl NSObjectProtocol for CommandTarget {}
);

/// Makes the target of the item.
pub(crate) fn target(mtm: MainThreadMarker, action: CommandItem) -> Retained<CommandTarget> {
    let this = CommandTarget::alloc(mtm).set_ivars(action);
    // SAFETY: init is the designated initializer of NSObject.
    unsafe { msg_send![super(this), init] }
}

/// Puts the item at the top of `menu`.
pub(crate) fn add_item(mtm: MainThreadMarker, menu: &NSMenu, target: &CommandTarget) {
    let item = NSMenuItem::new(mtm);
    let action = target.ivars();
    item.setTitle(&NSString::from_str(&action.title));
    if !action.shortcut_key.is_empty() {
        item.setKeyEquivalent(&NSString::from_str(&action.shortcut_key));
        item.setKeyEquivalentModifierMask(
            NSEventModifierFlags::Control | NSEventModifierFlags::Option,
        );
    }
    // SAFETY: CommandTarget has the method runCommand:.
    unsafe { item.setAction(Some(sel!(runCommand:))) };
    // SAFETY: the item holds only a weak target, and the button keeps `target`.
    unsafe { item.setTarget(Some(target)) };
    menu.insertItem_atIndex(&item, 0);
}
