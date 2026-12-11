//! The public contract of the `model-registry` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::path::PathBuf;

/// What a model is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A voice that reads text aloud.
    Tts,
    /// A speech recognizer.
    Asr,
    /// A detector of speech in sound.
    Vad,
    /// A library that a model needs to run.
    Runtime,
    /// A model of the Dexter note taker.
    Dexter,
}

/// How a model gets onto this Mac.
///
/// Apple's Background Assets has no backend here. Its managed asset packs
/// need packs that we build with Apple's packaging tool and serve over HTTPS, so we
/// would host and repackage third-party models. The license of Silero (CC
/// BY-NC-SA) forbids that, and the hosting would cost the business money.
/// Apple's docs also do not say that an app outside the App Store, signed
/// with Developer ID, can use self-hosted packs. The `Download` backend
/// fetches each file from its own source with `curl` and checks its SHA-256.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// macOS has it, such as an Apple voice. Nothing to install. No public API
    /// downloads a voice, so the menu opens Spoken Content in System Settings.
    System,
    /// The app bundle holds the files.
    Bundled,
    /// The app downloads the files after the user agrees.
    Download,
    /// As `Download`, and the app also builds a Python environment for the files
    /// with the bundled `uv`, from pinned wheels (`Entry::python`).
    Python,
}

/// What to do with a downloaded file once its checksum is right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unpack {
    /// Keep the file as it is.
    Keep,
    /// Unpack a `.tar.gz` into a folder of the entry, and delete the archive.
    Tar(String),
    /// Unpack a ZIP file (such as a Python wheel) into a folder of the entry,
    /// and delete the archive.
    Zip(String),
}

/// One file of a model, pinned by its SHA-256.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteFile {
    /// What to do with the file after the download.
    pub unpack: Unpack,
    /// The path inside the folder of the entry, such as `speech_tokenizer/config.json`.
    pub path: String,
    /// The address.
    pub url: String,
    /// The SHA-256, in lower case hex.
    pub sha256: String,
    /// The size in bytes.
    pub size: u64,
    /// The variant that the file belongs to, or empty for the whole entry.
    pub variant: String,
    /// What the file is for the engine, such as `model` or `config`. May be empty.
    pub role: String,
}

/// Where the files of a model come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// One ZIP file. It holds the folder `inner`, which becomes the entry.
    Zip {
        /// The address of the ZIP file.
        url: String,
        /// The SHA-256 of the ZIP file, in lower case hex.
        sha256: String,
        /// The size of the ZIP file in bytes.
        size: u64,
        /// The folder inside the ZIP file that holds the files.
        inner: String,
    },
    /// Single files, each in its place in the folder of the entry.
    Files(Vec<RemoteFile>),
    /// No files: macOS has the model.
    None,
}

/// The Python environment of a `Python` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PythonEnv {
    /// The version of `CPython` that `uv` installs, such as `3.12.16`.
    pub version: String,
    /// The pinned wheels, in the format of a `requirements.txt` file: one
    /// `name==version` and one or more `--hash=sha256:<hex>` for each wheel.
    pub requirements: String,
}

/// A voice or a model of one entry that the user picks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    /// The name that the engine knows, such as `female_0`.
    pub id: String,
    /// The name in the menu.
    pub title: String,
    /// The language code, or empty for the languages of the entry.
    pub language: String,
}

/// One model of the catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The name of the folder of the files, and the id that the API takes.
    pub id: String,
    /// The engine that uses the model, such as `vosk`. It is the name in the
    /// file `tts-voice`.
    pub engine: String,
    /// What the model is for.
    pub kind: Kind,
    /// The name in the menu.
    pub title: String,
    /// The language codes that the model speaks or hears.
    pub languages: Vec<String>,
    /// The license, which the confirm alert shows.
    pub license: String,
    /// What the confirm alert adds, such as the use that the license allows.
    pub notice: String,
    /// The model that the app uses until the user picks another. At most one
    /// `Tts` entry has it.
    pub default: bool,
    /// The app offers this model once, after the first launch. The offer is a
    /// better voice for the language of the entry: the user can say no.
    pub offer: bool,
    /// How the model gets onto this Mac.
    pub backend: Backend,
    /// The Python environment, for the `Python` backend.
    pub python: Option<PythonEnv>,
    /// Where the files come from.
    pub source: Source,
    /// A command that runs after all files are in place, with `@folder@` for
    /// the folder of the entry. The program is the first item. It is empty if none.
    pub finish: Vec<String>,
    /// The voices or models that the user picks.
    pub variants: Vec<Variant>,
}

impl Entry {
    /// The bytes to download.
    #[must_use]
    pub fn size(&self) -> u64 {
        match &self.source {
            Source::Zip { size, .. } => *size,
            Source::Files(files) => files.iter().map(|file| file.size).sum(),
            Source::None => 0,
        }
    }
}

/// Where a model is now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallState {
    /// Not on this Mac.
    Absent,
    /// The download runs. `done` of `total` bytes.
    Downloading {
        /// Bytes that came.
        done: u64,
        /// Bytes in all.
        total: u64,
    },
    /// The files came and are being checked and unpacked.
    Unpacking,
    /// The files are ready.
    Ready,
    /// The last try failed, and the text says why.
    Failed(String),
}

/// The models of the app, and what is on this Mac. This is the API for any
/// module that needs a model: ask for the entry, install it, read its folder.
pub trait ModelStore: Send + Sync {
    /// All the entries of the catalog, in catalog order.
    fn entries(&self) -> Vec<Entry>;

    /// The entry with this id.
    fn entry(&self, id: &str) -> Option<Entry> {
        self.entries().into_iter().find(|entry| entry.id == id)
    }

    /// Where the entry is now.
    fn state(&self, id: &str) -> InstallState;

    /// Start to install the entry, and return at once. It does nothing if the
    /// entry is ready or installs already.
    ///
    /// # Errors
    ///
    /// Returns a text if the entry is unknown or the install cannot start.
    fn install(&self, id: &str) -> Result<(), String>;

    /// Stop the install and remove what it wrote.
    fn cancel(&self, id: &str);

    /// Remove the files of the entry.
    ///
    /// # Errors
    ///
    /// Returns a text if the files cannot be removed.
    fn remove(&self, id: &str) -> Result<(), String>;

    /// The folder of the files, if the entry is ready.
    fn folder(&self, id: &str) -> Option<PathBuf>;
}
