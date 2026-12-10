//! The saved switch and consent, in a small file in the app data folder.

use std::fs;
use std::path::Path;

use note_taker::Switch;
use note_taker_contract::NoteTakerError;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Saved {
    enabled: bool,
    consented: bool,
}

/// Read the switch from `path`. A missing or unreadable file gives a switch
/// that is off and has no consent, so the agent never starts by mistake.
#[must_use]
pub fn load_switch(path: &Path) -> Switch {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Saved>(&text).ok())
        .map_or_else(Switch::default, |saved| {
            Switch::new(saved.enabled, saved.consented)
        })
}

/// Write the switch to `path`, and make its folder.
///
/// # Errors
///
/// Returns an error if the file cannot be written.
pub fn save_switch(path: &Path, switch: Switch) -> Result<(), NoteTakerError> {
    let saved = Saved {
        enabled: switch.enabled(),
        consented: switch.consented(),
    };
    let error = |e: std::io::Error| NoteTakerError {
        reason: format!("{}: {e}", path.display()),
    };
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(error)?;
    }
    let text = serde_json::to_string(&saved).map_err(|e| NoteTakerError {
        reason: e.to_string(),
    })?;
    fs::write(path, text).map_err(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note-taker/switch.json");
        assert_eq!(
            load_switch(&path),
            Switch::default(),
            "no file: off, no consent"
        );
        let mut switch = Switch::default();
        switch.agree();
        save_switch(&path, switch).unwrap();
        let back = load_switch(&path);
        assert!(back.enabled() && back.consented(), "saved on");
    }

    #[test]
    fn a_broken_or_forged_file_gives_no_consent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("switch.json");
        fs::write(&path, "garbage").unwrap();
        assert_eq!(load_switch(&path), Switch::default(), "garbage");
        fs::write(&path, r#"{"enabled":true,"consented":false}"#).unwrap();
        assert!(
            !load_switch(&path).enabled(),
            "on without consent stays off"
        );
    }
}
