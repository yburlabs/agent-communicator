//! The public contract of the `voice-commands` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A token that stops a running call. Clones share the flag.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// A token that is not cancelled.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancel the call.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Tells if the call was cancelled.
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

/// Why a call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
    /// The user said stop.
    Cancelled,
    /// The network or a service failed.
    Failed(String),
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for CommandError {}

/// One row of the audit: a command that the app recognized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEntry {
    /// When it was heard, in milliseconds since the Unix epoch.
    pub at_ms: i64,
    /// The channel, such as `input:BuiltInMic`.
    pub channel: String,
    /// What the user said.
    pub heard: String,
    /// The command, such as `stop`.
    pub command: String,
    /// What the command was given, else empty.
    pub argument: String,
    /// What happened, such as `stopped`.
    pub result: String,
}

/// Keeps the audit.
pub trait Audit: Send + Sync {
    /// Write one row. A failure is not the caller's problem.
    fn record(&self, entry: &AuditEntry);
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

/// Why the app does not use the screen.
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

/// Looks at one window of another app.
pub trait Screen: Send + Sync {
    /// Tells if the screen can be used now.
    ///
    /// # Errors
    ///
    /// Gives the reason if it cannot.
    fn ready(&self) -> Result<(), Unavailable>;

    /// The rectangle of the window that the app looks at.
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
