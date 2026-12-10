//! A submenu of actions in the right-click menu. Each action asks the user to
//! confirm, runs, and shows what it did.
//!
//! The app gives the texts and the closures. The menu holds no rule.
#![expect(
    unsafe_code,
    reason = "NSMenuItem takes a selector and a target, which AppKit binds as unsafe"
)]

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSApplication, NSMenu, NSMenuItem};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};

/// One action of the submenu.
pub struct ActionItem {
    /// The title of the menu item.
    pub title: String,
    /// What the alert says before the action. The user must agree.
    pub confirm_text: String,
    /// The title of the button that agrees.
    pub agree: String,
    /// The title of the button that refuses.
    pub cancel: String,
    /// The title of the button that closes the answer.
    pub close: String,
    /// Runs the action after the user agreed. Gives the text to show: what happened, or what failed.
    pub run: Box<dyn Fn() -> String>,
}

impl core::fmt::Debug for ActionItem {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ActionItem")
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

/// A submenu and its actions.
pub struct ActionMenu {
    /// The title of the submenu item.
    pub title: String,
    /// The actions, top to bottom.
    pub items: Vec<ActionItem>,
}

impl core::fmt::Debug for ActionMenu {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ActionMenu")
            .field("title", &self.title)
            .field("items", &self.items)
            .finish()
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing rules that this class breaks.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACActions"]
    #[ivars = ActionMenu]
    #[derive(Debug)]
    pub(crate) struct ActionTarget;

    // SAFETY: the selector and its argument type match NSMenuItem actions.
    impl ActionTarget {
        #[unsafe(method(runAction:))]
        fn run_action(&self, sender: Option<&AnyObject>) {
            let Some(sender) = sender else { return };
            // SAFETY: the sender of a menu action is the NSMenuItem that we made.
            let index = unsafe { msg_send![sender, tag] };
            let index: isize = index;
            if let Some(item) = usize::try_from(index)
                .ok()
                .and_then(|i| self.ivars().items.get(i))
            {
                self.confirm_run_show(item);
            }
        }
    }

    // SAFETY: NSObjectProtocol has no extra rules.
    unsafe impl NSObjectProtocol for ActionTarget {}
);

impl ActionTarget {
    /// The panel never activates the app, so an alert would open behind the
    /// front app: activate first.
    fn alert(&self, text: &str, buttons: &[&str]) -> bool {
        NSApplication::sharedApplication(self.mtm()).activate();
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(text));
        for button in buttons {
            alert.addButtonWithTitle(&NSString::from_str(button));
        }
        alert.runModal() == NSAlertFirstButtonReturn
    }

    fn confirm_run_show(&self, item: &ActionItem) {
        if self.alert(&item.confirm_text, &[&item.agree, &item.cancel]) {
            let answer = (item.run)();
            self.alert(&answer, &[&item.close]);
        }
    }
}

/// Makes the target of the submenu items.
pub(crate) fn target(mtm: MainThreadMarker, menu: ActionMenu) -> Retained<ActionTarget> {
    let this = ActionTarget::alloc(mtm).set_ivars(menu);
    // SAFETY: init is the designated initializer of NSObject.
    unsafe { msg_send![super(this), init] }
}

/// Puts the submenu at the top of `menu`.
pub(crate) fn add_submenu(mtm: MainThreadMarker, menu: &NSMenu, target: &ActionTarget) {
    let submenu = NSMenu::new(mtm);
    for (index, action) in target.ivars().items.iter().enumerate() {
        let item = NSMenuItem::new(mtm);
        item.setTitle(&NSString::from_str(&action.title));
        item.setTag(isize::try_from(index).unwrap_or(0));
        // SAFETY: ActionTarget has the method runAction:.
        unsafe { item.setAction(Some(sel!(runAction:))) };
        // SAFETY: the item holds only a weak target, and the button keeps `target`.
        unsafe { item.setTarget(Some(target)) };
        submenu.addItem(&item);
    }
    let parent = NSMenuItem::new(mtm);
    parent.setTitle(&NSString::from_str(&target.ivars().title));
    parent.setSubmenu(Some(&submenu));
    menu.insertItem_atIndex(&parent, 0);
}
