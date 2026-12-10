//! A submenu of choices in the right-click menu: one is checked, and the list
//! is made again each time the menu opens.
//!
//! The app gives the entries and the closure. The menu holds no rule.
#![expect(
    unsafe_code,
    reason = "NSMenuItem takes a selector and a target, which AppKit binds as unsafe"
)]

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSControlStateValueOn, NSMenu,
    NSMenuDelegate, NSMenuItem,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};

/// One line of the submenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChoiceEntry {
    /// A title that does nothing, such as the name of a language.
    Heading(String),
    /// A line that the user can choose.
    Item {
        /// Gives the line to `choose`.
        id: String,
        /// The text of the line.
        title: String,
        /// Whether it has the check mark.
        checked: bool,
    },
    /// A thin line between groups.
    Separator,
}

/// An alert that asks before a line runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceConfirm {
    /// The question.
    pub text: String,
    /// The button that agrees.
    pub agree: String,
    /// The button that cancels.
    pub cancel: String,
}

/// Gives the alert for a line, if it needs one.
pub type Confirm = dyn Fn(&str) -> Option<ChoiceConfirm>;

/// The text and the closures of a submenu of choices.
pub struct ChoiceMenu {
    /// The title of the submenu item.
    pub title: String,
    /// Gives the lines. It is called each time the menu opens.
    pub entries: Box<dyn Fn() -> Vec<ChoiceEntry>>,
    /// Gives the alert to show before the line `id` runs, if it needs one.
    pub confirm: Box<Confirm>,
    /// Runs when the user chooses a line, with its `id`.
    pub choose: Box<dyn Fn(&str)>,
}

impl core::fmt::Debug for ChoiceMenu {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ChoiceMenu")
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

/// The menu and the ids of the lines that are on screen now.
pub(crate) struct State {
    menu: ChoiceMenu,
    ids: RefCell<Vec<String>>,
}

impl core::fmt::Debug for State {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("State")
            .field("menu", &self.menu)
            .finish_non_exhaustive()
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing rules that this class breaks.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACChoices"]
    #[ivars = State]
    #[derive(Debug)]
    pub(crate) struct ChoiceTarget;

    // SAFETY: the selector and its argument type match NSMenuItem actions.
    impl ChoiceTarget {
        #[unsafe(method(chooseLine:))]
        fn choose_line(&self, sender: Option<&AnyObject>) {
            let Some(sender) = sender else { return };
            // SAFETY: the sender of a menu action is the NSMenuItem that we made.
            let tag: isize = unsafe { msg_send![sender, tag] };
            let id = usize::try_from(tag)
                .ok()
                .and_then(|i| self.ivars().ids.borrow().get(i).cloned());
            if let Some(id) = id
                && self.agreed(&id)
            {
                (self.ivars().menu.choose)(&id);
            }
        }
    }

    // SAFETY: NSObjectProtocol has no extra rules.
    unsafe impl NSObjectProtocol for ChoiceTarget {}

    // SAFETY: menuNeedsUpdate: takes an NSMenu, as NSMenuDelegate declares.
    unsafe impl NSMenuDelegate for ChoiceTarget {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            self.rebuild(menu);
        }
    }
);

impl ChoiceTarget {
    /// Ask the user if the line needs it. The panel never activates the app,
    /// so the alert would open behind the front app: activate first.
    fn agreed(&self, id: &str) -> bool {
        let Some(question) = (self.ivars().menu.confirm)(id) else {
            return true;
        };
        NSApplication::sharedApplication(self.mtm()).activate();
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(&question.text));
        alert.addButtonWithTitle(&NSString::from_str(&question.agree));
        alert.addButtonWithTitle(&NSString::from_str(&question.cancel));
        alert.runModal() == NSAlertFirstButtonReturn
    }

    /// Fill `menu` with the lines that the app gives now.
    fn rebuild(&self, menu: &NSMenu) {
        let mtm = self.mtm();
        menu.removeAllItems();
        let mut ids = Vec::new();
        for entry in (self.ivars().menu.entries)() {
            match entry {
                ChoiceEntry::Separator => menu.addItem(&NSMenuItem::separatorItem(mtm)),
                ChoiceEntry::Heading(title) => {
                    let item = NSMenuItem::new(mtm);
                    item.setTitle(&NSString::from_str(&title));
                    item.setEnabled(false);
                    menu.addItem(&item);
                }
                ChoiceEntry::Item { id, title, checked } => {
                    let item = NSMenuItem::new(mtm);
                    item.setTitle(&NSString::from_str(&title));
                    item.setTag(isize::try_from(ids.len()).unwrap_or(0));
                    // SAFETY: ChoiceTarget has the method chooseLine:.
                    unsafe { item.setAction(Some(sel!(chooseLine:))) };
                    // SAFETY: the item holds only a weak target, and the button keeps `self`.
                    unsafe { item.setTarget(Some(self)) };
                    if checked {
                        item.setState(NSControlStateValueOn);
                    }
                    ids.push(id);
                    menu.addItem(&item);
                }
            }
        }
        *self.ivars().ids.borrow_mut() = ids;
    }
}

/// Makes the target of the submenu.
pub(crate) fn target(mtm: MainThreadMarker, menu: ChoiceMenu) -> Retained<ChoiceTarget> {
    let this = ChoiceTarget::alloc(mtm).set_ivars(State {
        menu,
        ids: RefCell::new(Vec::new()),
    });
    // SAFETY: init is the designated initializer of NSObject.
    unsafe { msg_send![super(this), init] }
}

/// Puts the submenu at the top of `menu`.
pub(crate) fn add_submenu(mtm: MainThreadMarker, menu: &NSMenu, target: &ChoiceTarget) {
    let submenu = NSMenu::new(mtm);
    submenu.setAutoenablesItems(false);
    submenu.setDelegate(Some(ProtocolObject::from_ref(target)));
    target.rebuild(&submenu);
    let parent = NSMenuItem::new(mtm);
    parent.setTitle(&NSString::from_str(&target.ivars().menu.title));
    parent.setSubmenu(Some(&submenu));
    menu.insertItem_atIndex(&parent, 0);
}
