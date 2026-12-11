//! Read the catalog: the file `models.toml`.
//!
//! One `[[model]]` table is one entry. A model has `[[model.file]]` tables
//! (single files) or one `[model.zip]` table. A `python` entry has a
//! `[model.python]` table: the version of `CPython` and the pinned wheels. `[[model.voice]]` tables name
//! what the user picks. `unpack` is `tar:<folder>` or `zip:<folder>`.

use model_registry::Catalog;
use model_registry_contract::{
    Backend, Entry, Kind, PythonEnv, RemoteFile, Source, Unpack, Variant,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct File {
    model: Vec<Model>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    id: String,
    engine: String,
    kind: String,
    title: String,
    backend: String,
    languages: Vec<String>,
    license: String,
    #[serde(default)]
    notice: String,
    #[serde(default)]
    default: bool,
    #[serde(default)]
    offer: bool,
    /// Read by `models:fetch`, not by the app.
    #[serde(default, rename = "fetch_for_tests")]
    _fetch_for_tests: bool,
    #[serde(default)]
    finish: Vec<String>,
    #[serde(default)]
    voice: Vec<Voice>,
    zip: Option<Zip>,
    python: Option<Python>,
    #[serde(default)]
    file: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Python {
    version: String,
    requirements: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Voice {
    id: String,
    title: String,
    #[serde(default)]
    language: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Zip {
    url: String,
    sha256: String,
    size: u64,
    inner: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    path: String,
    url: String,
    sha256: String,
    size: u64,
    unpack: Option<String>,
    /// Read by `models:fetch`, not by the app.
    #[serde(rename = "member")]
    _member: Option<String>,
    #[serde(default)]
    variant: String,
    #[serde(default)]
    role: String,
}

fn kind(text: &str) -> Result<Kind, String> {
    match text {
        "tts" => Ok(Kind::Tts),
        "asr" => Ok(Kind::Asr),
        "vad" => Ok(Kind::Vad),
        "runtime" => Ok(Kind::Runtime),
        "dexter" => Ok(Kind::Dexter),
        other => Err(format!("unknown kind {other}")),
    }
}

fn backend(text: &str) -> Result<Backend, String> {
    match text {
        "system" => Ok(Backend::System),
        "bundled" => Ok(Backend::Bundled),
        "download" => Ok(Backend::Download),
        "python" => Ok(Backend::Python),
        other => Err(format!("unknown backend {other}")),
    }
}

fn unpack(text: Option<&str>) -> Result<Unpack, String> {
    match text.map(|t| t.split_once(':').unwrap_or((t, ""))) {
        None => Ok(Unpack::Keep),
        Some(("tar", folder)) => Ok(Unpack::Tar(folder.to_owned())),
        Some(("zip", folder)) => Ok(Unpack::Zip(folder.to_owned())),
        Some((other, _)) => Err(format!("unknown unpack {other}")),
    }
}

fn entry(model: Model) -> Result<Entry, String> {
    let source = match (model.zip, model.file.is_empty()) {
        (Some(zip), true) => Source::Zip {
            url: zip.url,
            sha256: zip.sha256,
            size: zip.size,
            inner: zip.inner,
        },
        (None, false) => Source::Files(
            model
                .file
                .into_iter()
                .map(|item| {
                    Ok(RemoteFile {
                        unpack: unpack(item.unpack.as_deref())?,
                        path: item.path,
                        url: item.url,
                        sha256: item.sha256,
                        size: item.size,
                        variant: item.variant,
                        role: item.role,
                    })
                })
                .collect::<Result<_, String>>()?,
        ),
        (None, true) => Source::None,
        (Some(_), false) => return Err("a zip and files together".to_owned()),
    };
    Ok(Entry {
        kind: kind(&model.kind)?,
        backend: backend(&model.backend)?,
        id: model.id,
        engine: model.engine,
        title: model.title,
        languages: model.languages,
        license: model.license,
        notice: model.notice,
        default: model.default,
        offer: model.offer,
        source,
        python: model.python.map(|python| PythonEnv {
            version: python.version,
            requirements: python.requirements,
        }),
        finish: model.finish,
        variants: model
            .voice
            .into_iter()
            .map(|voice| Variant {
                id: voice.id,
                title: voice.title,
                language: voice.language,
            })
            .collect(),
    })
}

/// Read and check the catalog.
///
/// # Errors
///
/// Returns a text that names the entry if the TOML is not valid or an entry breaks a rule.
pub fn parse(text: &str) -> Result<Catalog, String> {
    let file: File = toml::from_str(text).map_err(|e| e.to_string())?;
    let entries = file
        .model
        .into_iter()
        .map(|model| {
            let id = model.id.clone();
            entry(model).map_err(|reason| format!("{id}: {reason}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Catalog::new(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn text(extra: &str) -> String {
        format!(
            r#"
[[model]]
id = "a"
engine = "e"
kind = "tts"
title = "A"
backend = "download"
languages = ["ru"]
license = "MIT"
{extra}
[[model.voice]]
id = "v"
title = "V"
[[model.file]]
path = "x.bin"
url = "https://h/x.bin"
sha256 = "{SHA}"
size = 3
unpack = "zip:lib"
role = "model"
"#
        )
    }

    #[test]
    fn a_model_with_files_and_voices_reads_whole() {
        let catalog = parse(&text("notice = \"n\"")).unwrap();
        let entry = catalog.get("a").unwrap();
        assert_eq!(entry.kind, Kind::Tts);
        assert_eq!(entry.notice, "n");
        assert_eq!(entry.variants.len(), 1);
        assert_eq!(entry.size(), 3);
        let Source::Files(files) = &entry.source else {
            panic!("files");
        };
        assert_eq!(files.first().unwrap().unpack, Unpack::Zip("lib".to_owned()));
    }

    #[test]
    fn a_wrong_name_or_a_broken_rule_is_an_error_that_names_the_entry() {
        assert!(parse(&text("colour = 1")).unwrap_err().contains("colour"));
        let bad = text("").replace("zip:lib", "rar:x");
        assert!(parse(&bad).unwrap_err().contains("a: unknown unpack"));
        let http = text("").replace("https://h", "http://h");
        assert!(parse(&http).unwrap_err().contains("https"));
    }
}
