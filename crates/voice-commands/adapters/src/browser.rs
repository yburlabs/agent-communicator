//! Opens the weather page in Google Chrome.

use std::process::Command;

use voice_commands_contract::{Browser, CommandError};

const OPEN: &str = "/usr/bin/open";
const CHROME: &str = "com.google.Chrome";

/// Opens an address with `open`: Chrome first, the default browser if Chrome is missing.
#[derive(Debug, Default)]
pub struct ChromeBrowser;

fn run(args: &[&str]) -> bool {
    Command::new(OPEN)
        .args(args)
        .output()
        .is_ok_and(|out| out.status.success())
}

impl Browser for ChromeBrowser {
    fn open(&self, url: &str) -> Result<(), CommandError> {
        // The core builds the address. This check is the second lock: only https opens.
        if !url.starts_with("https://") {
            return Err(CommandError::Failed(format!("not an https address: {url}")));
        }
        if run(&["-b", CHROME, url]) || run(&[url]) {
            Ok(())
        } else {
            Err(CommandError::Failed(
                "no browser opened the page".to_owned(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_opens() {
        for url in [
            "file:///etc/passwd",
            "http://x.test",
            "javascript:1",
            "-a Calculator",
        ] {
            assert!(ChromeBrowser.open(url).is_err(), "{url}");
        }
    }
}
