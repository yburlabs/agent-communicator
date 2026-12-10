//! The MCP Bundle (`.mcpb`) that Claude Desktop installs: a zip with a
//! `manifest.json` and a small shell script that starts the app as an MCP server.
//!
//! The script is a shim, so the manifest needs no command outside the bundle.
//! The app writes it at the moment of the click, with the path of the app that
//! runs now.

use std::io::{Cursor, Write};

use connector_contract::{ConnectError, ServerSpec};
use zip::CompressionMethod;
use zip::write::{SimpleFileOptions, ZipWriter};

/// The path of the shim inside the bundle.
const SHIM_PATH: &str = "server/run";

fn failed(what: &str, error: impl std::fmt::Display) -> ConnectError {
    ConnectError::Failed(format!("{what}: {error}"))
}

/// Quote a word for a POSIX shell: single quotes, and `'` as `'\''`.
fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// The text of `manifest.json` (MCPB manifest version 0.3).
pub(crate) fn manifest(spec: &ServerSpec) -> String {
    let manifest = serde_json::json!({
        "manifest_version": "0.3",
        "name": spec.name,
        "display_name": spec.title,
        "version": spec.version,
        "description": "Voice transcripts and a knowledge base of notes from the Agent Communicator app.",
        "author": { "name": "yburlabs" },
        "server": {
            "type": "binary",
            "entry_point": SHIM_PATH,
            "mcp_config": {
                "command": format!("${{__dirname}}/{SHIM_PATH}"),
                "args": []
            }
        },
        "compatibility": { "platforms": ["darwin"] }
    });
    serde_json::to_string_pretty(&manifest).unwrap_or_default()
}

/// The text of the shim: it runs the app in the MCP mode.
pub(crate) fn shim(spec: &ServerSpec) -> String {
    format!("#!/bin/sh\nexec {} mcp \"$@\"\n", quote(&spec.binary))
}

/// The bytes of the bundle.
pub(crate) fn build(spec: &ServerSpec) -> Result<Vec<u8>, ConnectError> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let plain = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("manifest.json", plain)
        .map_err(|e| failed("bundle", e))?;
    zip.write_all(manifest(spec).as_bytes())
        .map_err(|e| failed("bundle", e))?;
    zip.start_file(SHIM_PATH, plain.unix_permissions(0o755))
        .map_err(|e| failed("bundle", e))?;
    zip.write_all(shim(spec).as_bytes())
        .map_err(|e| failed("bundle", e))?;
    let done = zip.finish().map_err(|e| failed("bundle", e))?;
    Ok(done.into_inner())
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn spec() -> ServerSpec {
        ServerSpec {
            name: "agent-communicator-dev".to_owned(),
            title: "Agent Communicator (Dev)".to_owned(),
            binary:
                "/Users/me/Applications/AgentCommunicator Dev.app/Contents/MacOS/agent-communicator"
                    .to_owned(),
            version: "0.1.0".to_owned(),
        }
    }

    #[test]
    fn the_manifest_names_the_shim_and_the_server() {
        let json: serde_json::Value = serde_json::from_str(&manifest(&spec())).unwrap();
        assert_eq!(json["manifest_version"], "0.3", "version");
        assert_eq!(json["name"], "agent-communicator-dev", "dev name");
        assert_eq!(json["server"]["type"], "binary", "type");
        assert_eq!(json["server"]["entry_point"], "server/run", "entry");
        assert_eq!(
            json["server"]["mcp_config"]["command"], "${__dirname}/server/run",
            "command"
        );
    }

    #[test]
    fn the_shim_quotes_the_path() {
        let mut odd = spec();
        odd.binary = "/a b/it's".to_owned();
        assert_eq!(
            shim(&odd),
            "#!/bin/sh\nexec '/a b/it'\\''s' mcp \"$@\"\n",
            "quoted"
        );
    }

    #[test]
    fn the_bundle_is_a_zip_with_an_executable_shim() {
        let bytes = build(&spec()).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut names: Vec<String> = archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["manifest.json", "server/run"], "files");
        let mut shim_file = archive.by_name("server/run").unwrap();
        assert_eq!(
            shim_file.unix_mode().map(|m| m & 0o777),
            Some(0o755),
            "executable"
        );
        let mut text = String::new();
        shim_file.read_to_string(&mut text).unwrap();
        assert!(
            text.starts_with("#!/bin/sh\nexec '/Users/me/Applications/"),
            "{text}"
        );
    }
}
