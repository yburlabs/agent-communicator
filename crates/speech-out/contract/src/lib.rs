//! The public contract of the `speech-out` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::fmt;

/// What happens while a text is read aloud. A speaker may call the handler
/// from any thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpeechEvent {
    /// The first sound is about to play.
    Started,
    /// The sentence at `index` (from 0) of `count` sentences starts to play.
    Sentence {
        /// The number of the sentence, from 0.
        index: usize,
        /// How many sentences the text has.
        count: usize,
    },
    /// The last sentence has played.
    Finished,
    /// The speech stopped because something failed. `Finished` does not follow.
    Failed(String),
}

/// Why a speaker cannot read a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpeechError {
    /// There is no engine, no voice for the language, or no sound output.
    /// The caller sends no events and can hide the play button.
    NotAvailable,
    /// The speaker failed. The text says why, for a log.
    Failed(String),
}

impl fmt::Display for SpeechError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAvailable => f.write_str("speech: not available"),
            Self::Failed(reason) => write!(f, "speech: {reason}"),
        }
    }
}

impl std::error::Error for SpeechError {}

/// Gets the events of one speech.
pub type SpeechHandler = Box<dyn Fn(SpeechEvent) + Send>;

/// Reads a text aloud. It is the only thing that the app and its screens
/// see: the engine behind it can change.
pub trait Speaker: Send + Sync {
    /// Read `text` aloud in `language` (a code such as `ru`), sentence by
    /// sentence. It stops any earlier speech first. `events` may run on any thread.
    ///
    /// # Errors
    ///
    /// Returns [`SpeechError::NotAvailable`] if no voice speaks `language`,
    /// and [`SpeechError::Failed`] if the speech cannot start.
    fn speak(&self, text: &str, language: &str, events: SpeechHandler) -> Result<(), SpeechError>;

    /// Stop the speech now. After `stop` returns, the old handler gets no more calls.
    fn stop(&self);

    /// Whether the speaker can read now. It is false while the user has picked
    /// no voice. A screen hides its play button then. It is true by default.
    fn available(&self) -> bool {
        true
    }
}

/// Sound that an engine made: mono samples from -1 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Audio {
    /// Samples for each second.
    pub sample_rate: u32,
    /// The samples.
    pub samples: Vec<f32>,
}

/// An engine that turns one sentence into sound. The speech worker runs one.
/// A new engine, such as another model, implements this trait and changes
/// nothing else.
pub trait Synthesizer {
    /// The language codes that this engine speaks, such as `ru`.
    fn languages(&self) -> Vec<String>;

    /// Make the sound of one `sentence` in `language`.
    ///
    /// # Errors
    ///
    /// Returns an error if the language is unknown or the engine fails.
    fn synthesize(&mut self, sentence: &str, language: &str) -> Result<Audio, SpeechError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_name_the_module() {
        assert_eq!(
            SpeechError::NotAvailable.to_string(),
            "speech: not available"
        );
        assert_eq!(
            SpeechError::Failed("boom".to_owned()).to_string(),
            "speech: boom"
        );
    }
}
