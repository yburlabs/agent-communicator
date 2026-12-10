//! A menu item that asks the user for one line of text, such as a city.
#![expect(
    unsafe_code,
    reason = "NSMenuItem takes a selector and a target, which AppKit binds as unsafe"
)]

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSMenu, NSMenuItem, NSTextField,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};

/// The texts and the closures of the item.
pub struct TextMenu {
    /// The title of the menu item.
    pub title: String,
    /// What the alert asks.
    pub prompt: String,
    /// The title of the button that saves.
    pub save_title: String,
    /// The title of the button that cancels.
    pub cancel_title: String,
    /// The text now. It is called each time the alert opens.
    pub current: Box<dyn Fn() -> String>,
    /// Saves the new text. An empty text clears it.
    pub save: Box<dyn Fn(String)>,
}

impl core::fmt::Debug for TextMenu {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TextMenu")
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing rules that this class breaks.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACText"]
    #[ivars = TextMenu]
    #[derive(Debug)]
    pub(crate) struct TextTarget;

    // SAFETY: the selector and its argument type match NSMenuItem actions.
    impl TextTarget {
        #[unsafe(method(askText:))]
        fn ask_text(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            let mtm = self.mtm();
            let menu = self.ivars();
            // The panel never activates the app, so an alert would open behind the front app.
            NSApplication::sharedApplication(mtm).activate();
            let alert = NSAlert::new(mtm);
            alert.setMessageText(&NSString::from_str(&menu.prompt));
            alert.addButtonWithTitle(&NSString::from_str(&menu.save_title));
            alert.addButtonWithTitle(&NSString::from_str(&menu.cancel_title));
            let field = NSTextField::initWithFrame(
                NSTextField::alloc(mtm),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(260.0, 24.0)),
            );
            field.setStringValue(&NSString::from_str(&(menu.current)()));
            alert.setAccessoryView(Some(&field));
            if alert.runModal() == NSAlertFirstButtonReturn {
                (menu.save)(field.stringValue().to_string());
            }
        }
    }

    // SAFETY: NSObjectProtocol has no extra rules.
    unsafe impl NSObjectProtocol for TextTarget {}
);

/// Makes the target of the item.
pub(crate) fn target(mtm: MainThreadMarker, menu: TextMenu) -> Retained<TextTarget> {
    let this = TextTarget::alloc(mtm).set_ivars(menu);
    // SAFETY: init is the designated initializer of NSObject.
    unsafe { msg_send![super(this), init] }
}

/// Puts the item at the top of `menu`.
pub(crate) fn add_item(mtm: MainThreadMarker, menu: &NSMenu, target: &TextTarget) {
    let item = NSMenuItem::new(mtm);
    item.setTitle(&NSString::from_str(&target.ivars().title));
    // SAFETY: TextTarget has the method askText:.
    unsafe { item.setAction(Some(sel!(askText:))) };
    // SAFETY: the item holds only a weak target, and the button keeps `target`.
    unsafe { item.setTarget(Some(target)) };
    menu.insertItem_atIndex(&item, 0);
}
