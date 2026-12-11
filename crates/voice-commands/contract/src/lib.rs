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

/// A point on the screen, in points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    /// Distance from the left edge.
    pub x: i32,
    /// Distance from the top edge.
    pub y: i32,
}

/// A rectangle on the screen, in points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width, more than 0.
    pub width: i32,
    /// Height, more than 0.
    pub height: i32,
}

impl Rect {
    /// Tells if `point` is inside the rectangle. The right and bottom edges are outside.
    #[must_use]
    pub const fn contains(&self, point: Point) -> bool {
        point.x >= self.x
            && point.y >= self.y
            && point.x < self.x.saturating_add(self.width)
            && point.y < self.y.saturating_add(self.height)
    }

    /// The middle of the rectangle.
    #[must_use]
    pub const fn center(&self) -> Point {
        Point {
            x: self.x.saturating_add(self.width / 2),
            y: self.y.saturating_add(self.height / 2),
        }
    }
}

/// A picture of a window. The model gives its points relative to the picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Where the picture was taken, on the screen.
    pub rect: Rect,
    /// The picture as a PNG file.
    pub png: Vec<u8>,
}

/// What the model decides to do with a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Click here, in points from the top left corner of the picture.
    Click(Point),
    /// The task is done, or nothing in the picture fits it.
    Done,
}

/// Why the app does not use the screen for a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// The user did not download the model, or the helper is not there. The app stays silent.
    Off,
    /// The helper has no Accessibility permission.
    NoAccessibility,
    /// The helper has no Screen Recording permission.
    NoScreenRecording,
    /// The window that the app opened is not on the screen.
    NoWindow,
}

impl Unavailable {
    /// A short word for the audit.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::NoAccessibility => "no accessibility permission",
            Self::NoScreenRecording => "no screen recording permission",
            Self::NoWindow => "no window",
        }
    }
}

/// The time, as a port, because a pure crate has no clock.
pub trait Clock: Send + Sync {
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> i64;
}

/// Looks at the one browser window that the app opened.
pub trait Screen: Send + Sync {
    /// Tells if the screen can be used now.
    ///
    /// # Errors
    ///
    /// Gives the reason if it cannot.
    fn ready(&self) -> Result<(), Unavailable>;

    /// The rectangle of the window that the app opened for this command.
    fn window(&self) -> Option<Rect>;

    /// A picture of `window`.
    ///
    /// # Errors
    ///
    /// Gives `Cancelled` if `cancel` is set, else `Failed`.
    fn look(&self, window: Rect, cancel: &Cancel) -> Result<Frame, CommandError>;
}

/// Decides where to click. It is a model that runs in a sandboxed worker.
pub trait Model: Send + Sync {
    /// The next move for `instruction`, which the app wrote. It never comes from the user's words.
    ///
    /// # Errors
    ///
    /// Gives `Cancelled` if `cancel` is set, else `Failed`.
    fn decide(
        &self,
        frame: &Frame,
        instruction: &str,
        cancel: &Cancel,
    ) -> Result<Decision, CommandError>;
}

/// Moves the mouse. The helper refuses any point outside `window`.
pub trait Hands: Send + Sync {
    /// Click at `at`, which is inside `window`.
    ///
    /// # Errors
    ///
    /// Gives an error if the click did not happen.
    fn click(&self, at: Point, window: Rect) -> Result<(), CommandError>;

    /// Scroll by `dy` lines at `at`, which is inside `window`. A negative `dy` scrolls down.
    ///
    /// # Errors
    ///
    /// Gives an error if the scroll did not happen.
    fn scroll(&self, at: Point, dy: i32, window: Rect) -> Result<(), CommandError>;

    /// Release every button and stop. The core calls it at each end of a run.
    fn release_all(&self);
}

/// The three ports that let the app use the screen after it opens a page.
#[derive(Clone)]
pub struct Pilot {
    /// Looks at the window.
    pub screen: Arc<dyn Screen>,
    /// Decides where to click.
    pub model: Arc<dyn Model>,
    /// Clicks and scrolls.
    pub hands: Arc<dyn Hands>,
    /// The time.
    pub clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for Pilot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pilot")
    }
}
