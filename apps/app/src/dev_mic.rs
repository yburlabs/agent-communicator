//! A fake microphone for the dev app, to test the whole voice chain with no real sound.
//!
//! Only a test copy of the dev app has it, and only if
//! `AGENT_COMMUNICATOR_DEV_AUDIO` names its folder (see `test_copy`). It is
//! then the only input channel. The source plays each `.wav` file that
//! appears in the folder (16 kHz mono) and then renames it to `.done`.
//! Between files it gives room noise in real time, as a real microphone does.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use dictation_adapters::FileAudioSource;
use dictation_contract::{AudioSink, AudioSource, Channel, DictationError};

/// The device name of the fake microphone.
const DEVICE: &str = "dev-mic";
/// One frame of room noise is 30 ms at 16 kHz. A real microphone is never digitally silent.
fn room_noise(seed: &mut u32) -> [f32; 480] {
    let mut frame = [0.0; 480];
    for sample in &mut frame {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        // About -60 dB: a quiet room.
        *sample = (f32::from(u16::try_from(*seed >> 16).unwrap_or(0)) / 32768.0 - 1.0) * 0.001;
    }
    frame
}
const FRAME: Duration = Duration::from_millis(30);

/// The folder to watch, if the fake microphone is on. A folder in the data
/// folder never turns it on, so the user's copy keeps its real microphone.
pub(crate) fn folder(data_dir: &Path) -> Option<PathBuf> {
    crate::test_copy::dev_audio().filter(|dir| crate::voice_log::is_dev(data_dir) && dir.is_dir())
}

/// The only channel while the fake microphone is on.
pub(crate) fn channel() -> Channel {
    Channel::Input {
        device: DEVICE.to_owned(),
    }
}

/// Plays the files of a folder as if a person spoke them.
pub(crate) struct DevMic {
    dir: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl DevMic {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
        }
    }
}

/// The oldest `.wav` file of the folder, by name.
fn next_wav(dir: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "wav"))
        .collect();
    found.sort();
    found.into_iter().next()
}

fn run(dir: &Path, stop: &AtomicBool, sink: AudioSink) {
    let sink = Arc::new(Mutex::new(sink));
    let mut seed = 1_u32;
    while !stop.load(Ordering::Acquire) {
        if let Some(wav) = next_wav(dir) {
            let done = wav.with_extension("done");
            if std::fs::rename(&wav, &done).is_ok() {
                crate::voice_log::line(&format!("dev-mic plays {}", done.display()));
                let forward = Arc::clone(&sink);
                let played = FileAudioSource::new(&done).start(Box::new(move |frames| {
                    (forward.lock().unwrap_or_else(PoisonError::into_inner))(frames);
                    // A real microphone gives sound as fast as it is spoken, so a
                    // test can place it beside an app that plays the same speech.
                    thread::sleep(FRAME);
                }));
                if let Err(error) = played {
                    crate::voice_log::line(&format!("dev-mic: {error}"));
                }
                continue;
            }
        }
        (sink.lock().unwrap_or_else(PoisonError::into_inner))(&room_noise(&mut seed));
        thread::sleep(FRAME);
    }
}

impl AudioSource for DevMic {
    fn start(&mut self, sink: AudioSink) -> Result<(), DictationError> {
        self.stop();
        self.stop.store(false, Ordering::Release);
        let dir = self.dir.clone();
        let stop = Arc::clone(&self.stop);
        self.thread = Some(
            thread::Builder::new()
                .name("dev-mic".to_owned())
                .spawn(move || run(&dir, &stop, sink))
                .map_err(|e| DictationError::Failed(e.to_string()))?,
        );
        Ok(())
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            // A panic in the thread is its own end.
            drop(thread.join());
        }
    }
}

impl Drop for DevMic {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[test]
    fn it_gives_silence_and_marks_a_bad_file_done() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.wav"), b"not a wav").unwrap();
        let frames = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&frames);
        let mut mic = DevMic::new(dir.path().to_path_buf());
        mic.start(Box::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        }))
        .unwrap();
        thread::sleep(Duration::from_millis(200));
        mic.stop();
        assert!(frames.load(Ordering::SeqCst) >= 3, "silence keeps coming");
        assert!(dir.path().join("a.done").exists(), "the file is taken");
        assert!(!dir.path().join("a.wav").exists(), "and not played twice");
    }

    #[test]
    fn a_folder_never_turns_the_fake_microphone_on() {
        let root = tempfile::tempdir().unwrap();
        let dev = root.path().join("app.dev");
        std::fs::create_dir_all(dev.join("dev-audio")).unwrap();
        assert!(
            folder(&dev).is_none(),
            "only the environment of a test copy turns it on"
        );
    }
}
