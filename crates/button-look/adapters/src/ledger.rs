//! `FileLedger`: the click counter and the key in one small text file.

use button_look_contract::{LedgerError, LookKey, LookLedger};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::identity::app_id;

/// The folder inside the home folder that holds one folder for each app id.
const SUPPORT_FOLDER: &str = "Library/Application Support";
/// The name of the ledger file in the app folder.
const FILE_NAME: &str = "button-look.ledger";
/// The first line of every ledger file.
const HEADER: &str = "button-look ledger v1";

/// The name of the lock file in the app folder.
const LOCK_NAME: &str = "button-look.lock";

/// A `LookLedger` in a file.
///
/// It writes each new counter to a temporary file, flushes it to disk,
/// renames it over the old file and flushes the folder. So the file always
/// holds a whole state, even after a power loss. It holds an exclusive
/// lock on a lock file for its whole life, so only one process gives
/// serials: 2 processes would give the same serial.
#[derive(Debug)]
pub struct FileLedger {
    path: PathBuf,
    key: LookKey,
    next: u64,
    /// The open lock file. The system drops the lock when the file closes,
    /// also when the process ends.
    _lock: File,
}

impl FileLedger {
    /// Open the ledger in `~/Library/Application Support/<app id>/`, with
    /// the id from [`app_id`]. So a dev build never opens the ledger of a
    /// release build.
    ///
    /// # Errors
    ///
    /// Returns an error if the home folder is unknown, or as `open` does.
    pub fn open_default() -> Result<Self, LedgerError> {
        let folder =
            default_folder().ok_or_else(|| LedgerError::new("the home folder is unknown"))?;
        Self::open(&folder)
    }

    /// Open the ledger in `folder`. If it has no ledger yet, make one with
    /// a new random key and the serial 0.
    ///
    /// # Errors
    ///
    /// Returns `LedgerError::InUse` if another process holds the ledger.
    /// Returns `LedgerError::Failed` if it cannot read or write the file,
    /// or if the file is damaged. It never resets a damaged file, because a
    /// reset would repeat old looks.
    pub fn open(folder: &Path) -> Result<Self, LedgerError> {
        fs::create_dir_all(folder).map_err(|e| failure("make the folder", folder, &e))?;
        if let Some(parent) = folder.parent() {
            sync_folder(parent)?;
        }
        let lock = lock(folder)?;
        // Every read and write below happens under the lock.
        let path = folder.join(FILE_NAME);
        match fs::read_to_string(&path) {
            Ok(text) => {
                let (key, next) = parse(&text).ok_or_else(|| {
                    LedgerError::new(format!("the ledger {} is damaged", path.display()))
                })?;
                Ok(Self {
                    path,
                    key,
                    next,
                    _lock: lock,
                })
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let ledger = Self {
                    key: new_key()?,
                    path,
                    next: 0,
                    _lock: lock,
                };
                ledger.store(0)?;
                Ok(ledger)
            }
            Err(error) => Err(failure("read the ledger", &path, &error)),
        }
    }

    /// Read the key of the default ledger without its lock, for previews
    /// while the app runs. The key never changes once the file exists.
    ///
    /// # Errors
    ///
    /// Returns an error if the home folder is unknown, or as `read_key` does.
    pub fn read_default_key() -> Result<Option<LookKey>, LedgerError> {
        let folder =
            default_folder().ok_or_else(|| LedgerError::new("the home folder is unknown"))?;
        Self::read_key(&folder)
    }

    /// Read the key of the ledger in `folder` without its lock. Gives
    /// `None` if the folder has no ledger yet.
    ///
    /// # Errors
    ///
    /// Returns `LedgerError::Failed` if it cannot read the file, or if the
    /// file is damaged.
    pub fn read_key(folder: &Path) -> Result<Option<LookKey>, LedgerError> {
        let path = folder.join(FILE_NAME);
        match fs::read_to_string(&path) {
            Ok(text) => parse(&text).map(|(key, _next)| Some(key)).ok_or_else(|| {
                LedgerError::new(format!("the ledger {} is damaged", path.display()))
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(failure("read the ledger", &path, &error)),
        }
    }

    fn store(&self, next: u64) -> Result<(), LedgerError> {
        let mut temporary = self.path.clone().into_os_string();
        temporary.push(".tmp");
        let temporary = PathBuf::from(temporary);
        let mut file =
            File::create(&temporary).map_err(|e| failure("write the ledger", &temporary, &e))?;
        file.write_all(render(self.key, next).as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|e| failure("write the ledger", &temporary, &e))?;
        fs::rename(&temporary, &self.path)
            .map_err(|e| failure("replace the ledger", &self.path, &e))?;
        self.path.parent().map_or(Ok(()), sync_folder)
    }
}

/// Take the exclusive lock of the ledger in `folder`, or fail with
/// `LedgerError::InUse` if another process holds it.
fn lock(folder: &Path) -> Result<File, LedgerError> {
    let path = folder.join(LOCK_NAME);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| failure("open the lock", &path, &e))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(LedgerError::InUse),
        Err(TryLockError::Error(error)) => Err(failure("lock", &path, &error)),
    }
}

/// Flush a folder's entries to disk, so a new or renamed file survives a
/// power loss.
fn sync_folder(folder: &Path) -> Result<(), LedgerError> {
    File::open(folder)
        .and_then(|handle| handle.sync_all())
        .map_err(|e| failure("flush the folder", folder, &e))
}

impl LookLedger for FileLedger {
    fn key(&self) -> LookKey {
        self.key
    }

    fn take_next(&mut self) -> Result<u64, LedgerError> {
        let serial = self.next;
        let after = serial.checked_add(1).ok_or(LedgerError::Exhausted)?;
        self.store(after)?;
        self.next = after;
        Ok(serial)
    }
}

fn default_folder() -> Option<PathBuf> {
    std::env::home_dir().map(|home| folder_for(&home, &app_id()))
}

/// Gives the data folder of the app with `app_id` in the `home` folder.
fn folder_for(home: &Path, app_id: &str) -> PathBuf {
    home.join(SUPPORT_FOLDER).join(app_id)
}

fn failure(action: &str, path: &Path, error: &std::io::Error) -> LedgerError {
    LedgerError::new(format!("cannot {action} {}: {error}", path.display()))
}

/// A key of 128 bits from the system's random source.
fn new_key() -> Result<LookKey, LedgerError> {
    let source = Path::new("/dev/urandom");
    let mut bytes = [0_u8; 16];
    File::open(source)
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|e| failure("read random bytes from", source, &e))?;
    let word = |i: usize| {
        let mut four = [0_u8; 4];
        four.copy_from_slice(bytes.get(i * 4..i * 4 + 4).unwrap_or(&[0; 4]));
        u32::from_be_bytes(four)
    };
    Ok(LookKey([word(0), word(1), word(2), word(3)]))
}

fn render(key: LookKey, next: u64) -> String {
    let [a, b, c, d] = key.0;
    format!("{HEADER}\nkey {a:08x} {b:08x} {c:08x} {d:08x}\nnext {next}\n")
}

fn parse(text: &str) -> Option<(LookKey, u64)> {
    let mut lines = text.lines();
    if lines.next()? != HEADER {
        return None;
    }
    let mut words = lines.next()?.strip_prefix("key ")?.split(' ');
    let mut word = || u32::from_str_radix(words.next()?, 16).ok();
    let key = LookKey([word()?, word()?, word()?, word()?]);
    if words.next().is_some() {
        return None;
    }
    let next = lines.next()?.strip_prefix("next ")?.parse().ok()?;
    lines.next().is_none().then_some((key, next))
}

#[cfg(test)]
mod tests {
    use super::{FILE_NAME, FileLedger, LOCK_NAME, default_folder, folder_for, parse, render};
    use crate::identity::{DEV_APP_ID, RELEASE_APP_ID};
    use button_look_contract::{LedgerError, LookKey, LookLedger};
    use std::fs;
    use std::path::{Path, PathBuf};

    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("button-look-{}-{name}", std::process::id()));
        let _ignored = fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn the_text_form_round_trips() {
        let key = LookKey([1, 0xdead_beef, 0, u32::MAX]);
        assert_eq!(
            parse(&render(key, 42)),
            Some((key, 42)),
            "render then parse"
        );
        assert_eq!(
            parse("button-look ledger v1\nkey 1 2 3\nnext 4\n"),
            None,
            "3 words"
        );
        assert_eq!(
            parse("button-look ledger v1\nkey 1 2 3 4 5\nnext 4\n"),
            None,
            "5 words"
        );
        assert_eq!(
            parse("other\nkey 1 2 3 4\nnext 4\n"),
            None,
            "a wrong header"
        );
        assert_eq!(
            parse("button-look ledger v1\nkey 1 2 3 4\nnext 4\nmore\n"),
            None,
            "extra line"
        );
    }

    #[test]
    fn serials_go_on_after_a_restart() {
        let dir = folder("restart");
        let mut first = FileLedger::open(&dir).unwrap();
        assert_eq!(first.take_next().unwrap(), 0, "a new ledger starts at 0");
        assert_eq!(first.take_next().unwrap(), 1, "then 1");
        let key = first.key();
        drop(first);
        let mut second = FileLedger::open(&dir).unwrap();
        assert_eq!(second.key(), key, "the key stays");
        assert_eq!(second.take_next().unwrap(), 2, "the counter goes on");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_damaged_ledger_is_an_error_and_stays() {
        let dir = folder("damaged");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(FILE_NAME), "garbage").unwrap();
        let error = FileLedger::open(&dir).unwrap_err();
        assert!(error.to_string().contains("damaged"), "{error}");
        assert_eq!(
            fs::read_to_string(dir.join(FILE_NAME)).unwrap(),
            "garbage",
            "no reset"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_last_serial_is_never_given() {
        let dir = folder("full");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(FILE_NAME), render(LookKey([1, 2, 3, 4]), u64::MAX)).unwrap();
        let mut ledger = FileLedger::open(&dir).unwrap();
        assert_eq!(
            ledger.take_next(),
            Err(LedgerError::Exhausted),
            "u64::MAX has no next serial"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_second_ledger_on_the_same_folder_is_in_use() {
        let dir = folder("locked");
        let mut first = FileLedger::open(&dir).unwrap();
        assert_eq!(
            FileLedger::open(&dir).unwrap_err(),
            LedgerError::InUse,
            "the lock keeps a second ledger out"
        );
        assert_eq!(
            first.take_next().unwrap(),
            0,
            "the first ledger still works"
        );
        drop(first);
        let mut again = FileLedger::open(&dir).unwrap();
        assert_eq!(
            again.take_next().unwrap(),
            1,
            "the lock ends with the ledger"
        );
        drop(again);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_temporary_file_stays_behind() {
        let dir = folder("clean");
        let mut ledger = FileLedger::open(&dir).unwrap();
        ledger.take_next().unwrap();
        let mut names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [FILE_NAME, LOCK_NAME],
            "only the ledger and the lock"
        );
        drop(ledger);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unreadable_folder_is_an_error() {
        let dir = folder("blocked");
        fs::create_dir_all(&dir).unwrap();
        // A folder in place of the ledger file cannot be read as text.
        fs::create_dir_all(dir.join(FILE_NAME)).unwrap();
        assert!(FileLedger::open(&dir).is_err(), "a folder is not a ledger");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_default_folder_is_in_application_support() {
        let folder = default_folder().unwrap();
        assert!(
            folder.ends_with(Path::new("Library/Application Support").join(DEV_APP_ID)),
            "with no bundle, the folder is the dev folder, not {}",
            folder.display()
        );
    }

    #[test]
    fn each_app_id_has_its_own_folder() {
        let home = Path::new("/Users/someone");
        assert_eq!(
            folder_for(home, "com.yburlabs.agent-communicator.dev"),
            Path::new(
                "/Users/someone/Library/Application Support/com.yburlabs.agent-communicator.dev"
            ),
            "a dev build keeps its ledger apart from a release build"
        );
        assert_ne!(
            folder_for(home, "com.yburlabs.agent-communicator.dev"),
            folder_for(home, RELEASE_APP_ID),
            "the dev and release folders differ"
        );
    }
}
