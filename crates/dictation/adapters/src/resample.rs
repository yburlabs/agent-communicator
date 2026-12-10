//! Converts the audio of a device to the 16 kHz that the engines need, with
//! the converter that macOS ships (`AVAudioConverter`).
#![expect(
    unsafe_code,
    reason = "AVAudioConverter has no safe Rust binding for its buffers"
)]

use std::cell::Cell;
use std::ptr::{self, NonNull};

use block2::RcBlock;
use dictation_contract::{DictationError, SAMPLE_RATE_HZ};
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_avf_audio::{
    AVAudioBuffer, AVAudioCommonFormat, AVAudioConverter, AVAudioConverterInputStatus,
    AVAudioConverterOutputStatus, AVAudioFormat, AVAudioPCMBuffer,
};

/// The input frames that one conversion step reads: 20 ms at 48 kHz.
const CHUNK_FRAMES: u32 = 960;

fn unavailable(what: &str) -> DictationError {
    DictationError::Unavailable(format!("resampler: {what}"))
}

fn mono_float_format(rate: u32) -> Result<Retained<AVAudioFormat>, DictationError> {
    // SAFETY: the arguments are plain values, and a nil result is handled.
    unsafe {
        AVAudioFormat::initWithCommonFormat_sampleRate_channels_interleaved(
            AVAudioFormat::alloc(),
            AVAudioCommonFormat::PCMFormatFloat32,
            f64::from(rate),
            1,
            false,
        )
    }
    .ok_or_else(|| unavailable("no format"))
}

fn buffer(
    format: &AVAudioFormat,
    frames: u32,
) -> Result<Retained<AVAudioPCMBuffer>, DictationError> {
    // SAFETY: the format is valid and the capacity is a plain number.
    unsafe {
        AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(AVAudioPCMBuffer::alloc(), format, frames)
    }
    .ok_or_else(|| unavailable("no buffer"))
}

/// The first channel of a float buffer.
fn channel(buffer: &AVAudioPCMBuffer) -> Result<NonNull<f32>, DictationError> {
    // SAFETY: a float buffer returns one pointer for each channel, or nil.
    let channels = unsafe { buffer.floatChannelData() };
    // SAFETY: the buffer has one channel, so the first pointer is valid to read.
    NonNull::new(channels)
        .map(|c| unsafe { *c.as_ptr() })
        .ok_or_else(|| unavailable("no data"))
}

struct Pipeline {
    converter: Retained<AVAudioConverter>,
    input: Retained<AVAudioPCMBuffer>,
    output: Retained<AVAudioPCMBuffer>,
}

/// A mono converter from the rate of a device to 16 kHz. It buffers the
/// input until it has a full chunk, so it adds at most one chunk of delay.
pub(crate) struct Downsampler {
    /// `None` when the device already runs at 16 kHz.
    converter: Option<Pipeline>,
    pending: Vec<f32>,
}

impl Downsampler {
    pub(crate) fn new(device_rate: u32) -> Result<Self, DictationError> {
        if device_rate == SAMPLE_RATE_HZ {
            return Ok(Self {
                converter: None,
                pending: Vec::new(),
            });
        }
        let from = mono_float_format(device_rate)?;
        let to = mono_float_format(SAMPLE_RATE_HZ)?;
        // SAFETY: both formats are valid; a nil result is handled.
        let converter = unsafe {
            AVAudioConverter::initFromFormat_toFormat(AVAudioConverter::alloc(), &from, &to)
        }
        .ok_or_else(|| unavailable("no converter"))?;
        let input = buffer(&from, CHUNK_FRAMES)?;
        // Room for the output of one chunk, and a few frames of the filter tail.
        let out_frames = CHUNK_FRAMES.saturating_mul(SAMPLE_RATE_HZ) / device_rate + 256;
        let output = buffer(&to, out_frames)?;
        Ok(Self {
            converter: Some(Pipeline {
                converter,
                input,
                output,
            }),
            pending: Vec::new(),
        })
    }

    /// Give mono samples at the device rate. `emit` gets the samples at 16 kHz.
    pub(crate) fn push(
        &mut self,
        mono: &[f32],
        emit: &mut impl FnMut(&[f32]),
    ) -> Result<(), DictationError> {
        let Some(converter) = self.converter.as_ref() else {
            emit(mono);
            return Ok(());
        };
        self.pending.extend_from_slice(mono);
        let chunk =
            usize::try_from(CHUNK_FRAMES).map_err(|e| DictationError::Failed(e.to_string()))?;
        while self.pending.len() >= chunk {
            let source = self
                .pending
                .get(..chunk)
                .ok_or_else(|| unavailable("short chunk"))?;
            convert(converter, source, emit)?;
            self.pending.drain(..chunk);
        }
        Ok(())
    }
}

/// Convert one chunk and give the result to `emit`.
fn convert(
    c: &Pipeline,
    source: &[f32],
    emit: &mut impl FnMut(&[f32]),
) -> Result<(), DictationError> {
    let target = channel(&c.input)?;
    // SAFETY: the input buffer has room for CHUNK_FRAMES samples, and `source` has that many.
    unsafe {
        ptr::copy_nonoverlapping(source.as_ptr(), target.as_ptr(), source.len());
        c.input.setFrameLength(CHUNK_FRAMES);
        c.output.setFrameLength(0);
    };
    let given = Cell::new(false);
    let input_ptr: *mut AVAudioBuffer = Retained::as_ptr(&c.input).cast_mut().cast();
    let block = RcBlock::new(
        move |_packets: u32, status: NonNull<AVAudioConverterInputStatus>| -> *mut AVAudioBuffer {
            // The converter asks again after it used the chunk: say that no data is left for now.
            let (code, data) = if given.replace(true) {
                (AVAudioConverterInputStatus::NoDataNow, ptr::null_mut())
            } else {
                (AVAudioConverterInputStatus::HaveData, input_ptr)
            };
            // SAFETY: the converter passes a valid pointer to its status variable.
            unsafe { status.write(code) };
            data
        },
    );
    let mut error = None;
    // SAFETY: the block lives until the call returns, the output buffer is valid, and the
    // input buffer is not touched during the call.
    let status = unsafe {
        c.converter.convertToBuffer_error_withInputFromBlock(
            &c.output,
            Some(&mut error),
            RcBlock::as_ptr(&block),
        )
    };
    if status == AVAudioConverterOutputStatus::Error {
        let reason = error.map_or_else(
            || "unknown".to_owned(),
            |e| e.localizedDescription().to_string(),
        );
        return Err(DictationError::Failed(format!("resampler: {reason}")));
    }
    // SAFETY: frameLength is a plain read.
    let frames = unsafe { c.output.frameLength() };
    let frames = usize::try_from(frames).map_err(|e| DictationError::Failed(e.to_string()))?;
    let data = channel(&c.output)?;
    // SAFETY: the converter wrote `frames` samples into the output buffer, which stays valid here.
    let converted = unsafe { std::slice::from_raw_parts(data.as_ptr(), frames) };
    emit(converted);
    Ok(())
}

/// Mix interleaved frames of any channel count down to mono.
pub(crate) fn downmix(interleaved: &[f32], channels: u16, mono: &mut Vec<f32>) {
    mono.clear();
    if channels <= 1 {
        mono.extend_from_slice(interleaved);
        return;
    }
    let scale = 1.0 / f32::from(channels);
    mono.extend(
        interleaved
            .chunks_exact(usize::from(channels))
            .map(|frame| frame.iter().sum::<f32>() * scale),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(rate: u32, input: &[f32]) -> Vec<f32> {
        let mut resampler = Downsampler::new(rate).unwrap();
        let mut out = Vec::new();
        for piece in input.chunks(333) {
            resampler
                .push(piece, &mut |frames| out.extend_from_slice(frames))
                .unwrap();
        }
        out
    }

    #[test]
    fn a_16_khz_device_passes_through() {
        let input = vec![0.25_f32; 100];
        assert_eq!(run(16_000, &input), input, "same samples");
    }

    #[test]
    fn a_48_khz_signal_becomes_a_third_as_many_samples() {
        let out = run(48_000, &vec![0.5_f32; 48_000]);
        assert!(
            out.len().abs_diff(16_000) < 1_000,
            "got {} samples",
            out.len()
        );
        let steady = out.get(out.len() / 2).copied().unwrap_or_default();
        assert!(
            (steady - 0.5).abs() < 0.02,
            "a steady signal stays steady: {steady}"
        );
    }

    #[test]
    fn a_tone_keeps_its_loudness_at_44_1_khz() {
        let input: Vec<f32> = (0..44_100_u16)
            .map(|n| (2.0 * std::f32::consts::PI * 440.0 * f32::from(n) / 44_100.0).sin() * 0.5)
            .collect();
        let out = run(44_100, &input);
        let peak = out.iter().skip(2_000).fold(0.0_f32, |m, x| m.max(x.abs()));
        assert!(
            (peak - 0.5).abs() < 0.05,
            "the peak stays near 0.5, got {peak}"
        );
    }

    #[test]
    fn downmix_averages_the_channels() {
        let mut mono = Vec::new();
        downmix(&[1.0, 0.0, 0.5, 0.5], 2, &mut mono);
        assert_eq!(mono, vec![0.5, 0.5], "stereo");
        downmix(&[0.1, 0.2], 1, &mut mono);
        assert_eq!(mono, vec![0.1, 0.2], "mono");
    }
}
