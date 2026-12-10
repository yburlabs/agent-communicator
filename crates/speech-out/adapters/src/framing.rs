//! The bytes between the app and the speech worker, all numbers little-endian.
//!
//! The app writes to the stdin of the worker:
//!
//! Requests, each a tag byte and its fields: `1` speak (`u64` id, language,
//! text), `2` cancel, or `3` load a voice (language, config, model, voice name,
//! each as a `u32` length and bytes, then a `u32` count of extra files, each a
//! name and bytes). The worker holds no voice at start. The app loads
//! a voice at its first speech, so a language that nobody hears costs no memory.
//!
//! The worker writes replies to its stdout, each a tag byte and its fields.
//! The format has no engine in it: a worker with another engine speaks it too.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// The most bytes that one voice file can have.
const MAX_BLOB: u32 = 1024 * 1024 * 1024;
/// The most extra files of one voice.
const MAX_EXTRA: u32 = 16;
/// The most bytes in a text or a language code.
const MAX_TEXT: u32 = 4 * 1024 * 1024;
/// The most samples in one audio reply: two minutes at 48 kHz.
const MAX_SAMPLES: u32 = 48_000 * 120;

/// The files of one voice, as the app sends them to the worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceFiles {
    /// The language code, such as `ru`.
    pub language: String,
    /// The config of the voice (for Piper, the `.onnx.json` file).
    pub config: Vec<u8>,
    /// The model of the voice.
    pub model: Vec<u8>,
    /// The voice inside the model, such as a speaker. It is empty if the model has one.
    pub voice: String,
    /// More files that the engine needs, each with the name that the engine knows it by.
    pub extra: Vec<(String, Vec<u8>)>,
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
    /// Load a voice. A voice for the same language replaces the old one.
    Load(VoiceFiles),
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
        Request::Load(voice) => {
            out.write_all(&[3])?;
            put_bytes(out, voice.language.as_bytes())?;
            put_bytes(out, &voice.config)?;
            put_bytes(out, &voice.model)?;
            put_bytes(out, voice.voice.as_bytes())?;
            put_u32(out, len_u32(voice.extra.len())?)?;
            for (name, bytes) in &voice.extra {
                put_bytes(out, name.as_bytes())?;
                put_bytes(out, bytes)?;
            }
        }
    }
    out.flush()
}

/// Write the request to load a voice from files, as [`write_request`] would
/// write [`Request::Load`], without holding the files in memory: a voice can
/// have a gigabyte of files, and the app sends them in pieces.
///
/// # Errors
///
/// Returns an error if a file does not read or the pipe fails.
pub fn write_load_from_files(
    out: &mut impl Write,
    language: &str,
    voice: &str,
    config: &Path,
    model: &Path,
    extra: &[(String, PathBuf)],
) -> io::Result<()> {
    out.write_all(&[3])?;
    put_bytes(out, language.as_bytes())?;
    put_file(out, config)?;
    put_file(out, model)?;
    put_bytes(out, voice.as_bytes())?;
    put_u32(out, len_u32(extra.len())?)?;
    for (name, path) in extra {
        put_bytes(out, name.as_bytes())?;
        put_file(out, path)?;
    }
    out.flush()
}

fn put_file(out: &mut impl Write, path: &Path) -> io::Result<()> {
    let file = File::open(path)?;
    let size = file.metadata()?.len();
    let len = u32::try_from(size).map_err(|_e| invalid("a file is too long"))?;
    if len > MAX_BLOB {
        return Err(invalid("a file is too long"));
    }
    put_u32(out, len)?;
    let copied = io::copy(&mut file.take(size), out)?;
    if copied == size {
        Ok(())
    } else {
        Err(invalid("a file changed while it was sent"))
    }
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
        3 => {
            let language = get_text(input)?;
            let config = get_bytes(input, MAX_BLOB)?;
            let model = get_bytes(input, MAX_BLOB)?;
            let voice = get_text(input)?;
            let count = get_u32(input)?;
            if count > MAX_EXTRA {
                return Err(invalid("too many files"));
            }
            let mut extra = Vec::new();
            for _ in 0..count {
                extra.push((get_text(input)?, get_bytes(input, MAX_BLOB)?));
            }
            Ok(Some(Request::Load(VoiceFiles {
                language,
                config,
                model,
                voice,
                extra,
            })))
        }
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
    fn requests_round_trip_and_the_end_of_the_pipe_is_none() {
        let speak = Request::Speak {
            id: 7,
            language: "ru".to_owned(),
            text: "Привет.".to_owned(),
        };
        let mut bytes = Vec::new();
        write_request(&mut bytes, &speak).unwrap();
        write_request(&mut bytes, &Request::Cancel).unwrap();
        let load = Request::Load(VoiceFiles {
            language: "ru".to_owned(),
            config: b"{}".to_vec(),
            model: vec![1, 2, 3],
            voice: "female_0".to_owned(),
            extra: vec![("dictionary".to_owned(), vec![4, 5])],
        });
        write_request(&mut bytes, &load).unwrap();
        let mut input = Cursor::new(bytes);
        assert_eq!(read_request(&mut input).unwrap(), Some(speak), "speak");
        assert_eq!(
            read_request(&mut input).unwrap(),
            Some(Request::Cancel),
            "cancel"
        );
        assert_eq!(read_request(&mut input).unwrap(), Some(load), "load");
        assert_eq!(read_request(&mut input).unwrap(), None, "end");
    }

    #[test]
    fn a_load_from_files_is_the_same_bytes_as_a_load_request() {
        let dir = tempfile::tempdir().unwrap();
        let (config, model, dictionary) = (
            dir.path().join("config.json"),
            dir.path().join("model.onnx"),
            dir.path().join("dictionary"),
        );
        std::fs::write(&config, b"{}").unwrap();
        std::fs::write(&model, [1_u8, 2, 3]).unwrap();
        std::fs::write(&dictionary, [4_u8, 5]).unwrap();
        let mut streamed = Vec::new();
        write_load_from_files(
            &mut streamed,
            "ru",
            "female_0",
            &config,
            &model,
            &[("dictionary".to_owned(), dictionary)],
        )
        .unwrap();
        let mut held = Vec::new();
        write_request(
            &mut held,
            &Request::Load(VoiceFiles {
                language: "ru".to_owned(),
                config: b"{}".to_vec(),
                model: vec![1, 2, 3],
                voice: "female_0".to_owned(),
                extra: vec![("dictionary".to_owned(), vec![4, 5])],
            }),
        )
        .unwrap();
        assert_eq!(streamed, held);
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
