//! The dev log of voice input: `voice.log` in the data folder of the dev app.
//!
//! It tells when a channel opens, closes or stalls, and when a turn commits.
//! The release app keeps no such file. Each line starts with the time in
//! milliseconds since the Unix epoch: `date -r <seconds>` shows it.

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

/// The size at which the log moves to `voice.log.1` and starts again.
const LIMIT: u64 = 128 * 1024;

static LOG: OnceLock<Mutex<File>> = OnceLock::new();

/// Open `path` for appending. An old log moves aside when it is large.
fn open_file(path: &Path) -> Option<File> {
    if fs::metadata(path).is_ok_and(|m| m.len() > LIMIT) {
        let mut old = path.as_os_str().to_owned();
        old.push(".1");
        // A failed move only lets the log grow.
        let _moved = fs::rename(path, old);
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// The dev app is the one whose data folder name ends in `.dev`.
pub(crate) fn is_dev(data_dir: &Path) -> bool {
    data_dir
        .file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with(".dev"))
        || crate::test_copy::is_test_data(data_dir)
}

/// Start the log in the data folder, in the dev app only.
pub(crate) fn install(data_dir: &Path) {
    if !is_dev(data_dir) {
        return;
    }
    let path: PathBuf = data_dir.join("voice.log");
    if let Some(file) = open_file(&path) {
        // A second call keeps the first file.
        let _kept = LOG.set(Mutex::new(file));
    }
}

/// One line for `voice.log` only, in the dev app. It can hold the user's words.
pub(crate) fn trace(message: &str) {
    if let Some(file) = LOG.get() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        // A full disk must not stop the voice input.
        let _written = writeln!(
            file.lock().unwrap_or_else(PoisonError::into_inner),
            "{now} {message}"
        );
    }
}

/// One line for stderr and, in the dev app, for `voice.log`.
pub(crate) fn line(message: &str) {
    // Nothing more can be done if stderr is closed.
    let _ignored: std::io::Result<()> = writeln!(std::io::stderr(), "voice: {message}");
    trace(message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_dev_folder_logs() {
        assert!(is_dev(Path::new("/x/com.yburlabs.agent-communicator.dev")));
        assert!(!is_dev(Path::new("/x/com.yburlabs.agent-communicator")));
    }

    #[test]
    fn a_large_log_moves_aside() {
        let dir = std::env::temp_dir().join(format!("voice-log-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("voice.log");
        fs::write(&path, vec![b'x'; usize::try_from(LIMIT).unwrap() + 1]).unwrap();
        assert!(open_file(&path).is_some(), "opens");
        assert!(dir.join("voice.log.1").exists(), "the old log moved");
        assert_eq!(fs::metadata(&path).unwrap().len(), 0, "a fresh log");
        fs::remove_dir_all(&dir).unwrap();
    }
}
