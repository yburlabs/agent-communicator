//! A plain on/off item in the right-click menu, with a check mark and a tooltip.
#![expect(
    unsafe_code,
    reason = "NSMenuItem takes a selector and a target, which AppKit binds as unsafe"
)]

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSControlStateValueOff, NSControlStateValueOn, NSMenu, NSMenuItem};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};

/// The text and the closures of an on/off item.
pub struct ToggleMenu {
    /// The title of the item.
    pub title: String,
    /// The tooltip of the item.
    pub tooltip: String,
    /// Tells if the switch is on now. It is called each time the menu opens.
    pub is_on: Box<dyn Fn() -> bool>,
    /// Turns the switch on or off.
    pub set: Box<dyn Fn(bool)>,
}

impl core::fmt::Debug for ToggleMenu {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ToggleMenu")
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing rules that this class breaks.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACToggle"]
    #[ivars = ToggleMenu]
    #[derive(Debug)]
    pub(crate) struct ToggleTarget;

    // SAFETY: the selectors and their argument types match NSMenuItem
    // actions and NSMenuItemValidation.
    impl ToggleTarget {
        #[unsafe(method(toggleSwitch:))]
        fn toggle_switch(&self, _sender: Option<&AnyObject>) {
            let menu = self.ivars();
            (menu.set)(!(menu.is_on)());
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> bool {
            let on = (self.ivars().is_on)();
            item.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
            true
        }
    }

    // SAFETY: NSObjectProtocol has no extra rules.
    unsafe impl NSObjectProtocol for ToggleTarget {}
);

/// Makes the target of the item.
pub(crate) fn target(mtm: MainThreadMarker, toggle: ToggleMenu) -> Retained<ToggleTarget> {
    let this = ToggleTarget::alloc(mtm).set_ivars(toggle);
    // SAFETY: init is the designated initializer of NSObject.
    unsafe { msg_send![super(this), init] }
}

/// Puts the item at the top of `menu`.
pub(crate) fn add_item(mtm: MainThreadMarker, menu: &NSMenu, target: &ToggleTarget) {
    let item = NSMenuItem::new(mtm);
    item.setTitle(&NSString::from_str(&target.ivars().title));
    item.setToolTip(Some(&NSString::from_str(&target.ivars().tooltip)));
    // SAFETY: ToggleTarget has the method toggleSwitch:.
    unsafe { item.setAction(Some(sel!(toggleSwitch:))) };
    // SAFETY: the item holds only a weak target, and the button keeps `target`.
    unsafe { item.setTarget(Some(target)) };
    menu.insertItem_atIndex(&item, 0);
}
