//! The app updates: Sparkle 2 checks the appcast once a day and on
//! "Check for Updates…".
//!
//! `app:bundle` puts `Sparkle.framework` in `Contents/Frameworks`. The app
//! loads it from there at launch, so a build that runs outside the bundle,
//! such as a test, starts with no updater and no update menu items.
#![expect(
    unsafe_code,
    reason = "Sparkle has no Rust binding, so every call is a raw message send"
)]

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, NSObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSMenuItem};
use objc2_foundation::{NSBundle, NSError, NSObjectProtocol, NSString};

use super::trace;

/// The framework folder in `Contents/Frameworks`.
const FRAMEWORK: &str = "Sparkle.framework";
/// The Sparkle class that owns the updater and its standard windows.
const CONTROLLER_CLASS: &str = "SPUStandardUpdaterController";

/// The state of the menu target: the Sparkle controller.
#[derive(Debug)]
pub(crate) struct Ivars {
    controller: Retained<AnyObject>,
}

define_class!(
    // SAFETY: NSObject has no subclassing rules that this class breaks.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACUpdates"]
    #[ivars = Ivars]
    #[derive(Debug)]
    pub(crate) struct Updates;

    // SAFETY: the selectors and their argument types match NSMenuItem
    // actions and NSMenuItemValidation.
    impl Updates {
        #[unsafe(method(checkForUpdates:))]
        fn check_for_updates(&self, sender: Option<&AnyObject>) {
            // The button panel never activates the app, so Sparkle's window
            // would open behind the front app. Activate first, so it takes focus.
            NSApplication::sharedApplication(self.mtm()).activate();
            let controller = &self.ivars().controller;
            // SAFETY: SPUStandardUpdaterController has checkForUpdates:(id)sender.
            let () = unsafe { msg_send![controller, checkForUpdates: sender] };
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, _item: &NSMenuItem) -> bool {
            let controller = &self.ivars().controller;
            // SAFETY: the controller has the property updater, an SPUUpdater,
            // and SPUUpdater has the BOOL property canCheckForUpdates.
            unsafe {
                let updater: Retained<AnyObject> = msg_send![controller, updater];
                msg_send![&updater, canCheckForUpdates]
            }
        }
    }

    // SAFETY: NSObjectProtocol has no extra rules.
    unsafe impl NSObjectProtocol for Updates {}
);

/// Loads Sparkle from the app bundle and starts the updater. It gives
/// `None` if the bundle has no Sparkle or the updater cannot start, such as
/// with a wrong `SUPublicEDKey`. The reason goes to stderr with `trace`.
pub(crate) fn start(mtm: MainThreadMarker, trace: bool) -> Option<Retained<Updates>> {
    match controller() {
        Ok(controller) => {
            let this = Updates::alloc(mtm).set_ivars(Ivars { controller });
            // SAFETY: init is the designated initializer of NSObject.
            Some(unsafe { msg_send![super(this), init] })
        }
        Err(reason) => {
            trace::detail(&format!("no updates: {reason}"), trace);
            None
        }
    }
}

/// Loads the framework, then makes and starts the standard controller.
fn controller() -> Result<Retained<AnyObject>, String> {
    let frameworks = NSBundle::mainBundle()
        .privateFrameworksPath()
        .ok_or("the app has no Frameworks folder")?;
    let path = NSString::from_str(&format!("{frameworks}/{FRAMEWORK}"));
    let framework = NSBundle::bundleWithPath(&path).ok_or("the app has no Sparkle.framework")?;
    // SAFETY: Sparkle.framework is a signed framework that app:bundle put
    // in the bundle; loading it runs only its own initializers.
    unsafe { framework.loadAndReturnError() }.map_err(|error| describe(&error))?;
    let class: &AnyClass = framework
        .classNamed(&NSString::from_str(CONTROLLER_CLASS))
        .ok_or("Sparkle.framework has no SPUStandardUpdaterController")?;
    // SAFETY: initWithStartingUpdater:updaterDelegate:userDriverDelegate:
    // is the designated initializer and takes a BOOL and 2 optional
    // delegates. The updater property is never nil, and startUpdater:
    // takes an NSError out-parameter. It does not show an alert on an
    // error, so a build with a wrong key still runs.
    unsafe {
        let allocated: Allocated<AnyObject> = msg_send![class, alloc];
        let controller: Retained<AnyObject> = msg_send![
            allocated,
            initWithStartingUpdater: false,
            updaterDelegate: None::<&AnyObject>,
            userDriverDelegate: None::<&AnyObject>,
        ];
        let updater: Retained<AnyObject> = msg_send![&controller, updater];
        let started: Result<(), Retained<NSError>> = msg_send![&updater, startUpdater: _];
        started.map_err(|error| describe(&error))?;
        Ok(controller)
    }
}

/// Gives the message of an `NSError`.
fn describe(error: &NSError) -> String {
    error.localizedDescription().to_string()
}

/// Builds the "Check for Updates…" item that sends to `updates`.
pub(crate) fn check_item(mtm: MainThreadMarker, updates: &Updates) -> Retained<NSMenuItem> {
    let item = NSMenuItem::new(mtm);
    item.setTitle(&NSString::from_str("Check for Updates\u{2026}"));
    // SAFETY: Updates has the method checkForUpdates:(id)sender.
    unsafe { item.setAction(Some(sel!(checkForUpdates:))) };
    // SAFETY: the menu item holds only a weak target, and the app keeps
    // `updates` until it quits.
    unsafe { item.setTarget(Some(updates)) };
    item
}
