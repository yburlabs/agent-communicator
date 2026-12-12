//! The I/O of the `features` module.
//!
//! This crate implements the traits of `features` with real files,
//! network, time and the environment.

use std::path::PathBuf;

use features::Flags;
use features_contract::{Feature, Features};

/// The switches, kept in the file `features` of the data folder.
#[derive(Debug)]
pub struct FileFeatures {
    file: PathBuf,
    flags: Flags,
}

impl FileFeatures {
    /// Read the file. A missing or unreadable file means every feature is off.
    #[must_use]
    pub fn open(file: PathBuf) -> Self {
        let flags = std::fs::read_to_string(&file)
            .map_or_else(|_| Flags::default(), |text| Flags::parse(&text));
        Self { file, flags }
    }
}

impl Features for FileFeatures {
    fn is_on(&self, feature: Feature) -> bool {
        self.flags.is_on(feature)
    }

    fn set(&self, feature: Feature, on: bool) -> Result<(), String> {
        self.flags.set(feature, on)?;
        std::fs::write(&self.file, self.flags.text()).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_folder_has_every_feature_off_and_a_switch_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("features");
        let first = FileFeatures::open(file.clone());
        assert!(Feature::ALL.iter().all(|f| !first.is_on(*f)));
        first.set(Feature::Voice, true).unwrap();
        assert!(FileFeatures::open(file).is_on(Feature::Voice));
    }
}
