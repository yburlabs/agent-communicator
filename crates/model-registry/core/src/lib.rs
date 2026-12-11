//! The domain and use cases of the `model-registry` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `model-registry-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use model_registry_contract::{Backend, Entry, Kind, PythonEnv, Source};

/// The models of the app: the entries of one catalog, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalog {
    entries: Vec<Entry>,
}

impl Catalog {
    /// Check the entries and keep them.
    ///
    /// # Errors
    ///
    /// Returns a text that names the first entry that breaks a rule: a repeated
    /// id, a download that is not `https`, a checksum that is not 64 hex digits,
    /// a path that leaves the folder, or a backend that does not fit the source.
    pub fn new(entries: Vec<Entry>) -> Result<Self, String> {
        for (index, entry) in entries.iter().enumerate() {
            if entries.iter().take(index).any(|other| other.id == entry.id) {
                return Err(format!("{}: the id is used twice", entry.id));
            }
            check(entry).map_err(|reason| format!("{}: {reason}", entry.id))?;
        }
        for kind in [Kind::Tts, Kind::Asr] {
            if entries
                .iter()
                .filter(|e| e.kind == kind && e.default)
                .count()
                > 1
            {
                return Err(format!("{kind:?}: more than one default"));
            }
        }
        Ok(Self { entries })
    }

    /// The entries, in catalog order.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The entry with this id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// The default entry of a kind, if the catalog marks one.
    #[must_use]
    pub fn default_of(&self, kind: Kind) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|entry| entry.kind == kind && entry.default)
    }

    /// The entries of one kind, in catalog order.
    pub fn of_kind(&self, kind: Kind) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(move |entry| entry.kind == kind)
    }
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_safe_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path.split('/').all(|part| !part.is_empty() && part != "..")
}

fn check(entry: &Entry) -> Result<(), String> {
    if entry.id.is_empty() || !is_safe_path(&entry.id) || entry.id.contains('/') {
        return Err("the id is not a folder name".to_owned());
    }
    if entry.languages.is_empty() {
        return Err("no language".to_owned());
    }
    match (entry.backend, entry.python.as_ref()) {
        (Backend::Python, Some(python)) => check_python(python)?,
        (Backend::Python, None) => return Err("a python entry needs [model.python]".to_owned()),
        (_, Some(_)) => return Err("only a python entry has [model.python]".to_owned()),
        (_, None) => {}
    }
    match (&entry.backend, &entry.source) {
        (Backend::System, Source::None) => Ok(()),
        (Backend::System, _) => Err("a system model has no files".to_owned()),
        (Backend::Bundled | Backend::Download | Backend::Python, Source::None) => {
            Err("no files".to_owned())
        }
        (backend, Source::Zip { url, sha256, .. }) => check_file(*backend, url, sha256),
        (backend, Source::Files(files)) => {
            if files.is_empty() {
                return Err("no files".to_owned());
            }
            for file in files {
                if !is_safe_path(&file.path) {
                    return Err(format!("{}: the path leaves the folder", file.path));
                }
                check_file(*backend, &file.url, &file.sha256)
                    .map_err(|reason| format!("{}: {reason}", file.path))?;
            }
            Ok(())
        }
    }
}

/// Each line of the requirements pins one wheel by version and by SHA-256, so
/// `uv pip install --require-hashes` takes nothing else: no URL, no index
/// option and no editable path.
fn check_python(python: &PythonEnv) -> Result<(), String> {
    let version_ok = !python.version.is_empty()
        && python
            .version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    if !version_ok {
        return Err("the Python version must look like 3.12.16".to_owned());
    }
    let mut lines = 0;
    for line in python
        .requirements
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        lines += 1;
        let mut words = line.split_whitespace();
        let pin = words.next().unwrap_or_default();
        let named = pin.split_once("==").is_some_and(|(name, version)| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                && !version.is_empty()
                && version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".+!_-".contains(&b))
        });
        let pins: Vec<&str> = words.collect();
        let sealed = !pins.is_empty()
            && pins
                .iter()
                .all(|w| w.strip_prefix("--hash=sha256:").is_some_and(is_sha256));
        if !named || !sealed {
            return Err(format!(
                "{line}: a wheel needs name==version and --hash=sha256:<hex>"
            ));
        }
    }
    if lines == 0 {
        return Err("no wheels".to_owned());
    }
    Ok(())
}

fn check_file(backend: Backend, url: &str, sha256: &str) -> Result<(), String> {
    if !is_sha256(sha256) {
        return Err("the SHA-256 is not 64 hex digits".to_owned());
    }
    if matches!(backend, Backend::Download | Backend::Python) && !url.starts_with("https://") {
        return Err("a download must use https".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use model_registry_contract::RemoteFile;
    use model_registry_contract::Unpack;

    use super::*;

    fn file(path: &str, sha: &str, url: &str) -> RemoteFile {
        RemoteFile {
            unpack: Unpack::Keep,
            path: path.to_owned(),
            url: url.to_owned(),
            sha256: sha.to_owned(),
            size: 7,
            variant: String::new(),
            role: String::new(),
        }
    }

    fn entry(id: &str, files: Vec<RemoteFile>) -> Entry {
        Entry {
            id: id.to_owned(),
            engine: "e".to_owned(),
            kind: Kind::Tts,
            title: "T".to_owned(),
            languages: vec!["ru".to_owned()],
            license: "MIT".to_owned(),
            notice: String::new(),
            default: false,
            offer: false,
            backend: Backend::Download,
            python: None,
            source: Source::Files(files),
            finish: Vec::new(),
            variants: Vec::new(),
        }
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn a_good_catalog_keeps_its_order_and_sums_the_size() {
        let good = entry(
            "a",
            vec![
                file("x", SHA, "https://h/x"),
                file("d/y", SHA, "https://h/y"),
            ],
        );
        let catalog =
            Catalog::new(vec![good, entry("b", vec![file("z", SHA, "https://h/z")])]).unwrap();
        assert_eq!(catalog.entries().len(), 2);
        assert_eq!(catalog.get("a").unwrap().size(), 14);
        assert_eq!(catalog.of_kind(Kind::Asr).count(), 0);
    }

    #[test]
    fn each_broken_rule_is_named() {
        let bad = |files: Vec<RemoteFile>| Catalog::new(vec![entry("a", files)]).unwrap_err();
        assert!(bad(vec![file("x", "abc", "https://h")]).contains("64 hex"));
        assert!(bad(vec![file("x", SHA, "http://h")]).contains("https"));
        assert!(bad(vec![file("../x", SHA, "https://h")]).contains("leaves"));
        assert!(bad(Vec::new()).contains("no files"));
        let twice = Catalog::new(vec![
            entry("a", vec![file("x", SHA, "https://h")]),
            entry("a", vec![file("x", SHA, "https://h")]),
        ]);
        assert!(twice.unwrap_err().contains("twice"));
    }

    #[test]
    fn one_default_for_a_kind_at_most() {
        let mut a = entry("a", vec![file("x", SHA, "https://h/x")]);
        let mut b = entry("b", vec![file("x", SHA, "https://h/x")]);
        a.default = true;
        let one = Catalog::new(vec![a.clone(), b.clone()]).unwrap();
        assert_eq!(one.default_of(Kind::Tts).unwrap().id, "a");
        assert!(one.default_of(Kind::Asr).is_none());
        b.default = true;
        assert!(Catalog::new(vec![a, b]).unwrap_err().contains("default"));
    }

    #[test]
    fn a_python_entry_pins_every_wheel_by_hash() {
        let wheel = |text: &str| PythonEnv {
            version: "3.12.16".to_owned(),
            requirements: text.to_owned(),
        };
        let mut python = entry("p", vec![file("x", SHA, "https://h/x")]);
        python.backend = Backend::Python;
        let good = format!(
            "# torch\ntorch==2.15.0 --hash=sha256:{SHA}\nnumpy==2.5.5 --hash=sha256:{SHA} --hash=sha256:{SHA}\n"
        );
        python.python = Some(wheel(&good));
        Catalog::new(vec![python.clone()]).unwrap();
        for bad in [
            "torch==2.15.0",
            "torch>=2 --hash=sha256:0123",
            "https://h/x.whl --hash=sha256:0123",
            "--index-url https://h",
            "",
        ] {
            python.python = Some(wheel(bad));
            Catalog::new(vec![python.clone()]).unwrap_err();
        }
        python.python = None;
        assert!(
            Catalog::new(vec![python.clone()])
                .unwrap_err()
                .contains("needs")
        );
        python.backend = Backend::Download;
        python.python = Some(wheel(&good));
        assert!(
            Catalog::new(vec![python])
                .unwrap_err()
                .contains("only a python")
        );
    }

    #[test]
    fn a_system_model_has_no_files() {
        let mut system = entry("apple", Vec::new());
        system.backend = Backend::System;
        system.source = Source::None;
        Catalog::new(vec![system.clone()]).unwrap();
        system.source = Source::Files(vec![file("x", SHA, "https://h")]);
        Catalog::new(vec![system]).unwrap_err();
    }
}
