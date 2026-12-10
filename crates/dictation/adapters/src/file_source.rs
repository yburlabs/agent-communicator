//! An audio source that plays a WAV file, for tests and for CI with no microphone.

use std::path::{Path, PathBuf};

use dictation_contract::{AudioSink, AudioSource, DictationError, SAMPLE_RATE_HZ};

/// The size of one frame that the source gives: 30 ms.
const FRAME_SAMPLES: usize = 480;

/// Plays a 16 kHz mono WAV file to the sink. `start` returns when the whole
/// file has gone to the sink, so a test needs no timing.
#[derive(Debug)]
pub struct FileAudioSource {
    path: PathBuf,
}

impl FileAudioSource {
    /// A source for the file at `path`. The file must be 16 kHz mono, with
    /// `f32` or 16-bit samples.
    #[must_use]
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }

    fn samples(&self) -> Result<Vec<f32>, DictationError> {
        let unavailable =
            |e: hound::Error| DictationError::Unavailable(format!("{}: {e}", self.path.display()));
        let mut reader = hound::WavReader::open(&self.path).map_err(unavailable)?;
        let spec = reader.spec();
        if spec.sample_rate != SAMPLE_RATE_HZ || spec.channels != 1 {
            return Err(DictationError::Unavailable(format!(
                "{}: need {SAMPLE_RATE_HZ} Hz mono, got {} Hz and {} channels",
                self.path.display(),
                spec.sample_rate,
                spec.channels
            )));
        }
        match spec.sample_format {
            hound::SampleFormat::Float => reader
                .samples::<f32>()
                .collect::<Result<_, _>>()
                .map_err(unavailable),
            hound::SampleFormat::Int => reader
                .samples::<i16>()
                .map(|s| s.map(|x| f32::from(x) / 32768.0))
                .collect::<Result<_, _>>()
                .map_err(unavailable),
        }
    }
}

impl AudioSource for FileAudioSource {
    fn start(&mut self, mut sink: AudioSink) -> Result<(), DictationError> {
        for frame in self.samples()?.chunks(FRAME_SAMPLES) {
            sink(frame);
        }
        Ok(())
    }

    fn stop(&mut self) {}
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};

    use super::*;

    fn write_wav(
        path: &Path,
        rate: u32,
        channels: u16,
        format: hound::SampleFormat,
        bits: u16,
        samples: &[f32],
    ) {
        let spec = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: bits,
            sample_format: format,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for s in samples {
            match format {
                hound::SampleFormat::Float => writer.write_sample(*s).unwrap(),
                hound::SampleFormat::Int => writer.write_sample(i16::MAX / 2).unwrap(),
            }
        }
        writer.finalize().unwrap();
    }

    fn play(path: &Path) -> Result<Vec<usize>, DictationError> {
        let sizes = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&sizes);
        FileAudioSource::new(path).start(Box::new(move |f| {
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(f.len());
        }))?;
        let played = std::mem::take(&mut *sizes.lock().unwrap_or_else(PoisonError::into_inner));
        Ok(played)
    }

    #[test]
    fn plays_a_float_file_in_30_ms_frames() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_wav(
            &path,
            16_000,
            1,
            hound::SampleFormat::Float,
            32,
            &[0.1; 1000],
        );
        assert_eq!(play(&path).unwrap(), vec![480, 480, 40], "frames");
    }

    #[test]
    fn plays_a_16_bit_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_wav(&path, 16_000, 1, hound::SampleFormat::Int, 16, &[0.0; 10]);
        assert_eq!(play(&path).unwrap(), vec![10], "one frame");
    }

    #[test]
    fn refuses_another_format_or_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_wav(&path, 44_100, 1, hound::SampleFormat::Float, 32, &[0.0; 10]);
        assert!(
            matches!(play(&path), Err(DictationError::Unavailable(_))),
            "rate"
        );
        assert!(
            matches!(
                play(&dir.path().join("none.wav")),
                Err(DictationError::Unavailable(_))
            ),
            "missing"
        );
        FileAudioSource::new(&path).stop();
    }
}
