//! The domain and use cases of the `features` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `features-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use features_contract::{Feature, Features};

/// The switches in memory. Every feature starts off.
#[derive(Debug, Default)]
pub struct Flags {
    on: Mutex<BTreeSet<Feature>>,
}

impl Flags {
    /// Read the lines of a file: one key of a feature for each feature that
    /// is on. An unknown line is ignored.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let on = text
            .lines()
            .filter_map(|line| Feature::ALL.into_iter().find(|f| f.key() == line.trim()))
            .collect();
        Self { on: Mutex::new(on) }
    }

    /// The text to save: one line for each feature that is on.
    #[must_use]
    pub fn text(&self) -> String {
        let on = self.on.lock().unwrap_or_else(PoisonError::into_inner);
        on.iter().flat_map(|f| [f.key(), "\n"]).collect()
    }
}

impl Features for Flags {
    fn is_on(&self, feature: Feature) -> bool {
        let on = self.on.lock().unwrap_or_else(PoisonError::into_inner);
        on.contains(&feature)
    }

    fn set(&self, feature: Feature, on: bool) -> Result<(), String> {
        {
            let mut set = self.on.lock().unwrap_or_else(PoisonError::into_inner);
            if on {
                set.insert(feature);
            } else {
                set.remove(&feature);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_feature_starts_off() {
        let flags = Flags::default();
        assert!(Feature::ALL.iter().all(|f| !flags.is_on(*f)));
        assert_eq!(Flags::parse("").text(), "");
    }

    #[test]
    fn a_switch_shows_at_once_and_round_trips_through_text() {
        let flags = Flags::default();
        flags.set(Feature::ComputerControl, true).unwrap();
        assert!(flags.is_on(Feature::ComputerControl) && !flags.is_on(Feature::Voice));
        let again = Flags::parse(&flags.text());
        assert!(again.is_on(Feature::ComputerControl) && !again.is_on(Feature::Voice));
        flags.set(Feature::ComputerControl, false).unwrap();
        assert!(!flags.is_on(Feature::ComputerControl));
    }

    #[test]
    fn an_unknown_line_is_ignored() {
        // `commands` is the line of a feature that is gone.
        let flags = Flags::parse("what\ncommands\nvoice\n");
        assert!(flags.is_on(Feature::Voice) && !flags.is_on(Feature::ComputerControl));
        assert_eq!(flags.text(), "voice\n");
    }
}
