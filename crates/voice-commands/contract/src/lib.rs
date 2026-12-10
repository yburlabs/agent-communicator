//! The public contract of the `voice-commands` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The language of a spoken request and of the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    /// Russian.
    Ru,
    /// English.
    En,
}

impl Language {
    /// The language code, such as `ru`.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Ru => "ru",
            Self::En => "en",
        }
    }
}

/// What the app can do for a voice command. This list is closed: see `ACTIONS` in the core crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Open the weather page in Chrome and read the weather aloud.
    ShowWeather {
        /// The spoken place. `None` means the city that the user set in the menu.
        place: Option<String>,
    },
}

/// A token that stops a running action. Clones share the flag.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// A token that is not cancelled.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancel the action.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Tells if the action was cancelled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    /// Tells if two tokens are the same one.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The weather now and today.
#[derive(Clone, Debug, PartialEq)]
pub struct Forecast {
    /// The name of the place, as the geocoder gives it.
    pub place: String,
    /// The temperature now, in degrees Celsius.
    pub temperature: f64,
    /// The highest temperature today.
    pub high: f64,
    /// The lowest temperature today.
    pub low: f64,
    /// The WMO weather code now.
    pub code: u8,
}

/// Why an action failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
    /// The user said stop.
    Cancelled,
    /// No place has this name.
    UnknownPlace,
    /// The network or a service failed.
    Failed(String),
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::UnknownPlace => f.write_str("unknown place"),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for CommandError {}

/// What the speaker reports while it talks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpeechEvent {
    /// The first sound starts.
    Started,
    /// A sentence starts.
    Sentence {
        /// The number of the sentence, from 0.
        index: usize,
        /// How many sentences there are.
        count: usize,
    },
    /// The speech ended.
    Finished,
    /// The speech failed.
    Failed(String),
}

/// Why the speaker cannot talk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpeechError {
    /// There is no speech engine.
    NotAvailable,
    /// The engine failed.
    Failed(String),
}

/// Speaks text aloud. It has the shape of `Speaker` in `speech-out-contract`:
/// when that crate lands, replace this trait and these two types with a re-export.
pub trait Speaker: Send + Sync {
    /// Start to speak `text` in `language` (a code such as `ru`) and return at once.
    ///
    /// # Errors
    ///
    /// Gives an error if there is no engine or it fails to start.
    fn speak(
        &self,
        text: &str,
        language: &str,
        events: Box<dyn Fn(SpeechEvent) + Send>,
    ) -> Result<(), SpeechError>;

    /// Stop the speech at once, in the middle of a sentence.
    fn stop(&self);
}

/// Gets the weather as numbers.
pub trait Weather: Send + Sync {
    /// The forecast for the first of `places` that exists.
    ///
    /// # Errors
    ///
    /// Gives `Cancelled` if `cancel` is set, `UnknownPlace` if no name matches, else `Failed`.
    fn forecast(
        &self,
        places: &[String],
        language: Language,
        cancel: &Cancel,
    ) -> Result<Forecast, CommandError>;
}

/// Opens the weather page. The core builds the address from a fixed template.
pub trait Browser: Send + Sync {
    /// Open the https address `url` in Google Chrome, else in the default browser.
    ///
    /// # Errors
    ///
    /// Gives an error if no browser opens it.
    fn open(&self, url: &str) -> Result<(), CommandError>;
}

/// The city that the user set once in the menu.
pub trait Settings: Send + Sync {
    /// The city, if the user set one.
    fn city(&self) -> Option<String>;
}

/// One row of the audit: a command that the app recognized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEntry {
    /// When it was heard, in milliseconds since the Unix epoch.
    pub at_ms: i64,
    /// The channel, such as `input:BuiltInMic`.
    pub channel: String,
    /// What the user said.
    pub heard: String,
    /// The command: `show_weather` or `stop`.
    pub command: String,
    /// The place for the weather, else empty.
    pub argument: String,
    /// What happened, such as `spoken`, `cancelled` or `asked for a city`.
    pub result: String,
}

/// Keeps the audit.
pub trait Audit: Send + Sync {
    /// Write one row. A failure is not the caller's problem.
    fn record(&self, entry: &AuditEntry);
}

/// Turns a finished command into a note of kind task. The app implements it with `voice-notes`.
pub trait Memo: Send + Sync {
    /// Write the note for `entry`. A failure is not the caller's problem.
    fn note(&self, entry: &AuditEntry);
}

/// What the voice input tells the commands: the words as they come.
pub trait Listener: Send + Sync {
    /// The open words of an utterance, which can still change.
    fn partial(&self, channel: &str, text: &str, now_ms: i64);

    /// A finished turn.
    fn turn(&self, channel: &str, text: &str, now_ms: i64);
}
