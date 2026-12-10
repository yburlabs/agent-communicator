//! The bytes between the app and the worker.
//!
//! The app writes to the stdin of the worker, all numbers little-endian:
//!
//! 1. The init message: the model bytes and the VAD bytes, each as a `u32`
//!    length and the bytes.
//! 2. Any number of audio messages: a `u32` count of samples and that many
//!    `f32`. A count of 0 ends the session.
//!
//! The worker answers each message with one JSON line, a [`Reply`].

use std::io::{self, BufRead, Read, Write};

use crate::wire::Reply;

/// The most bytes that one model or VAD file can have.
const MAX_FILE_BYTES: u32 = 256 * 1024 * 1024;
/// The most samples in one audio message: one minute.
const MAX_SAMPLES: u32 = 16_000 * 60;

/// A message from the app after the init message.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Audio, 16 kHz mono.
    Frames(Vec<f32>),
    /// The session ends.
    Finish,
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn to_usize(value: u32) -> io::Result<usize> {
    usize::try_from(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn write_len(out: &mut impl Write, len: usize) -> io::Result<()> {
    let len = u32::try_from(len).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    out.write_all(&len.to_le_bytes())
}

fn read_u32(input: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0_u8; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_blob(input: &mut impl Read) -> io::Result<Vec<u8>> {
    let len = read_u32(input)?;
    if len > MAX_FILE_BYTES {
        return Err(invalid("model file too long"));
    }
    let mut bytes = vec![0_u8; to_usize(len)?];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// Write the init message.
///
/// # Errors
///
/// Returns an error if the pipe fails or a file is too long.
pub fn write_init(out: &mut impl Write, model: &[u8], vad: &[u8]) -> io::Result<()> {
    for blob in [model, vad] {
        write_len(out, blob.len())?;
        out.write_all(blob)?;
    }
    out.flush()
}

/// Read the init message: the model bytes and the VAD bytes.
///
/// # Errors
///
/// Returns an error if the pipe fails or a length is too big.
pub fn read_init(input: &mut impl Read) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let model = read_blob(input)?;
    let vad = read_blob(input)?;
    Ok((model, vad))
}

/// Write one audio message. An empty slice would end the session, so use
/// [`write_finish`] for that.
///
/// # Errors
///
/// Returns an error if the pipe fails or the slice is too long.
pub fn write_frames(out: &mut impl Write, frames: &[f32]) -> io::Result<()> {
    if frames.len() > to_usize(MAX_SAMPLES)? {
        return Err(invalid("too many samples"));
    }
    write_len(out, frames.len())?;
    let bytes: Vec<u8> = frames.iter().flat_map(|x| x.to_le_bytes()).collect();
    out.write_all(&bytes)?;
    out.flush()
}

/// Write the message that ends the session.
///
/// # Errors
///
/// Returns an error if the pipe fails.
pub fn write_finish(out: &mut impl Write) -> io::Result<()> {
    write_len(out, 0)?;
    out.flush()
}

/// Read one message. A closed pipe counts as [`Message::Finish`]: the app
/// is gone, so the worker ends.
///
/// # Errors
///
/// Returns an error if the pipe fails in the middle of a message.
pub fn read_message(input: &mut impl Read) -> io::Result<Message> {
    let mut head = [0_u8; 4];
    match input.read_exact(&mut head) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(Message::Finish),
        Err(e) => return Err(e),
    }
    let count = u32::from_le_bytes(head);
    if count == 0 {
        return Ok(Message::Finish);
    }
    if count > MAX_SAMPLES {
        return Err(invalid("too many samples"));
    }
    let mut bytes = vec![0_u8; to_usize(count)?.saturating_mul(4)];
    input.read_exact(&mut bytes)?;
    let frames = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    Ok(Message::Frames(frames))
}

/// Write a reply as one JSON line.
///
/// # Errors
///
/// Returns an error if the pipe fails.
pub fn write_reply(out: &mut impl Write, reply: &Reply) -> io::Result<()> {
    let mut line = serde_json::to_vec(reply).map_err(io::Error::other)?;
    line.push(b'\n');
    out.write_all(&line)?;
    out.flush()
}

/// Read one reply line.
///
/// # Errors
///
/// Returns an error if the pipe closes or the line is not a reply.
pub fn read_reply(input: &mut impl BufRead) -> io::Result<Reply> {
    let mut line = String::new();
    if input.read_line(&mut line)? == 0 {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    serde_json::from_str(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn the_init_message_round_trips() {
        let mut bytes = Vec::new();
        write_init(&mut bytes, b"model", b"vad").unwrap();
        let (model, vad) = read_init(&mut Cursor::new(bytes)).unwrap();
        assert_eq!(
            (model.as_slice(), vad.as_slice()),
            (&b"model"[..], &b"vad"[..]),
            "blobs"
        );
    }

    #[test]
    fn audio_and_finish_round_trip() {
        let mut bytes = Vec::new();
        write_frames(&mut bytes, &[0.25, -0.5]).unwrap();
        write_finish(&mut bytes).unwrap();
        let mut input = Cursor::new(bytes);
        assert_eq!(
            read_message(&mut input).unwrap(),
            Message::Frames(vec![0.25, -0.5]),
            "frames"
        );
        assert_eq!(read_message(&mut input).unwrap(), Message::Finish, "finish");
        assert_eq!(
            read_message(&mut input).unwrap(),
            Message::Finish,
            "closed pipe"
        );
    }

    #[test]
    fn a_huge_length_is_refused() {
        let bytes = u32::MAX.to_le_bytes().to_vec();
        assert!(
            read_message(&mut Cursor::new(bytes.clone())).is_err(),
            "samples"
        );
        assert!(read_init(&mut Cursor::new(bytes)).is_err(), "model");
        let too_many = vec![0.0_f32; 16_000 * 60 + 1];
        assert!(write_frames(&mut Vec::new(), &too_many).is_err(), "write");
    }

    #[test]
    fn a_cut_message_is_an_error() {
        let mut bytes = 4_u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0, 0]);
        assert!(read_message(&mut Cursor::new(bytes)).is_err(), "cut");
    }

    #[test]
    fn replies_are_json_lines() {
        let mut bytes = Vec::new();
        write_reply(&mut bytes, &Reply::Ready).unwrap();
        assert_eq!(bytes, b"{\"type\":\"ready\"}\n", "line");
        assert_eq!(
            read_reply(&mut Cursor::new(bytes)).unwrap(),
            Reply::Ready,
            "read"
        );
        assert!(read_reply(&mut Cursor::new(Vec::new())).is_err(), "closed");
        assert!(
            read_reply(&mut Cursor::new(b"nonsense\n".to_vec())).is_err(),
            "not json"
        );
    }
}
