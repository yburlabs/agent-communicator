//! The calls to `AVSpeechSynthesizer`. They are the only unsafe code of the speaker.
#![expect(
    unsafe_code,
    reason = "AVFoundation has no safe binding: objc2 marks each call unsafe"
)]

use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::runtime::AnyObject;
use objc2_avf_audio::{
    AVAudioBuffer, AVAudioPCMBuffer, AVSpeechBoundary, AVSpeechSynthesisVoice,
    AVSpeechSynthesisVoiceQuality, AVSpeechSynthesizer, AVSpeechUtterance,
};
use objc2_foundation::NSString;
use speech_out::{Quality, SystemVoice, language_base};
use speech_out_contract::SpeechError;

use crate::apple::Synth;

/// How long the system may stay silent before the sentence counts as failed.
const SILENCE: Duration = Duration::from_secs(30);
/// How often a waiting sentence looks at `cancel`.
const TICK: Duration = Duration::from_millis(25);

/// One piece that the system made: the rate and the mono samples. `None` ends the sentence.
type Piece = Option<(u32, Vec<f32>)>;

/// The system engine: one `AVSpeechSynthesizer` for each sentence.
#[derive(Debug)]
pub(crate) struct AvSynth;

impl Synth for AvSynth {
    fn voices(&self) -> Vec<SystemVoice> {
        // SAFETY: a class method with no arguments.
        let voices = unsafe { AVSpeechSynthesisVoice::speechVoices() };
        voices
            .to_vec()
            .iter()
            .map(|voice| {
                // SAFETY: plain reads of a voice that we hold.
                let (id, name, language, quality) = unsafe {
                    (
                        voice.identifier().to_string(),
                        voice.name().to_string(),
                        voice.language().to_string(),
                        voice.quality(),
                    )
                };
                SystemVoice {
                    id,
                    name,
                    language: language_base(&language),
                    quality: quality_of(quality),
                }
            })
            .collect()
    }

    fn render(
        &self,
        voice: &str,
        sentence: &str,
        cancel: &AtomicBool,
        chunk: &mut dyn FnMut(u32, Vec<f32>),
    ) -> Result<(), SpeechError> {
        // SAFETY: the voice and the utterance are plain objects that we hold.
        let (utterance, synthesizer) = unsafe {
            let found = AVSpeechSynthesisVoice::voiceWithIdentifier(&NSString::from_str(voice))
                .ok_or(SpeechError::NotAvailable)?;
            let utterance =
                AVSpeechUtterance::speechUtteranceWithString(&NSString::from_str(sentence));
            utterance.setVoice(Some(&found));
            (utterance, AVSpeechSynthesizer::new())
        };
        let (tx, rx) = mpsc::channel::<Piece>();
        let block = RcBlock::new(move |buffer: NonNull<AVAudioBuffer>| {
            // The receiver is gone when the sentence was cancelled.
            let sent: Result<(), _> = tx.send(piece_of(buffer));
            drop(sent);
        });
        // SAFETY: the block lives until `synthesizer` is dropped below, after the last wait.
        unsafe { synthesizer.writeUtterance_toBufferCallback(&utterance, RcBlock::as_ptr(&block)) };
        let mut last = Instant::now();
        let result = loop {
            if cancel.load(Ordering::Acquire) {
                break Ok(());
            }
            // The system calls back on the main queue, which the app runs. A plain
            // thread with no main loop, such as a test, hears nothing.
            match rx.recv_timeout(TICK) {
                Ok(Some((rate, samples))) => {
                    last = Instant::now();
                    chunk(rate, samples);
                }
                Err(mpsc::RecvTimeoutError::Timeout) if last.elapsed() > SILENCE => {
                    break Err(SpeechError::Failed(
                        "the system voice made no sound".to_owned(),
                    ));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Ok(None) | Err(mpsc::RecvTimeoutError::Disconnected) => break Ok(()),
            }
        };
        // SAFETY: stopping a synthesizer that we hold is always allowed.
        unsafe { synthesizer.stopSpeakingAtBoundary(AVSpeechBoundary::Immediate) };
        drop(block);
        result
    }
}

const fn quality_of(quality: AVSpeechSynthesisVoiceQuality) -> Quality {
    if quality.0 >= AVSpeechSynthesisVoiceQuality::Premium.0 {
        Quality::Premium
    } else if quality.0 >= AVSpeechSynthesisVoiceQuality::Enhanced.0 {
        Quality::Enhanced
    } else {
        Quality::Standard
    }
}

/// The samples of one buffer of the system. A buffer with no frames ends the sentence.
fn piece_of(buffer: NonNull<AVAudioBuffer>) -> Piece {
    // SAFETY: the system passes a valid buffer that lives during the callback.
    let object: &AnyObject = unsafe { buffer.cast::<AnyObject>().as_ref() };
    let pcm: &AVAudioPCMBuffer = object.downcast_ref::<AVAudioPCMBuffer>()?;
    // SAFETY: plain reads of a buffer that is valid during the callback.
    let (frames, rate) = unsafe { (pcm.frameLength(), pcm.format().sampleRate()) };
    if frames == 0 {
        return None;
    }
    let frames = usize::try_from(frames).ok()?;
    // SAFETY: a float buffer holds a pointer to each channel, and each channel
    // holds `frameLength` samples.
    let samples = unsafe {
        let channels = pcm.floatChannelData();
        if channels.is_null() {
            return None;
        }
        let first: NonNull<f32> = *channels;
        std::slice::from_raw_parts(first.as_ptr(), frames).to_vec()
    };
    // The rate of a voice is a whole number such as 22050 or 24000.
    let rate: u32 = format!("{rate:.0}").parse().ok()?;
    Some((rate, samples))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_quality_maps_to_ours() {
        assert_eq!(
            quality_of(AVSpeechSynthesisVoiceQuality::Default),
            Quality::Standard
        );
        assert_eq!(
            quality_of(AVSpeechSynthesisVoiceQuality::Enhanced),
            Quality::Enhanced
        );
        assert_eq!(
            quality_of(AVSpeechSynthesisVoiceQuality::Premium),
            Quality::Premium
        );
    }

    #[test]
    fn this_mac_lists_voices_without_sound() {
        // Only a read of the list: nothing is spoken and nothing plays.
        let voices = AvSynth.voices();
        assert!(voices.iter().all(|v| !v.id.is_empty()));
    }
}
