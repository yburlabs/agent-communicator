//! A message with buttons that the app shows once, a while after it starts.
//!
//! The app gives the text, the buttons and what to do with the answer. This
//! file holds no rule.

#![expect(
    unsafe_code,
    reason = "NSTimer takes a block, which AppKit binds as unsafe"
)]

use std::cell::RefCell;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSApplication};
use objc2_foundation::{NSString, NSTimer};

/// A message with buttons.
pub struct Alert {
    /// The message.
    pub text: String,
    /// The titles of the buttons, the default one first.
    pub buttons: Vec<String>,
    /// Runs on the main thread with the index of the button that the user
    /// chose. It can give another message, which shows at once.
    pub answered: Box<dyn FnOnce(usize) -> Option<Alert>>,
}

impl core::fmt::Debug for Alert {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Alert")
            .field("text", &self.text)
            .finish_non_exhaustive()
    }
}

/// Show `alert` in `seconds`, once. The panel never activates the app, so the
/// app activates first, or the alert would open behind the front app.
pub(crate) fn show_later(mtm: MainThreadMarker, seconds: f64, alert: Alert) {
    let waiting = RefCell::new(Some(alert));
    let block = RcBlock::new(move |_timer: NonNull<NSTimer>| {
        let mut next = waiting.take();
        while let Some(alert) = next {
            NSApplication::sharedApplication(mtm).activate();
            let window = NSAlert::new(mtm);
            window.setMessageText(&NSString::from_str(&alert.text));
            for title in &alert.buttons {
                window.addButtonWithTitle(&NSString::from_str(title));
            }
            let chosen = window.runModal() - NSAlertFirstButtonReturn;
            next = (alert.answered)(usize::try_from(chosen).unwrap_or(0));
        }
    });
    // SAFETY: the block takes the timer, as the API says, and it runs on the
    // main thread, where the alert is allowed.
    let timer: Retained<NSTimer> =
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(seconds, false, &block) };
    // The run loop keeps the timer until it fires.
    drop(timer);
}
