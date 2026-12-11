//! The [`ModelStore`] of the app: the catalog and what is on this Mac.

use std::path::PathBuf;

use model_registry::Catalog;
use model_registry_contract::{Backend, Entry, InstallState, ModelStore};

use crate::download::{Downloader, Tools};

/// The models of the catalog. A `Download` entry lives in `root/<id>`. A
/// `Bundled` entry lives in `bundled/<id>`'s place: the app gives the folder
/// that holds its files. A `System` entry has no folder.
pub struct Registry {
    catalog: Catalog,
    downloads: Downloader,
    bundled: Option<PathBuf>,
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Registry")
    }
}

impl Registry {
    /// A registry whose downloads go to `root`. `bundled` is the folder of the
    /// files that the app ships, if it has one.
    #[must_use]
    pub fn new(
        catalog: Catalog,
        root: PathBuf,
        bundled: Option<PathBuf>,
        tools: Option<Tools>,
    ) -> Self {
        Self {
            catalog,
            downloads: Downloader::new(root, tools),
            bundled,
        }
    }

    fn known(&self, id: &str) -> Result<&Entry, String> {
        self.catalog
            .get(id)
            .ok_or_else(|| format!("{id}: not in the catalog"))
    }
}

impl ModelStore for Registry {
    fn entries(&self) -> Vec<Entry> {
        self.catalog.entries().to_vec()
    }

    fn state(&self, id: &str) -> InstallState {
        self.catalog
            .get(id)
            .map_or(InstallState::Absent, |entry| match entry.backend {
                Backend::System => InstallState::Ready,
                Backend::Bundled if self.folder(id).is_some() => InstallState::Ready,
                Backend::Bundled => InstallState::Absent,
                Backend::Download | Backend::Python => self.downloads.state(entry),
            })
    }

    fn install(&self, id: &str) -> Result<(), String> {
        let entry = self.known(id)?;
        match entry.backend {
            Backend::Download | Backend::Python => self.downloads.start(entry),
            Backend::System | Backend::Bundled => Ok(()),
        }
    }

    fn cancel(&self, id: &str) {
        if let Some(entry) = self.catalog.get(id)
            && matches!(entry.backend, Backend::Download | Backend::Python)
        {
            self.downloads.cancel(entry);
        }
    }

    fn remove(&self, id: &str) -> Result<(), String> {
        let entry = self.known(id)?;
        match entry.backend {
            Backend::Download | Backend::Python => self.downloads.remove(entry),
            Backend::System | Backend::Bundled => Err(format!("{id}: this model is not removable")),
        }
    }

    fn folder(&self, id: &str) -> Option<PathBuf> {
        let entry = self.catalog.get(id)?;
        match entry.backend {
            Backend::System => None,
            Backend::Bundled => self.bundled.clone().filter(|folder| folder.is_dir()),
            Backend::Download | Backend::Python => self.downloads.folder(entry),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::parse;

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn registry(root: PathBuf, bundled: Option<PathBuf>) -> Registry {
        let text = format!(
            r#"
[[model]]
id = "apple"
engine = "system"
kind = "tts"
title = "Apple"
backend = "system"
languages = ["ru", "en"]
license = "Apple"

[[model]]
id = "piper"
engine = "piper"
kind = "tts"
title = "Piper"
backend = "bundled"
languages = ["ru"]
license = "CC0"
[[model.file]]
path = "p.onnx"
url = "https://h/p.onnx"
sha256 = "{SHA}"
size = 1

[[model]]
id = "big"
engine = "big"
kind = "tts"
title = "Big"
backend = "download"
languages = ["ru"]
license = "MIT"
[[model.file]]
path = "b.bin"
url = "https://h/b.bin"
sha256 = "{SHA}"
size = 1
"#
        );
        Registry::new(parse(&text).unwrap(), root, bundled, None)
    }

    #[test]
    fn each_backend_reports_its_own_state() {
        let dir = tempfile::tempdir().unwrap();
        let none = registry(dir.path().join("v"), None);
        assert_eq!(none.state("apple"), InstallState::Ready);
        assert!(none.folder("apple").is_none());
        assert_eq!(none.state("piper"), InstallState::Absent);
        assert_eq!(none.state("big"), InstallState::Absent);
        assert_eq!(none.state("nope"), InstallState::Absent);
        let shipped = registry(dir.path().join("v"), Some(dir.path().to_path_buf()));
        assert_eq!(shipped.state("piper"), InstallState::Ready);
        assert_eq!(shipped.entries().len(), 3);
        assert_eq!(shipped.entry("big").unwrap().title, "Big");
    }

    #[test]
    fn only_a_download_installs_and_removes() {
        let dir = tempfile::tempdir().unwrap();
        let store = registry(dir.path().join("v"), None);
        assert!(store.install("nope").is_err());
        assert!(store.remove("apple").is_err());
        store.install("apple").unwrap();
        store.remove("big").unwrap();
    }
}
