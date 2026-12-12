//! A test copy of the dev app, which an agent runs beside the user's copy.
//!
//! Only explicit environment variables turn it on, never a file or a folder:
//! the user's copy keeps its real microphone and its own data.
//!
//! - `AGENT_COMMUNICATOR_DATA_DIR=<dir>`: the copy keeps its ledger, its
//!   journal, its notes and its log in `<dir>`, not in the data folder of the
//!   dev app. It does not hand over to the user's copy, and its windows have
//!   alpha 0, so the user never sees a second button.
//! - `AGENT_COMMUNICATOR_DEV_AUDIO=<dir>`: the fake microphone plays the
//!   files of `<dir>` as the only channel. It needs the data folder too.
//! - `AGENT_COMMUNICATOR_REMOTE=<dir>`: the copy runs the commands that
//!   `live-audio` writes to `<dir>` (see `remote`). It needs the data folder too.
//! - `AGENT_COMMUNICATOR_GHOST=<alpha>`: the windows of the copy have this
//!   alpha, at most [`MAX_GHOST`], in place of 0, so the render server draws
//!   them for a profile and the user still does not see them.
//!
//! The release app ignores both.

use std::path::{Path, PathBuf};

/// The variable that names the data folder of a test copy.
pub(crate) const DATA_DIR_VAR: &str = "AGENT_COMMUNICATOR_DATA_DIR";
/// The variable that names the folder of the fake microphone.
pub(crate) const DEV_AUDIO_VAR: &str = "AGENT_COMMUNICATOR_DEV_AUDIO";
/// The variable that names the folder of the remote control (`remote`).
pub(crate) const REMOTE_VAR: &str = "AGENT_COMMUNICATOR_REMOTE";
/// The variable that gives the windows of a test copy a trace of alpha.
const GHOST_VAR: &str = "AGENT_COMMUNICATOR_GHOST";
/// The highest alpha of a ghost: the user does not see it.
const MAX_GHOST: f64 = 0.02;

/// Tells if `app_id` is the dev app, the only one that can be a test copy.
fn is_dev_app(app_id: &str) -> bool {
    app_id.rsplit('.').next() == Some("dev")
}

/// The folder in `var`, if it is set and not empty.
fn folder(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// The data folder of this copy, if it is a test copy of the dev app.
pub(crate) fn data_dir(app_id: &str) -> Option<PathBuf> {
    is_dev_app(app_id).then(|| folder(DATA_DIR_VAR)).flatten()
}

/// Tells if this process is a test copy of the dev app.
pub(crate) fn is_test_copy() -> bool {
    data_dir(&button_look_adapters::app_id()).is_some()
}

/// Tells if `data_dir` is the data folder of a test copy of the dev app.
pub(crate) fn is_test_data(data_dir: &Path) -> bool {
    self::data_dir(&button_look_adapters::app_id()).is_some_and(|dir| dir == data_dir)
}

/// The folder of the fake microphone: only in a test copy, and only if it
/// was asked for.
pub(crate) fn dev_audio() -> Option<PathBuf> {
    is_test_copy().then(|| folder(DEV_AUDIO_VAR)).flatten()
}

/// The folder of the remote control: only in a test copy, and only if it was
/// asked for.
pub(crate) fn remote() -> Option<PathBuf> {
    is_test_copy().then(|| folder(REMOTE_VAR)).flatten()
}

/// The alpha of the windows of a test copy: 0, or the ghost of a profile.
pub(crate) fn ghost() -> f64 {
    if !is_test_copy() {
        return 0.0;
    }
    std::env::var(GHOST_VAR)
        .ok()
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|alpha| alpha.is_finite())
        .map_or(0.0, |alpha| alpha.clamp(0.0, MAX_GHOST))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_dev_app_can_be_a_test_copy() {
        assert!(is_dev_app("com.yburlabs.agent-communicator.dev"));
        assert!(!is_dev_app("com.yburlabs.agent-communicator"));
    }
}
