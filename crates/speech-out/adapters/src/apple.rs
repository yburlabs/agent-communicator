//! The speaker for the voices of macOS.
//!
//! The system makes the sound of one sentence at a time into buffers, and our
//! own playback plays them. So the sound goes through the same output as the
//! Piper voices, and a stop or an echo guard works the same way. The system
//! engine is behind [`Synth`], so the speaker is tested without sound.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use speech_out::{SystemVoice, best_system, is_reading_voice, split_sentences};
use speech_out_contract::{Speaker, SpeechError, SpeechEvent, SpeechHandler};

use crate::apple_sys::AvSynth;
use crate::playback::{Command, Playback};
use crate::speaker::Gate;

/// An engine that makes the sound of one sentence with a system voice.
pub(crate) trait Synth: Send + Sync {
    /// The voices that are installed now. The list changes when the user downloads one.
    fn voices(&self) -> Vec<SystemVoice>;

    /// Make the sound of `sentence` with the voice `voice`. Call `chunk` with
    /// the sample rate and the mono samples of each piece, in order. Return
    /// early, with no error, when `cancel` is set.
    fn render(
        &self,
        voice: &str,
        sentence: &str,
        cancel: &AtomicBool,
        chunk: &mut dyn FnMut(u32, Vec<f32>),
    ) -> Result<(), SpeechError>;
}

/// Sends commands to the playback. The guard stops the sound when it drops.
pub(crate) struct Output {
    pub(crate) send: Arc<dyn Fn(Command) + Send + Sync>,
    pub(crate) _guard: Box<dyn Send>,
}

/// Opens the playback of one speech: the handler of events and the call at its end.
pub(crate) type Open = Box<dyn Fn(SpeechHandler) -> Result<Output, SpeechError> + Send + Sync>;

/// The playback on the default sound output.
fn open_playback(events: SpeechHandler) -> Result<Output, SpeechError> {
    let playback = Playback::start(events, || {})?;
    let commands = playback.sender();
    Ok(Output {
        send: Arc::new(move |command| {
            // A closed channel means the playback is over, so nothing is lost.
            let sent: Result<(), _> = commands.send(command);
            drop(sent);
        }),
        _guard: Box::new(playback),
    })
}

struct Running {
    gate: Arc<Gate>,
    cancel: Arc<AtomicBool>,
    output: Output,
    thread: JoinHandle<()>,
}

/// Reads a text aloud with a voice of macOS.
pub struct AppleSpeaker {
    synth: Arc<dyn Synth>,
    open: Open,
    running: Mutex<Option<Running>>,
}

impl std::fmt::Debug for AppleSpeaker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AppleSpeaker")
    }
}

impl AppleSpeaker {
    /// The speaker for the voices of this Mac.
    #[must_use]
    pub fn system() -> Self {
        Self::with(Arc::new(AvSynth), Box::new(open_playback))
    }

    /// The same speaker with no sound: the playback counts the samples and
    /// tells `log`. The dev app uses it to test the voices while nobody listens.
    #[must_use]
    pub fn silent(log: Arc<dyn Fn(&str) + Send + Sync>) -> Self {
        let open: Open = Box::new(move |events| {
            let log = Arc::clone(&log);
            let heard = AtomicUsize::new(0);
            let events = Mutex::new(events);
            let tell = move |event: SpeechEvent| {
                (events.lock().unwrap_or_else(PoisonError::into_inner))(event);
            };
            Ok(Output {
                send: Arc::new(move |command| match command {
                    Command::Sentence { index, count } => {
                        log(&format!("silent playback: sentence {}/{count}", index + 1));
                        tell(SpeechEvent::Sentence { index, count });
                    }
                    Command::Audio { rate, samples } => {
                        heard.fetch_add(samples.len(), Ordering::Relaxed);
                        log(&format!(
                            "silent playback: {} samples at {rate} Hz",
                            samples.len()
                        ));
                    }
                    Command::End => {
                        log(&format!(
                            "silent playback: end, {} samples in all",
                            heard.load(Ordering::Relaxed)
                        ));
                        tell(SpeechEvent::Finished);
                    }
                }),
                _guard: Box::new(()),
            })
        });
        Self::with(Arc::new(AvSynth), open)
    }

    pub(crate) fn with(synth: Arc<dyn Synth>, open: Open) -> Self {
        Self {
            synth,
            open,
            running: Mutex::new(None),
        }
    }

    /// The voices that are installed now, for reading: the system lists more,
    /// such as the novelty voices. Call it again to see a new download.
    #[must_use]
    pub fn voices(&self) -> Vec<SystemVoice> {
        self.synth
            .voices()
            .into_iter()
            .filter(|voice| is_reading_voice(&voice.id))
            .collect()
    }

    /// Read `text` with the voice `voice` (its identifier). It stops an
    /// earlier speech first.
    ///
    /// # Errors
    ///
    /// Returns an error if the sound output does not open or the thread does not start.
    pub fn speak_with(
        &self,
        voice: &str,
        text: &str,
        events: SpeechHandler,
    ) -> Result<(), SpeechError> {
        self.stop();
        let gate = Arc::new(Gate::new(events));
        let sink = Arc::clone(&gate);
        let output = (self.open)(Box::new(move |event| sink.emit(event)))?;
        let cancel = Arc::new(AtomicBool::new(false));
        let job = Job {
            synth: Arc::clone(&self.synth),
            voice: voice.to_owned(),
            sentences: split_sentences(text),
            cancel: Arc::clone(&cancel),
            send: Arc::clone(&output.send),
            gate: Arc::clone(&gate),
        };
        let thread = thread::Builder::new()
            .name("apple-speech".to_owned())
            .spawn(move || job.run())
            .map_err(|e| SpeechError::Failed(e.to_string()))?;
        *self.running.lock().unwrap_or_else(PoisonError::into_inner) = Some(Running {
            gate,
            cancel,
            output,
            thread,
        });
        Ok(())
    }
}

/// What the thread of one speech needs.
struct Job {
    synth: Arc<dyn Synth>,
    voice: String,
    sentences: Vec<String>,
    cancel: Arc<AtomicBool>,
    send: Arc<dyn Fn(Command) + Send + Sync>,
    gate: Arc<Gate>,
}

impl Job {
    fn run(&self) {
        let count = self.sentences.len();
        for (index, sentence) in self.sentences.iter().enumerate() {
            if self.cancel.load(Ordering::Acquire) {
                return;
            }
            (self.send)(Command::Sentence { index, count });
            let sent = Arc::clone(&self.send);
            let result =
                self.synth
                    .render(&self.voice, sentence, &self.cancel, &mut |rate, samples| {
                        sent(Command::Audio { rate, samples });
                    });
            if let Err(error) = result {
                self.gate.emit(SpeechEvent::Failed(error.to_string()));
                // No `Finished` follows a failure: close first, then let the playback end.
                self.gate.close();
                (self.send)(Command::End);
                return;
            }
        }
        if !self.cancel.load(Ordering::Acquire) {
            (self.send)(Command::End);
        }
    }
}

impl Speaker for AppleSpeaker {
    fn speak(&self, text: &str, language: &str, events: SpeechHandler) -> Result<(), SpeechError> {
        let voices = self.voices();
        let voice = best_system(&voices, language).ok_or(SpeechError::NotAvailable)?;
        self.speak_with(&voice.id, text, events)
    }

    fn stop(&self) {
        let running = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(running) = running {
            running.gate.close();
            running.cancel.store(true, Ordering::Release);
            // The playback stops the sound when its guard drops.
            drop(running.output);
            // A panic in the thread is its own end.
            drop(running.thread.join());
        }
    }
}

impl Drop for AppleSpeaker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use speech_out::Quality;

    use super::*;

    struct Fake {
        fail_on: Option<&'static str>,
        /// Sentences that `render` was asked for, in order.
        asked: Mutex<Vec<String>>,
        /// Holds `render` until the speech is cancelled.
        hang: bool,
    }

    impl Synth for Fake {
        fn voices(&self) -> Vec<SystemVoice> {
            let voice = |id: &str, name: &str, language: &str, quality| SystemVoice {
                id: id.to_owned(),
                name: name.to_owned(),
                language: language.to_owned(),
                quality,
            };
            vec![
                voice(
                    "com.apple.voice.compact.ru-RU.Milena",
                    "Milena",
                    "ru",
                    Quality::Standard,
                ),
                voice(
                    "com.apple.speech.synthesis.voice.Zarvox",
                    "Zarvox",
                    "en",
                    Quality::Standard,
                ),
            ]
        }

        fn render(
            &self,
            _voice: &str,
            sentence: &str,
            cancel: &AtomicBool,
            chunk: &mut dyn FnMut(u32, Vec<f32>),
        ) -> Result<(), SpeechError> {
            self.asked
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(sentence.to_owned());
            if self.fail_on == Some(sentence) {
                return Err(SpeechError::Failed("no voice data".to_owned()));
            }
            if self.hang {
                while !cancel.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(5));
                }
                return Ok(());
            }
            chunk(22_050, vec![0.1; 100]);
            chunk(22_050, vec![0.2; 50]);
            Ok(())
        }
    }

    struct Guard(Arc<AtomicUsize>);

    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// A playback that records the commands, and says `Started`, each sentence and `Finished`.
    fn recording() -> (Open, Arc<Mutex<Vec<String>>>, Arc<AtomicUsize>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let drops = Arc::new(AtomicUsize::new(0));
        let (seen, dropped) = (Arc::clone(&log), Arc::clone(&drops));
        let open: Open = Box::new(move |events| {
            let seen = Arc::clone(&seen);
            let events = Arc::new(Mutex::new(events));
            Ok(Output {
                send: Arc::new(move |command| {
                    let line = match command {
                        Command::Sentence { index, count } => {
                            (events.lock().unwrap())(SpeechEvent::Sentence { index, count });
                            format!("sentence {index}/{count}")
                        }
                        Command::Audio { rate, samples } => {
                            format!("audio {rate} {}", samples.len())
                        }
                        Command::End => {
                            (events.lock().unwrap())(SpeechEvent::Finished);
                            "end".to_owned()
                        }
                    };
                    seen.lock().unwrap().push(line);
                }),
                _guard: Box::new(Guard(Arc::clone(&dropped))),
            })
        });
        (open, log, drops)
    }

    fn wait(until: impl Fn() -> bool) {
        let start = Instant::now();
        while !until() {
            assert!(start.elapsed() < Duration::from_secs(5), "timed out");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn fake(fail_on: Option<&'static str>, hang: bool) -> Arc<Fake> {
        Arc::new(Fake {
            fail_on,
            asked: Mutex::new(Vec::new()),
            hang,
        })
    }

    #[test]
    fn the_voices_leave_out_the_novelty_ones() {
        let (open, ..) = recording();
        let speaker = AppleSpeaker::with(fake(None, false), open);
        let names: Vec<_> = speaker.voices().into_iter().map(|v| v.name).collect();
        assert_eq!(names, ["Milena"]);
    }

    #[test]
    fn a_text_plays_sentence_by_sentence_and_finishes() {
        let (open, log, _) = recording();
        let speaker = AppleSpeaker::with(fake(None, false), open);
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        speaker
            .speak_with(
                "com.apple.voice.compact.ru-RU.Milena",
                "Привет. Как дела?",
                Box::new(move |e| sink.lock().unwrap().push(e)),
            )
            .unwrap();
        wait(|| events.lock().unwrap().contains(&SpeechEvent::Finished));
        assert_eq!(
            *log.lock().unwrap(),
            [
                "sentence 0/2",
                "audio 22050 100",
                "audio 22050 50",
                "sentence 1/2",
                "audio 22050 100",
                "audio 22050 50",
                "end",
            ]
        );
    }

    #[test]
    fn a_failure_ends_with_failed_and_no_finished() {
        let (open, ..) = recording();
        let speaker = AppleSpeaker::with(fake(Some("Два."), false), open);
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        speaker
            .speak_with(
                "x",
                "Раз. Два. Три.",
                Box::new(move |e| sink.lock().unwrap().push(e)),
            )
            .unwrap();
        wait(|| {
            events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, SpeechEvent::Failed(_)))
        });
        thread::sleep(Duration::from_millis(50));
        assert!(!events.lock().unwrap().contains(&SpeechEvent::Finished));
    }

    #[test]
    fn stop_silences_at_once_and_the_handler_hears_no_more() {
        let (open, _, drops) = recording();
        let synth = fake(None, true);
        let speaker = AppleSpeaker::with(Arc::<Fake>::clone(&synth), open);
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        speaker
            .speak_with(
                "x",
                "Раз. Два.",
                Box::new(move |e| sink.lock().unwrap().push(e)),
            )
            .unwrap();
        wait(|| synth.asked.lock().unwrap().len() == 1);
        speaker.stop();
        assert_eq!(drops.load(Ordering::SeqCst), 1, "the playback was dropped");
        assert_eq!(
            synth.asked.lock().unwrap().len(),
            1,
            "the next sentence never started"
        );
        assert!(!events.lock().unwrap().contains(&SpeechEvent::Finished));
    }

    #[test]
    fn a_new_speech_stops_the_old_one() {
        let (open, _, drops) = recording();
        let speaker = AppleSpeaker::with(fake(None, true), open);
        speaker.speak_with("x", "Раз.", Box::new(|_| {})).unwrap();
        speaker.speak_with("x", "Два.", Box::new(|_| {})).unwrap();
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_speaker_trait_takes_the_best_voice_or_says_not_available() {
        let (open, ..) = recording();
        let speaker = AppleSpeaker::with(fake(None, false), open);
        assert_eq!(
            speaker.speak("Hello.", "en", Box::new(|_| {})),
            Err(SpeechError::NotAvailable),
            "only a novelty voice speaks English"
        );
        speaker.speak("Привет.", "ru", Box::new(|_| {})).unwrap();
    }

    #[test]
    fn an_output_that_does_not_open_is_an_error_and_nothing_runs() {
        let synth = fake(None, false);
        let open: Open = Box::new(|_| Err(SpeechError::NotAvailable));
        let speaker = AppleSpeaker::with(Arc::<Fake>::clone(&synth), open);
        assert_eq!(
            speaker.speak_with("x", "Привет.", Box::new(|_| {})),
            Err(SpeechError::NotAvailable)
        );
        assert!(synth.asked.lock().unwrap().is_empty());
    }
}
