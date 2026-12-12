//! The public contract of the `dexter` module.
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

/// Why the model gave no decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelError {
    /// The user said stop.
    Cancelled,
    /// The network or a service failed.
    Failed(String),
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for ModelError {}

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

/// A picture of a window. The model gives its points relative to the picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Where the window is, on the screen.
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
    ) -> Result<Decision, ModelError>;
}
