//! The public contract of the `dictation` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::fmt;

/// The sample rate of all audio in this module: 16 kHz, mono, `f32`.
pub const SAMPLE_RATE_HZ: u32 = 16_000;

/// Where dictation is, from the click that starts it to the end of the turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListeningState {
    /// Nothing runs.
    Idle,
    /// The microphone and the recognizer start.
    Starting,
    /// The app hears the user.
    Listening,
    /// The microphone is off. The recognizer gives its last words.
    Finishing,
    /// Dictation cannot run. The reason is for the user.
    Unavailable {
        /// Why dictation cannot run.
        reason: String,
    },
}

/// One recognized word, with its time in seconds from the start of the session.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    /// The word as written, with its punctuation.
    pub text: String,
    /// When the word starts.
    pub start: f64,
    /// When the word ends.
    pub end: f64,
}

/// What a recognizer reports while it hears audio.
#[derive(Clone, Debug, PartialEq)]
pub enum TranscriptEvent {
    /// Words that are not final. They replace the previous partial text.
    Partial {
        /// The open text.
        text: String,
    },
    /// Final words. They are appended to the session text.
    Commit {
        /// The final words.
        words: Vec<Word>,
    },
    /// Words that replace all the committed words that are not yet in a turn.
    Replace {
        /// The new words.
        words: Vec<Word>,
    },
    /// The recognizer switched to another language.
    Language {
        /// The language code, such as `ru`.
        code: String,
    },
    /// The speaker paused. A probability above 0.5 means the sentence ended.
    EndOfTurn {
        /// When the pause started, in seconds from the start of the session.
        at: f64,
        /// How sure the recognizer is that the sentence ended, from 0 to 1.
        probability: f32,
    },
}

/// Where a sound comes from. Each channel has its own audio and its own
/// recognizer session, so an agent can tell the user from the other side of a call.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    /// An input device, such as a microphone. `device` is its stable uid.
    Input {
        /// The uid of the device.
        device: String,
    },
    /// Everything that the Mac plays. The app no longer opens it, but old
    /// journal rows have it.
    SystemOutput,
    /// What one app plays, such as a video in a browser or a call. `bundle`
    /// is the bundle id of the app, such as `com.google.Chrome`.
    App {
        /// The bundle id of the app.
        bundle: String,
    },
}

/// How an input device connects to the Mac. Only the part that matters to the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// A Bluetooth or Bluetooth LE device. Opening its microphone makes the
    /// headset switch to a call profile with mono, lower sound.
    Bluetooth,
    /// Any other device, such as the built-in microphone or a USB one.
    Other,
}

/// A channel that exists now, and how it connects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelInfo {
    /// The channel.
    pub channel: Channel,
    /// How its device connects. The system output counts as [`Transport::Other`].
    pub transport: Transport,
}

impl Channel {
    /// The text form that the journal stores: `input:<device uid>` or `output:system`.
    #[must_use]
    pub fn id(&self) -> String {
        match self {
            Self::Input { device } => format!("input:{device}"),
            Self::SystemOutput => "output:system".to_owned(),
            Self::App { bundle } => format!("output:{bundle}"),
        }
    }

    /// Read the text form of [`Channel::id`]. Returns `None` for any other text.
    #[must_use]
    pub fn parse(id: &str) -> Option<Self> {
        if id == "output:system" {
            return Some(Self::SystemOutput);
        }
        if let Some(bundle) = id.strip_prefix("output:") {
            return (!bundle.is_empty()).then(|| Self::App {
                bundle: bundle.to_owned(),
            });
        }
        id.strip_prefix("input:")
            .filter(|device| !device.is_empty())
            .map(|device| Self::Input {
                device: device.to_owned(),
            })
    }
}

/// A finished piece of speech: one sentence or one thought.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    /// The channel that the speech came from.
    pub channel: Channel,
    /// The text of the turn.
    pub text: String,
    /// The language code, if the recognizer reported one.
    pub language: Option<String>,
    /// When the turn starts, in seconds from the start of the session.
    pub started_at: f64,
    /// When the turn ends, in seconds from the start of the session.
    pub ended_at: f64,
}

/// Which engine and model gave a transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineInfo {
    /// The engine name, such as `tinyasr`.
    pub engine: String,
    /// The model name, such as `en-ru-uk`.
    pub model: String,
    /// The SHA-256 of the model file, in hex.
    pub model_sha256: String,
}

/// Why dictation failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DictationError {
    /// The user did not allow the microphone.
    PermissionDenied,
    /// There is no microphone or no model.
    Unavailable(String),
    /// A part failed while it ran.
    Failed(String),
}

impl fmt::Display for DictationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PermissionDenied => f.write_str("microphone access is not allowed"),
            Self::Unavailable(reason) => write!(f, "dictation is unavailable: {reason}"),
            Self::Failed(reason) => write!(f, "dictation failed: {reason}"),
        }
    }
}

impl std::error::Error for DictationError {}

/// Receives audio frames: 16 kHz mono `f32`. It can run on any thread.
pub type AudioSink = Box<dyn FnMut(&[f32]) + Send>;

/// A microphone, or a file that plays like one.
pub trait AudioSource: Send {
    /// Start to give frames to the sink.
    ///
    /// # Errors
    ///
    /// Returns an error if the user denied access or the device does not work.
    fn start(&mut self, sink: AudioSink) -> Result<(), DictationError>;

    /// Stop. No frame reaches the sink after this returns.
    fn stop(&mut self);

    /// True if the device stopped the stream, so no more frames will come
    /// until the source starts again. A file source never fails this way.
    fn failed(&self) -> bool {
        false
    }
}

/// A speech engine. A new engine implements this trait and nothing else changes.
pub trait Recognizer: Send {
    /// Which engine and model this is.
    fn info(&self) -> EngineInfo;

    /// Open a session for one run of dictation.
    ///
    /// # Errors
    ///
    /// Returns an error if the engine cannot start.
    fn start_session(&mut self) -> Result<Box<dyn RecognitionSession>, DictationError>;
}

/// One run of dictation in a recognizer.
pub trait RecognitionSession: Send {
    /// Give audio to the engine and get the events that follow.
    ///
    /// # Errors
    ///
    /// Returns an error if the engine failed.
    fn push(&mut self, frames: &[f32]) -> Result<Vec<TranscriptEvent>, DictationError>;

    /// End the session and get the last events.
    ///
    /// # Errors
    ///
    /// Returns an error if the engine failed.
    fn finish(&mut self) -> Result<Vec<TranscriptEvent>, DictationError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_id_round_trips() {
        let mic = Channel::Input {
            device: "BuiltInMicrophoneDevice".to_owned(),
        };
        assert_eq!(mic.id(), "input:BuiltInMicrophoneDevice", "input id");
        assert_eq!(Channel::SystemOutput.id(), "output:system", "output id");
        let app = Channel::App {
            bundle: "com.google.Chrome".to_owned(),
        };
        assert_eq!(app.id(), "output:com.google.Chrome", "app id");
        assert_eq!(Channel::parse("output:"), None, "empty bundle");
        for channel in [mic, Channel::SystemOutput, app] {
            assert_eq!(Channel::parse(&channel.id()), Some(channel), "round trip");
        }
        assert_eq!(Channel::parse("input:"), None, "no device");
        assert_eq!(Channel::parse("other"), None, "unknown");
    }

    #[test]
    fn errors_say_what_failed() {
        assert_eq!(
            DictationError::PermissionDenied.to_string(),
            "microphone access is not allowed",
            "permission message"
        );
        assert_eq!(
            DictationError::Unavailable("no model".into()).to_string(),
            "dictation is unavailable: no model",
            "unavailable message"
        );
        assert_eq!(
            DictationError::Failed("boom".into()).to_string(),
            "dictation failed: boom",
            "failed message"
        );
    }
}
