//! The public contract of the `features` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::fmt;

/// A function that the user turns on. The baseline app only transcribes the
/// input and output channels into the journal. Each feature is an add-on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Feature {
    /// Read aloud: the play buttons of the feed, the sample of a pick and the
    /// warm-up. It is on when the user picks a voice.
    Voice,
    /// The voice commands «покажи погоду» and «стоп».
    Commands,
    /// Clicks and scrolls on a page that the app opened.
    ComputerControl,
}

impl Feature {
    /// Every feature, in the order of the menu.
    pub const ALL: [Self; 3] = [Self::Voice, Self::Commands, Self::ComputerControl];

    /// The word in the file.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Voice => "voice",
            Self::Commands => "commands",
            Self::ComputerControl => "computer-control",
        }
    }
}

impl fmt::Display for Feature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

/// The switches of the add-ons. Every feature is off until the user turns it on.
pub trait Features: Send + Sync {
    /// Whether `feature` is on.
    fn is_on(&self, feature: Feature) -> bool;

    /// Turn `feature` on or off. The next call of `is_on` sees it at once.
    ///
    /// # Errors
    ///
    /// Returns a text if the choice cannot be saved. The switch still changes.
    fn set(&self, feature: Feature, on: bool) -> Result<(), String>;
}
