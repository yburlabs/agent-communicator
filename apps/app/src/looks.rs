//! The look sources of the app: the ledger for the live button, and plain
//! serials for previews.

use std::io::Write as _;

use button_look::{look_for, next_look};
use button_look_adapters::FileLedger;
use button_look_adapters::appkit::LookSource;
use button_look_contract::{ButtonLook, LookKey};

/// The key of a preview when the ledger cannot open.
const PREVIEW_KEY: LookKey = LookKey([0; 4]);

/// Gives a new look for each call from the ledger, so no serial comes twice.
/// It keeps no counter of its own: only the ledger counts.
#[derive(Debug)]
pub struct LedgerLooks {
    ledger: Option<FileLedger>,
}

impl LedgerLooks {
    /// Uses `ledger`, or only the fallback look if it did not open.
    #[must_use]
    pub fn new(ledger: Result<FileLedger, button_look_contract::LedgerError>) -> Self {
        Self {
            ledger: ledger.map_err(|error| log(&error.to_string())).ok(),
        }
    }
}

impl LookSource for LedgerLooks {
    /// The launch look comes from the ledger too, so it never repeats. If
    /// the ledger fails, the fallback stands in.
    fn first_look(&mut self) -> ButtonLook {
        self.next_look().unwrap_or_else(fallback_look)
    }

    /// Takes the next serial from the ledger. On an error it logs and gives
    /// no look, so the button keeps the current one.
    fn next_look(&mut self) -> Option<ButtonLook> {
        let ledger = self.ledger.as_mut()?;
        next_look(ledger)
            .map_err(|error| log(&error.to_string()))
            .ok()
    }
}

/// Gives the looks of `start`, `start + 1` and so on for `key`. It never
/// touches the ledger, so previews use no serial.
#[derive(Debug)]
pub struct PreviewLooks {
    key: LookKey,
    next: u64,
}

impl PreviewLooks {
    /// Starts at `start`, with the key of `ledger` if it opened.
    #[must_use]
    pub fn new(ledger: Option<&FileLedger>, start: u64) -> Self {
        Self {
            key: preview_key(ledger),
            next: start,
        }
    }
}

impl LookSource for PreviewLooks {
    fn first_look(&mut self) -> ButtonLook {
        let look = look_for(self.key, self.next);
        self.next = self.next.saturating_add(1);
        look
    }

    fn next_look(&mut self) -> Option<ButtonLook> {
        Some(self.first_look())
    }
}

/// Gives the key of `ledger`, or a fixed key if it did not open.
pub(crate) fn preview_key(ledger: Option<&FileLedger>) -> LookKey {
    ledger.map_or(PREVIEW_KEY, button_look_contract::LookLedger::key)
}

/// The look to show when the ledger fails: serial 0 of the fixed key, with
/// the `sparkles` symbol.
#[must_use]
pub fn fallback_look() -> ButtonLook {
    let mut look = look_for(PREVIEW_KEY, 0);
    look.glyph.symbol = "sparkles";
    look.glyph.filled = false;
    look
}

/// Reports a ledger error. The button still works, so it only logs.
pub(crate) fn log(message: &str) {
    // Nothing more can be done if stderr is closed.
    let _ignored: std::io::Result<()> =
        writeln!(std::io::stderr(), "button-look ledger: {message}");
}

#[cfg(test)]
mod tests {
    use button_look_adapters::appkit::LookSource;
    use button_look_contract::LedgerError;

    use super::{LedgerLooks, PreviewLooks, fallback_look};

    #[test]
    fn a_failed_ledger_gives_the_fallback() {
        let mut looks = LedgerLooks::new(Err(LedgerError::new("no disk")));
        assert_eq!(
            looks.first_look(),
            fallback_look(),
            "the fallback stands in at launch"
        );
        assert_eq!(looks.next_look(), None, "a click keeps the current look");
        assert_eq!(
            fallback_look().glyph.symbol,
            "sparkles",
            "the fallback shows sparkles"
        );
    }

    #[test]
    fn previews_count_up_from_the_start() {
        let mut looks = PreviewLooks::new(None, 41);
        assert_eq!(
            looks.first_look().serial,
            41,
            "the first preview is the start"
        );
        assert_eq!(
            looks.next_look().map(|look| look.serial),
            Some(42),
            "then the next serial"
        );
    }
}
