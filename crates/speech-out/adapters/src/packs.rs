//! Voices that the app downloads on request, because they are too big to ship.
//!
//! A pack is one pinned ZIP file. The app downloads it with `curl` after the
//! user agreed, checks its SHA-256, unpacks it into the data folder and marks
//! it ready. Cancel stops the download and removes what it wrote.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use sha2::{Digest, Sha256};

/// The file that marks a folder as unpacked in full.
const READY: &str = ".ready";

/// A pinned ZIP file of voice files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    /// A short name for the folder, such as `vosk-ru-0.9`.
    pub id: String,
    /// The address of the ZIP file.
    pub url: String,
    /// The SHA-256 of the ZIP file, in lower case hex.
    pub sha256: String,
    /// The size of the ZIP file in bytes.
    pub size: u64,
    /// The folder inside the ZIP file that holds the files.
    pub inner: String,
}

/// Where a pack is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackState {
    /// Not on this Mac.
    Missing,
    /// The download runs. `done` of `total` bytes.
    Downloading {
        /// Bytes that came.
        done: u64,
        /// Bytes in all.
        total: u64,
    },
    /// The file came and is checked and unpacked.
    Unpacking,
    /// The files are ready in the folder.
    Ready,
    /// The last try failed, and the text says why.
    Failed(String),
}

#[derive(Clone, Debug)]
enum Phase {
    Downloading,
    Unpacking,
    Done,
    Failed(String),
}

struct Job {
    phase: Arc<Mutex<Phase>>,
    child: Arc<Mutex<Option<Child>>>,
    cancel: Arc<AtomicBool>,
}

/// The packs in one folder of the data folder.
pub struct Packs {
    root: PathBuf,
    jobs: Mutex<HashMap<String, Job>>,
}

impl std::fmt::Debug for Packs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Packs")
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Packs {
    /// Packs that live in `root`. Nothing is made until a download starts.
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            jobs: Mutex::new(HashMap::new()),
        }
    }

    fn folder_of(&self, pack: &Pack) -> PathBuf {
        self.root.join(&pack.id)
    }

    fn part_of(&self, pack: &Pack) -> PathBuf {
        self.root.join(format!("{}.zip.part", pack.id))
    }

    /// The folder of the files, if the pack is ready.
    #[must_use]
    pub fn folder(&self, pack: &Pack) -> Option<PathBuf> {
        let folder = self.folder_of(pack);
        folder.join(READY).is_file().then_some(folder)
    }

    /// Where the pack is now.
    #[must_use]
    pub fn state(&self, pack: &Pack) -> PackState {
        let phase = lock(&self.jobs)
            .get(&pack.id)
            .map(|job| lock(&job.phase).clone());
        match phase {
            Some(Phase::Downloading) => PackState::Downloading {
                done: fs::metadata(self.part_of(pack)).map_or(0, |m| m.len()),
                total: pack.size,
            },
            Some(Phase::Unpacking) => PackState::Unpacking,
            Some(Phase::Failed(reason)) => PackState::Failed(reason),
            Some(Phase::Done) | None if self.folder(pack).is_some() => PackState::Ready,
            Some(Phase::Done) | None => PackState::Missing,
        }
    }

    /// Start the download. It does nothing if the pack is ready or runs already.
    ///
    /// # Errors
    ///
    /// Returns a text if the folder or the thread cannot be made.
    pub fn start(&self, pack: &Pack) -> Result<(), String> {
        if matches!(
            self.state(pack),
            PackState::Ready | PackState::Downloading { .. } | PackState::Unpacking
        ) {
            return Ok(());
        }
        fs::create_dir_all(&self.root).map_err(|e| format!("{}: {e}", self.root.display()))?;
        let job = Job {
            phase: Arc::new(Mutex::new(Phase::Downloading)),
            child: Arc::new(Mutex::new(None)),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let run = Run {
            pack: pack.clone(),
            root: self.root.clone(),
            phase: Arc::clone(&job.phase),
            child: Arc::clone(&job.child),
            cancel: Arc::clone(&job.cancel),
        };
        lock(&self.jobs).insert(pack.id.clone(), job);
        thread::Builder::new()
            .name("pack-download".to_owned())
            .spawn(move || {
                *lock(&run.phase) = match run.go() {
                    Ok(()) => Phase::Done,
                    Err(reason) => Phase::Failed(reason),
                };
            })
            .map(drop)
            .map_err(|e| e.to_string())
    }

    /// Stop the download and remove the partial file.
    pub fn cancel(&self, pack: &Pack) {
        let job = lock(&self.jobs).remove(&pack.id);
        if let Some(job) = job {
            job.cancel.store(true, Ordering::Release);
            if let Some(running) = lock(&job.child).as_mut() {
                drop(running.kill());
            }
        }
        drop(fs::remove_file(self.part_of(pack)));
    }

    /// Remove the files of the pack and any partial file.
    ///
    /// # Errors
    ///
    /// Returns a text if the folder cannot be removed.
    pub fn remove(&self, pack: &Pack) -> Result<(), String> {
        self.cancel(pack);
        match fs::remove_dir_all(self.folder_of(pack)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

/// What the thread of one download holds.
struct Run {
    pack: Pack,
    root: PathBuf,
    phase: Arc<Mutex<Phase>>,
    child: Arc<Mutex<Option<Child>>>,
    cancel: Arc<AtomicBool>,
}

fn sha256_of(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(buffer.get(..read).unwrap_or_default());
    }
    let mut hex = String::new();
    for byte in hasher.finalize() {
        write!(hex, "{byte:02x}").map_err(|e| e.to_string())?;
    }
    Ok(hex)
}

impl Run {
    fn cancelled(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Acquire) {
            Err("cancelled".to_owned())
        } else {
            Ok(())
        }
    }

    fn go(&self) -> Result<(), String> {
        let part = self.root.join(format!("{}.zip.part", self.pack.id));
        // `-C -` goes on from a partial file that an earlier try left.
        let curl = Command::new("/usr/bin/curl")
            .args([
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "-C",
                "-",
                "--output",
            ])
            .arg(&part)
            .arg(&self.pack.url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("curl: {e}"))?;
        *lock(&self.child) = Some(curl);
        let download = loop {
            self.cancelled()?;
            let done = lock(&self.child)
                .as_mut()
                .and_then(|running| running.try_wait().transpose());
            match done {
                Some(Ok(finished)) => break finished,
                Some(Err(e)) => return Err(e.to_string()),
                None => thread::sleep(std::time::Duration::from_millis(100)),
            }
        };
        self.cancelled()?;
        if !download.success() {
            let mut why = String::new();
            if let Some(running) = lock(&self.child).as_mut()
                && let Some(mut stderr) = running.stderr.take()
            {
                drop(stderr.read_to_string(&mut why));
            }
            // A partial file of a failed try stays, so the next try resumes.
            return Err(format!("the download failed: {}", why.trim()));
        }
        *lock(&self.phase) = Phase::Unpacking;
        let found = sha256_of(&part)?;
        self.cancelled()?;
        if found != self.pack.sha256 {
            drop(fs::remove_file(&part));
            return Err("the file does not match its checksum".to_owned());
        }
        let unpacked = self.root.join(format!("{}.unpacking", self.pack.id));
        drop(fs::remove_dir_all(&unpacked));
        let unzip = Command::new("/usr/bin/unzip")
            .args(["-q", "-o"])
            .arg(&part)
            .arg("-d")
            .arg(&unpacked)
            .stdin(Stdio::null())
            .status()
            .map_err(|e| format!("unzip: {e}"))?;
        if !unzip.success() {
            drop(fs::remove_dir_all(&unpacked));
            return Err("the file does not unpack".to_owned());
        }
        self.cancelled()?;
        let folder = self.root.join(&self.pack.id);
        drop(fs::remove_dir_all(&folder));
        fs::rename(unpacked.join(&self.pack.inner), &folder).map_err(|e| e.to_string())?;
        fs::write(folder.join(READY), &self.pack.sha256).map_err(|e| e.to_string())?;
        drop(fs::remove_dir_all(&unpacked));
        drop(fs::remove_file(&part));
        // The job is over: the folder says the pack is ready.
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn zip_of(dir: &Path) -> (PathBuf, String) {
        let source = dir.join("src");
        fs::create_dir_all(source.join("voice")).unwrap();
        fs::write(source.join("voice/model.onnx"), b"model").unwrap();
        let zip = dir.join("voice.zip");
        let status = Command::new("/usr/bin/zip")
            .args(["-q", "-r"])
            .arg(&zip)
            .arg("voice")
            .current_dir(&source)
            .status()
            .unwrap();
        assert!(status.success());
        let sha = sha256_of(&zip).unwrap();
        (zip, sha)
    }

    fn pack(zip: &Path, sha: &str) -> Pack {
        Pack {
            id: "test-voice".to_owned(),
            url: format!("file://{}", zip.display()),
            sha256: sha.to_owned(),
            size: fs::metadata(zip).map_or(0, |m| m.len()),
            inner: "voice".to_owned(),
        }
    }

    fn wait_until(packs: &Packs, pack: &Pack, done: impl Fn(&PackState) -> bool) -> PackState {
        let start = Instant::now();
        loop {
            let state = packs.state(pack);
            if done(&state) {
                return state;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{state:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_pack_downloads_checks_and_unpacks() {
        let dir = tempfile::tempdir().unwrap();
        let (zip, sha) = zip_of(dir.path());
        let pack = pack(&zip, &sha);
        let packs = Packs::new(dir.path().join("voices"));
        assert_eq!(packs.state(&pack), PackState::Missing);
        packs.start(&pack).unwrap();
        wait_until(&packs, &pack, |s| *s == PackState::Ready);
        let folder = packs.folder(&pack).unwrap();
        assert_eq!(fs::read(folder.join("model.onnx")).unwrap(), b"model");
        assert!(
            !dir.path().join("voices/test-voice.zip.part").exists(),
            "no partial file"
        );
        // A new object sees the folder too: the state is on the disk.
        assert_eq!(
            Packs::new(dir.path().join("voices")).state(&pack),
            PackState::Ready
        );
    }

    #[test]
    fn a_file_with_the_wrong_checksum_is_refused_and_nothing_stays() {
        let dir = tempfile::tempdir().unwrap();
        let (zip, _) = zip_of(dir.path());
        let pack = pack(&zip, &"0".repeat(64));
        let packs = Packs::new(dir.path().join("voices"));
        packs.start(&pack).unwrap();
        let state = wait_until(&packs, &pack, |s| matches!(s, PackState::Failed(_)));
        assert!(matches!(state, PackState::Failed(why) if why.contains("checksum")));
        assert!(packs.folder(&pack).is_none());
        assert!(!dir.path().join("voices/test-voice.zip.part").exists());
    }

    #[test]
    fn a_missing_file_fails_and_remove_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let pack = pack(&dir.path().join("nothing.zip"), &"0".repeat(64));
        let packs = Packs::new(dir.path().join("voices"));
        packs.start(&pack).unwrap();
        wait_until(&packs, &pack, |s| matches!(s, PackState::Failed(_)));
        packs.remove(&pack).unwrap();
        assert_eq!(packs.state(&pack), PackState::Missing);
    }

    #[test]
    fn remove_deletes_a_ready_pack() {
        let dir = tempfile::tempdir().unwrap();
        let (zip, sha) = zip_of(dir.path());
        let pack = pack(&zip, &sha);
        let packs = Packs::new(dir.path().join("voices"));
        packs.start(&pack).unwrap();
        wait_until(&packs, &pack, |s| *s == PackState::Ready);
        packs.remove(&pack).unwrap();
        assert_eq!(packs.state(&pack), PackState::Missing);
        assert!(!dir.path().join("voices/test-voice").exists());
    }
}
