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

/// Where the files of a pack come from. Each address is pinned by a SHA-256.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// One ZIP file. It holds the folder `inner`, which becomes the pack.
    Zip {
        /// The address of the ZIP file.
        url: String,
        /// The SHA-256 of the ZIP file, in lower case hex.
        sha256: String,
        /// The folder inside the ZIP file that holds the files.
        inner: String,
    },
    /// Single files, each in its place in the folder of the pack.
    Files(Vec<RemoteFile>),
}

/// What to do with a downloaded file once its checksum is right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unpack {
    /// Keep the file as it is.
    Keep,
    /// Unpack a `.tar.gz` into a folder of the pack, and delete the archive.
    Tar(String),
    /// Unpack a ZIP file (such as a Python wheel) into a folder of the pack,
    /// and delete the archive.
    Zip(String),
}

/// One file of a pack that comes as single files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteFile {
    /// What to do with the file after the download.
    pub unpack: Unpack,
    /// The path inside the folder of the pack, such as `speech_tokenizer/config.json`.
    pub path: String,
    /// The address.
    pub url: String,
    /// The SHA-256, in lower case hex.
    pub sha256: String,
    /// The size in bytes.
    pub size: u64,
}

/// Voice files that the app downloads on request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    /// A short name for the folder, such as `vosk-ru-0.9`.
    pub id: String,
    /// The size of all the downloads in bytes.
    pub size: u64,
    /// A command that runs after all files are in place, with `@folder@` for the
    /// folder of the pack. The program is the first item. It is empty if none.
    pub finish: Vec<String>,
    /// Where the files come from.
    pub source: Source,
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

    /// Where the download writes until the files are checked.
    fn part_of(&self, pack: &Pack) -> PathBuf {
        match pack.source {
            Source::Zip { .. } => self.root.join(format!("{}.zip.part", pack.id)),
            Source::Files(_) => self.root.join(format!("{}.files", pack.id)),
        }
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
                done: size_of(&self.part_of(pack)),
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
        let part = self.part_of(pack);
        drop(fs::remove_file(&part));
        drop(fs::remove_dir_all(&part));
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

/// The bytes in a file, or in all the files under a folder.
fn size_of(path: &Path) -> u64 {
    let Ok(meta) = fs::metadata(path) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    fs::read_dir(path).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .map(|entry| size_of(&entry.path()))
            .sum()
    })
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

    /// Download `url` to `part`. A partial file of an earlier try goes on.
    fn fetch(&self, url: &str, part: &Path) -> Result<(), String> {
        if let Some(parent) = part.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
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
            .arg(part)
            .arg(url)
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
        if download.success() {
            return Ok(());
        }
        let mut why = String::new();
        if let Some(running) = lock(&self.child).as_mut()
            && let Some(mut stderr) = running.stderr.take()
        {
            drop(stderr.read_to_string(&mut why));
        }
        // A partial file of a failed try stays, so the next try resumes.
        Err(format!("the download failed: {}", why.trim()))
    }

    /// Check the file against its pin. A file that does not match goes away.
    fn verify(&self, file: &Path, sha256: &str) -> Result<(), String> {
        let found = sha256_of(file)?;
        self.cancelled()?;
        if found == sha256 {
            return Ok(());
        }
        drop(fs::remove_file(file));
        Err("the file does not match its checksum".to_owned())
    }

    /// Get one file of a `Files` pack: skip it if it is whole, else download it.
    fn get_file(&self, dir: &Path, file: &RemoteFile) -> Result<(), String> {
        let target = dir.join(&file.path);
        let unpacked = dir.join(format!("{}.unpacked", file.path));
        if !unpacked.is_file() {
            if !(target.is_file() && self.verify(&target, &file.sha256).is_ok()) {
                let part = dir.join(format!("{}.part", file.path));
                self.fetch(&file.url, &part)?;
                self.verify(&part, &file.sha256)?;
                fs::rename(&part, &target).map_err(|e| e.to_string())?;
            }
            if file.unpack != Unpack::Keep {
                self.unpack(dir, &target, &file.unpack)?;
                fs::write(&unpacked, "").map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    /// Run the `finish` command of the pack on its folder.
    fn finish(&self, dir: &Path) -> Result<(), String> {
        let folder = dir.to_string_lossy();
        let mut words = self
            .pack
            .finish
            .iter()
            .map(|word| word.replace("@folder@", &folder));
        let Some(program) = words.next() else {
            return Ok(());
        };
        let status = Command::new(&program)
            .args(words)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("{program}: {e}"))?;
        if status.success() {
            self.cancelled()
        } else {
            Err("the last step of the install failed".to_owned())
        }
    }

    /// Unpack one archive with the tools of macOS, then delete it.
    fn unpack(&self, dir: &Path, archive: &Path, how: &Unpack) -> Result<(), String> {
        *lock(&self.phase) = Phase::Unpacking;
        let (tool, args, into) = match how {
            Unpack::Keep => return Ok(()),
            Unpack::Tar(into) => ("/usr/bin/tar", vec!["-xzf"], into),
            Unpack::Zip(into) => ("/usr/bin/unzip", vec!["-q", "-o"], into),
        };
        let target = dir.join(into);
        fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        let mut command = Command::new(tool);
        command.args(args).arg(archive);
        command.arg(if matches!(how, Unpack::Tar(_)) {
            "-C"
        } else {
            "-d"
        });
        let status = command
            .arg(&target)
            .stdin(Stdio::null())
            .status()
            .map_err(|e| format!("{tool}: {e}"))?;
        if !status.success() {
            return Err("the file does not unpack".to_owned());
        }
        drop(fs::remove_file(archive));
        self.cancelled()
    }

    fn go(&self) -> Result<(), String> {
        let folder = self.root.join(&self.pack.id);
        match &self.pack.source {
            Source::Zip { url, sha256, inner } => {
                let part = self.root.join(format!("{}.zip.part", self.pack.id));
                self.fetch(url, &part)?;
                *lock(&self.phase) = Phase::Unpacking;
                self.verify(&part, sha256)?;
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
                drop(fs::remove_dir_all(&folder));
                fs::rename(unpacked.join(inner), &folder).map_err(|e| e.to_string())?;
                drop(fs::remove_dir_all(&unpacked));
                drop(fs::remove_file(&part));
                fs::write(folder.join(READY), sha256).map_err(|e| e.to_string())?;
            }
            Source::Files(files) => {
                // Each file is checked when it is whole, so a restart skips it.
                let dir = self.root.join(format!("{}.files", self.pack.id));
                let mut seal = Sha256::new();
                for file in files {
                    seal.update(file.sha256.as_bytes());
                    self.get_file(&dir, file)?;
                }
                *lock(&self.phase) = Phase::Unpacking;
                self.finish(&dir)?;
                drop(fs::remove_dir_all(&folder));
                fs::rename(&dir, &folder).map_err(|e| e.to_string())?;
                let mut hex = String::new();
                for byte in seal.finalize() {
                    write!(hex, "{byte:02x}").map_err(|e| e.to_string())?;
                }
                fs::write(folder.join(READY), hex).map_err(|e| e.to_string())?;
            }
        }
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
            finish: Vec::new(),
            id: "test-voice".to_owned(),
            size: fs::metadata(zip).map_or(0, |m| m.len()),
            source: Source::Zip {
                url: format!("file://{}", zip.display()),
                sha256: sha.to_owned(),
                inner: "voice".to_owned(),
            },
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

    #[test]
    fn single_files_download_into_their_places_and_a_bad_one_stops_the_pack() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"alpha").unwrap();
        fs::write(dir.path().join("b.txt"), b"beta").unwrap();
        let remote = |name: &str, path: &str, sha: String| RemoteFile {
            unpack: Unpack::Keep,
            path: path.to_owned(),
            url: format!("file://{}", dir.path().join(name).display()),
            sha256: sha,
            size: 0,
        };
        let sha_a = sha256_of(&dir.path().join("a.txt")).unwrap();
        let sha_b = sha256_of(&dir.path().join("b.txt")).unwrap();
        let good = Pack {
            finish: Vec::new(),
            id: "files".to_owned(),
            size: 9,
            source: Source::Files(vec![
                remote("a.txt", "a.txt", sha_a),
                remote("b.txt", "sub/b.txt", sha_b),
            ]),
        };
        let packs = Packs::new(dir.path().join("voices"));
        packs.start(&good).unwrap();
        wait_until(&packs, &good, |s| *s == PackState::Ready);
        let folder = packs.folder(&good).unwrap();
        assert_eq!(fs::read(folder.join("a.txt")).unwrap(), b"alpha");
        assert_eq!(fs::read(folder.join("sub/b.txt")).unwrap(), b"beta");

        let bad = Pack {
            finish: Vec::new(),
            id: "bad".to_owned(),
            size: 5,
            source: Source::Files(vec![remote("a.txt", "a.txt", "0".repeat(64))]),
        };
        packs.start(&bad).unwrap();
        wait_until(&packs, &bad, |s| matches!(s, PackState::Failed(_)));
        assert!(packs.folder(&bad).is_none());
    }

    #[test]
    fn archives_unpack_into_their_folders_and_the_finish_command_runs() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir_all(src.join("tree/inner")).unwrap();
        fs::write(src.join("tree/inner/t.txt"), "tar").unwrap();
        fs::write(src.join("z.txt"), "zip").unwrap();
        let run = |program: &str, args: &[&str], cwd: &Path| {
            assert!(
                Command::new(program)
                    .args(args)
                    .current_dir(cwd)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        run("/usr/bin/tar", &["-czf", "../a.tar.gz", "tree"], &src);
        run("/usr/bin/zip", &["-q", "../b.zip", "z.txt"], &src);
        let remote = |name: &str, unpack: Unpack| RemoteFile {
            unpack,
            path: name.to_owned(),
            url: format!("file://{}", dir.path().join(name).display()),
            sha256: sha256_of(&dir.path().join(name)).unwrap(),
            size: 0,
        };
        let pack = Pack {
            finish: vec!["/usr/bin/touch".to_owned(), "@folder@/finished".to_owned()],
            id: "archives".to_owned(),
            size: 0,
            source: Source::Files(vec![
                remote("a.tar.gz", Unpack::Tar(String::new())),
                remote("b.zip", Unpack::Zip("lib/site".to_owned())),
            ]),
        };
        let packs = Packs::new(dir.path().join("voices"));
        packs.start(&pack).unwrap();
        wait_until(&packs, &pack, |s| *s == PackState::Ready);
        let folder = packs.folder(&pack).unwrap();
        assert_eq!(fs::read(folder.join("tree/inner/t.txt")).unwrap(), b"tar");
        assert_eq!(fs::read(folder.join("lib/site/z.txt")).unwrap(), b"zip");
        assert!(folder.join("finished").is_file());
        assert!(!folder.join("a.tar.gz").exists());
    }
}
