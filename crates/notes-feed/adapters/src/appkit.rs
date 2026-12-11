//! The feed panel in `AppKit`: a small glass satellite that circles the
//! button and expands into the full feed, and the global shortcut that opens
//! it.

mod art;
mod card;
mod draw;
mod hotkey;
mod packet;
mod panel;
mod ring;
mod satellite;
mod signals;
mod snapshot;
mod views;
mod widgets;

pub use hotkey::{SHORTCUT_KEY, SHORTCUT_TEXT, register_shortcut};
pub use notes_feed::Stage;
pub use panel::{FeedPanel, FeedParts, KeyCommand};
pub use snapshot::{snapshot_feed, snapshot_satellite};

/// Gives the main-thread marker that every `AppKit` call needs.
///
/// # Errors
///
/// Gives an error if it is not on the main thread.
pub fn main_thread() -> Result<objc2::MainThreadMarker, String> {
    objc2::MainThreadMarker::new().ok_or_else(|| "AppKit runs only on the main thread".to_owned())
}
