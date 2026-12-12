//! The domain and use cases of the `voice-commands` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `voice-commands-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

mod detect;

use std::sync::{Arc, Mutex, PoisonError};

pub use detect::hear_stop;
use speech_out_contract::Speaker;
use voice_commands_contract::{Audit, AuditEntry, Listener};

/// The name of the stop command.
pub const STOP: &str = "stop";

/// How long a second stop is ignored after the first one, in milliseconds.
/// One utterance gives a partial and then a turn, and each says the same word.
const STOP_QUIET_MS: i64 = 2_000;

/// The ports of the commands.
pub struct Ports {
    /// Reads aloud.
    pub speaker: Option<Arc<dyn Speaker>>,
    /// The audit.
    pub audit: Arc<dyn Audit>,
}

impl std::fmt::Debug for Ports {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ports")
    }
}

/// Hears the words of the user and runs the one command: stop. It silences the speaker.
pub struct Commander {
    ports: Ports,
    last_stop_ms: Mutex<Option<i64>>,
}

impl std::fmt::Debug for Commander {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Commander")
    }
}

impl Commander {
    /// A commander with its ports.
    #[must_use]
    pub const fn new(ports: Ports) -> Self {
        Self {
            ports,
            last_stop_ms: Mutex::new(None),
        }
    }

    /// Silence the speaker, and write an audit row. A second stop within
    /// 2 s of the first one does nothing.
    pub fn stop(&self, channel: &str, heard: &str, now_ms: i64) {
        let quiet = {
            let mut last = self
                .last_stop_ms
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let quiet = last.is_some_and(|at| now_ms.saturating_sub(at) < STOP_QUIET_MS);
            if !quiet {
                *last = Some(now_ms);
            }
            quiet
        };
        if quiet {
            return;
        }
        if let Some(speaker) = &self.ports.speaker {
            speaker.stop();
        }
        self.ports.audit.record(&AuditEntry {
            at_ms: now_ms,
            channel: channel.to_owned(),
            heard: heard.to_owned(),
            command: STOP.to_owned(),
            argument: String::new(),
            result: "stopped".to_owned(),
        });
    }

    fn hear(&self, channel: &str, text: &str, now_ms: i64) {
        // A command comes only from the user's own microphone: a video or a call never stops anything.
        if channel.starts_with("input:") && hear_stop(text) {
            self.stop(channel, text, now_ms);
        }
    }
}

impl Listener for Commander {
    /// Words that are not final. `stop` reacts to them, so it reacts within a second.
    fn partial(&self, channel: &str, text: &str, now_ms: i64) {
        self.hear(channel, text, now_ms);
    }

    fn turn(&self, channel: &str, text: &str, now_ms: i64) {
        self.hear(channel, text, now_ms);
    }
}

#[cfg(test)]
mod tests {
    use speech_out_contract::{SpeechError, SpeechHandler};

    use super::*;

    #[derive(Default)]
    struct Log(Mutex<Vec<String>>);

    impl Log {
        fn add(&self, line: impl Into<String>) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(line.into());
        }

        fn lines(&self) -> Vec<String> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }
    }

    struct FakeSpeaker(Arc<Log>);

    impl Speaker for FakeSpeaker {
        fn speak(&self, text: &str, language: &str, _e: SpeechHandler) -> Result<(), SpeechError> {
            self.0.add(format!("speak {language}: {text}"));
            Ok(())
        }

        fn stop(&self) {
            self.0.add("speaker stop");
        }
    }

    #[derive(Default)]
    struct Rows(Mutex<Vec<AuditEntry>>);

    impl Audit for Rows {
        fn record(&self, entry: &AuditEntry) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(entry.clone());
        }
    }

    fn build() -> (Commander, Arc<Log>, Arc<Rows>) {
        let log = Arc::new(Log::default());
        let rows = Arc::new(Rows::default());
        let ports = Ports {
            speaker: Some(Arc::new(FakeSpeaker(Arc::clone(&log)))),
            audit: Arc::<Rows>::clone(&rows),
        };
        (Commander::new(ports), log, rows)
    }

    fn audited(rows: &Rows) -> Vec<(String, String)> {
        rows.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|r| (r.command.clone(), r.result.clone()))
            .collect()
    }

    #[test]
    fn only_input_channels_stop_anything() {
        let (commander, log, rows) = build();
        commander.turn("output:com.google.Chrome", "стоп", 1);
        commander.partial("output:com.google.Chrome", "стоп", 5);
        assert!(log.lines().is_empty(), "a video cannot stop anything");
        assert!(audited(&rows).is_empty(), "no audit row");
    }

    #[test]
    fn stop_silences_the_speaker_and_is_audited() {
        let (commander, log, rows) = build();
        commander.turn("input:mic", "Стоп.", 1_000);
        assert_eq!(log.lines(), ["speaker stop"]);
        assert_eq!(audited(&rows), [("stop".to_owned(), "stopped".to_owned())]);
    }

    #[test]
    fn speech_with_no_stop_does_nothing() {
        let (commander, log, rows) = build();
        commander.turn("input:mic", "мы остановились на светофоре", 1);
        commander.partial("input:mic", "покажи мне код", 2);
        assert!(log.lines().is_empty(), "the speaker was not touched");
        assert!(audited(&rows).is_empty(), "no audit row");
    }

    #[test]
    fn a_partial_stop_and_its_turn_stop_once() {
        let (commander, log, rows) = build();
        commander.partial("input:mic", "стоп", 2_000);
        commander.turn("input:mic", "Стоп.", 2_300);
        assert_eq!(log.lines(), ["speaker stop"], "the second stop is quiet");
        assert_eq!(audited(&rows).len(), 1);
        commander.turn("input:mic", "стоп", 4_500);
        assert_eq!(audited(&rows).len(), 2, "a stop after 2 s counts");
    }
}
