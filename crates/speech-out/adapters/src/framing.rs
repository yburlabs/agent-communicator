//! The bytes between the app and the speech worker, all numbers little-endian.
//!
//! The app writes to the stdin of the worker:
//!
//! 1. The init message: a `u32` count of voices, then for each voice its
//!    language, its config and its model, each as a `u32` length and bytes.
//! 2. Any number of requests, each a tag byte and its fields: `1` speak
//!    (`u64` id, language, text) or `2` cancel.
//!
//! The worker writes replies to its stdout, each a tag byte and its fields.
//! The format has no engine in it: a worker with another engine speaks it too.

use std::io::{self, Read, Write};

/// The most bytes that one voice file can have.
const MAX_BLOB: u32 = 512 * 1024 * 1024;
/// The most bytes in a text or a language code.
const MAX_TEXT: u32 = 4 * 1024 * 1024;
/// The most samples in one audio reply: two minutes at 48 kHz.
const MAX_SAMPLES: u32 = 48_000 * 120;
/// The most voices that the init message can have.
const MAX_VOICES: u32 = 64;

/// The files of one voice, as the app sends them to the worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceFiles {
    /// The language code, such as `ru`.
    pub language: String,
    /// The config of the voice (for Piper, the `.onnx.json` file).
    pub config: Vec<u8>,
    /// The model of the voice.
    pub model: Vec<u8>,
}

/// A request from the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Read `text` in `language`. A newer request replaces the one that runs.
    Speak {
        /// The number of this speech. Replies carry it back.
        id: u64,
        /// The language code.
        language: String,
        /// The text.
        text: String,
    },
    /// Stop the speech that runs.
    Cancel,
}

/// A reply from the worker.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// The worker loaded the voices.
    Ready,
    /// The worker cannot go on.
    Failed(String),
    /// Sound of the sentence `index` of `count` is next.
    Sentence {
        /// The speech.
        id: u64,
        /// The number of the sentence, from 0.
        index: u32,
        /// How many sentences the speech has.
        count: u32,
    },
    /// Sound for a speech: mono samples.
    Audio {
        /// The speech.
        id: u64,
        /// Samples for each second.
        rate: u32,
        /// The samples.
        samples: Vec<f32>,
    },
    /// The speech made all its sound, or was cancelled.
    Done {
        /// The speech.
        id: u64,
    },
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn len_u32(len: usize) -> io::Result<u32> {
    u32::try_from(len).map_err(|_e| invalid("too long"))
}

fn put_u32(out: &mut impl Write, value: u32) -> io::Result<()> {
    out.write_all(&value.to_le_bytes())
}

fn put_u64(out: &mut impl Write, value: u64) -> io::Result<()> {
    out.write_all(&value.to_le_bytes())
}

fn put_bytes(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    put_u32(out, len_u32(bytes.len())?)?;
    out.write_all(bytes)
}

fn get_u8(input: &mut impl Read) -> io::Result<u8> {
    let mut byte = [0_u8; 1];
    input.read_exact(&mut byte)?;
    Ok(u8::from_le_bytes(byte))
}

fn get_u32(input: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0_u8; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn get_u64(input: &mut impl Read) -> io::Result<u64> {
    let mut bytes = [0_u8; 8];
    input.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}

fn get_bytes(input: &mut impl Read, most: u32) -> io::Result<Vec<u8>> {
    let len = get_u32(input)?;
    if len > most {
        return Err(invalid("a field is too long"));
    }
    let mut bytes = vec![0_u8; usize::try_from(len).map_err(|_e| invalid("too long"))?];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn get_text(input: &mut impl Read) -> io::Result<String> {
    String::from_utf8(get_bytes(input, MAX_TEXT)?).map_err(|_e| invalid("text is not UTF-8"))
}

/// Write the init message.
///
/// # Errors
///
/// Returns an error if the pipe fails.
pub fn write_init(out: &mut impl Write, voices: &[VoiceFiles]) -> io::Result<()> {
    put_u32(out, len_u32(voices.len())?)?;
    for voice in voices {
        put_bytes(out, voice.language.as_bytes())?;
        put_bytes(out, &voice.config)?;
        put_bytes(out, &voice.model)?;
    }
    out.flush()
}

/// Read the init message.
///
/// # Errors
///
/// Returns an error if the pipe fails or the message is not valid.
pub fn read_init(input: &mut impl Read) -> io::Result<Vec<VoiceFiles>> {
    let count = get_u32(input)?;
    if count > MAX_VOICES {
        return Err(invalid("too many voices"));
    }
    (0..count)
        .map(|_| {
            Ok(VoiceFiles {
                language: get_text(input)?,
                config: get_bytes(input, MAX_BLOB)?,
                model: get_bytes(input, MAX_BLOB)?,
            })
        })
        .collect()
}

/// Write a request.
///
/// # Errors
///
/// Returns an error if the pipe fails.
pub fn write_request(out: &mut impl Write, request: &Request) -> io::Result<()> {
    match request {
        Request::Speak { id, language, text } => {
            out.write_all(&[1])?;
            put_u64(out, *id)?;
            put_bytes(out, language.as_bytes())?;
            put_bytes(out, text.as_bytes())?;
        }
        Request::Cancel => out.write_all(&[2])?,
    }
    out.flush()
}

/// Read a request. Gives `None` when the app closed the pipe.
///
/// # Errors
///
/// Returns an error if the pipe fails or the request is not valid.
pub fn read_request(input: &mut impl Read) -> io::Result<Option<Request>> {
    let mut tag = [0_u8; 1];
    if input.read(&mut tag)? == 0 {
        return Ok(None);
    }
    match u8::from_le_bytes(tag) {
        1 => Ok(Some(Request::Speak {
            id: get_u64(input)?,
            language: get_text(input)?,
            text: get_text(input)?,
        })),
        2 => Ok(Some(Request::Cancel)),
        _ => Err(invalid("unknown request")),
    }
}

/// Write a reply.
///
/// # Errors
///
/// Returns an error if the pipe fails.
pub fn write_reply(out: &mut impl Write, reply: &Reply) -> io::Result<()> {
    match reply {
        Reply::Ready => out.write_all(&[0])?,
        Reply::Failed(reason) => {
            out.write_all(&[1])?;
            put_bytes(out, reason.as_bytes())?;
        }
        Reply::Sentence { id, index, count } => {
            out.write_all(&[2])?;
            put_u64(out, *id)?;
            put_u32(out, *index)?;
            put_u32(out, *count)?;
        }
        Reply::Audio { id, rate, samples } => {
            out.write_all(&[3])?;
            put_u64(out, *id)?;
            put_u32(out, *rate)?;
            put_u32(out, len_u32(samples.len())?)?;
            let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            out.write_all(&bytes)?;
        }
        Reply::Done { id } => {
            out.write_all(&[4])?;
            put_u64(out, *id)?;
        }
    }
    out.flush()
}

/// Read a reply.
///
/// # Errors
///
/// Returns an error if the pipe fails (also at its end) or the reply is not valid.
pub fn read_reply(input: &mut impl Read) -> io::Result<Reply> {
    match get_u8(input)? {
        0 => Ok(Reply::Ready),
        1 => Ok(Reply::Failed(get_text(input)?)),
        2 => Ok(Reply::Sentence {
            id: get_u64(input)?,
            index: get_u32(input)?,
            count: get_u32(input)?,
        }),
        3 => {
            let id = get_u64(input)?;
            let rate = get_u32(input)?;
            let count = get_u32(input)?;
            if count > MAX_SAMPLES {
                return Err(invalid("too many samples"));
            }
            let wanted = usize::try_from(count).map_err(|_e| invalid("too long"))?;
            let mut samples = Vec::with_capacity(wanted.min(1 << 16));
            for _ in 0..wanted {
                let mut bytes = [0_u8; 4];
                input.read_exact(&mut bytes)?;
                samples.push(f32::from_le_bytes(bytes));
            }
            Ok(Reply::Audio { id, rate, samples })
        }
        4 => Ok(Reply::Done {
            id: get_u64(input)?,
        }),
        _ => Err(invalid("unknown reply")),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn the_init_message_round_trips() {
        let voices = vec![
            VoiceFiles {
                language: "ru".to_owned(),
                config: b"{}".to_vec(),
                model: vec![1, 2, 3],
            },
            VoiceFiles {
                language: "en".to_owned(),
                config: Vec::new(),
                model: vec![9],
            },
        ];
        let mut bytes = Vec::new();
        write_init(&mut bytes, &voices).unwrap();
        assert_eq!(
            read_init(&mut Cursor::new(bytes)).unwrap(),
            voices,
            "voices"
        );
    }

    #[test]
    fn requests_round_trip_and_the_end_of_the_pipe_is_none() {
        let speak = Request::Speak {
            id: 7,
            language: "ru".to_owned(),
            text: "Привет.".to_owned(),
        };
        let mut bytes = Vec::new();
        write_request(&mut bytes, &speak).unwrap();
        write_request(&mut bytes, &Request::Cancel).unwrap();
        let mut input = Cursor::new(bytes);
        assert_eq!(read_request(&mut input).unwrap(), Some(speak), "speak");
        assert_eq!(
            read_request(&mut input).unwrap(),
            Some(Request::Cancel),
            "cancel"
        );
        assert_eq!(read_request(&mut input).unwrap(), None, "end");
    }

    #[test]
    fn replies_round_trip() {
        let replies = vec![
            Reply::Ready,
            Reply::Failed("no voice".to_owned()),
            Reply::Sentence {
                id: 3,
                index: 1,
                count: 4,
            },
            Reply::Audio {
                id: 3,
                rate: 22_050,
                samples: vec![0.0, 0.5, -0.25],
            },
            Reply::Done { id: 3 },
        ];
        let mut bytes = Vec::new();
        for reply in &replies {
            write_reply(&mut bytes, reply).unwrap();
        }
        let mut input = Cursor::new(bytes);
        for reply in replies {
            assert_eq!(read_reply(&mut input).unwrap(), reply, "reply");
        }
        assert!(read_reply(&mut input).is_err(), "end of the pipe");
    }

    #[test]
    fn an_unknown_tag_or_a_huge_field_is_an_error() {
        assert!(read_request(&mut Cursor::new(vec![9_u8])).is_err(), "tag");
        let mut huge = vec![1_u8];
        huge.extend_from_slice(&0_u64.to_le_bytes());
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_request(&mut Cursor::new(huge)).is_err(), "length");
    }
}
