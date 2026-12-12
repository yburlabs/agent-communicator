//! Voice input: one click listens to every channel, the next click stops.
//!
//! [`Voice`] runs a controller thread while the user listens. For each
//! channel (an input device or the system output) the thread opens a
//! recognizer session and an audio source. The recognizer events become
//! turns, and each turn goes to the journal. The thread also polls the
//! list of channels, so a device that the user plugs in or removes opens or
//! closes its own channel and the others keep running.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use dictation::{
    DuplicateFilter, Mic, MusicSpell, MusicTracker, TurnAssembler, is_music, level, wanted,
};
use dictation_adapters::{CpalAudioSource, available_channels};
use dictation_contract::{
    AudioSource, Channel, ChannelInfo, DictationError, RecognitionSession, Recognizer,
    SAMPLE_RATE_HZ,
};
use notes_feed_contract::{ActivitySink, Happening};
use transcript_journal::{SessionInfo, music_event, record};
use transcript_journal_adapters::SqliteJournal;
use transcript_journal_contract::Journal;
use voice_commands_contract::Listener;

/// How often the product reads the list of channels.
/// The slow poll of the channels. Core Audio tells of a change at once; the
/// poll finds what it missed.
const POLL: Duration = Duration::from_secs(10);
/// A microphone that gives no audio for this long has stalled. A working one gives frames even in silence.
const SILENT_AFTER: Duration = Duration::from_secs(3);
/// How long a channel waits after a failure before the next try.
const RETRY_AFTER: Duration = Duration::from_secs(10);
/// The sound of the speaker fades in the room for about this long after it ends, in seconds.
const ECHO_TAIL: f64 = 0.3;
/// How long the audio times of our speech stay in the list, in seconds.
const ECHO_KEEP: f64 = 120.0;
/// A push to the recognizer that takes longer than this is logged.
const SLOW_PUSH: Duration = Duration::from_secs(2);
/// How often the controller logs each channel.
const BEAT: Duration = Duration::from_secs(10);
/// How often the controller checks for the stop signal while it waits.
const STOP_STEP: Duration = Duration::from_millis(50);

/// Makes the audio source of a channel.
type SourceFactory = Box<dyn Fn(&Channel) -> Box<dyn AudioSource> + Send + Sync>;

/// The parts that [`Voice`] needs. The product gives real ones, a test gives fakes.
pub struct Ports {
    /// Makes a recognizer for a channel. Each channel has its own, so each has its own worker.
    pub recognizer: Box<dyn Fn() -> Box<dyn Recognizer> + Send + Sync>,
    /// Makes the audio source of a channel.
    pub source: SourceFactory,
    /// Lists the channels that exist now.
    pub channels: Box<dyn Fn() -> Vec<Channel> + Send + Sync>,
    /// Where the turns go.
    pub journal: Arc<dyn Journal>,
    /// The time now, in milliseconds since the Unix epoch.
    pub now_ms: Box<dyn Fn() -> i64 + Send + Sync>,
    /// How often to read the list of channels, if nothing tells of a change.
    pub poll: Duration,
    /// Tells at once, and only once, that the list of channels may have
    /// changed. The controller reads the list then, not only at each poll.
    pub changed: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// Hears the words as they come. The voice commands use it.
    pub listener: Option<Arc<dyn Listener>>,
    /// When to give up on a channel that went quiet or failed.
    pub watch: Watch,
    /// True while the app's own speech plays. The microphone hears it, so a turn
    /// of an input channel that overlaps it is echo, not the user.
    pub speaking: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// Hears that words come and turns commit, for the satellite.
    pub activity: Option<Arc<dyn ActivitySink>>,
}

/// When the controller reopens a channel.
#[derive(Debug, Clone, Copy)]
pub struct Watch {
    /// A channel that gives no audio for this long is closed and opened again.
    /// `None` turns the check off, for a source that ends by itself.
    pub silent_after: Option<Duration>,
    /// A channel that failed to open, or was closed as quiet, waits this long
    /// before the next try. A denied permission is never tried again.
    pub retry_after: Duration,
}

impl std::fmt::Debug for Ports {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ports")
    }
}

/// The channels to open. It logs each device once for each decision, so the
/// log tells why a headset microphone is open or skipped.
fn choose(
    found: &[ChannelInfo],
    bluetooth_inputs: bool,
    logged: &Mutex<HashSet<String>>,
) -> Vec<Channel> {
    let chosen = wanted(found, bluetooth_inputs);
    for info in found {
        let state = if chosen.contains(&info.channel) {
            "open"
        } else {
            "skipped"
        };
        let line = format!("{} {:?} {state}", info.channel.id(), info.transport);
        if logged
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(line.clone())
        {
            log(&line);
        }
    }
    chosen
}

/// The level (RMS) above which an app channel carries sound, about -80 dB: a tap is silent when nothing plays.
const APP_SOUND: f32 = 0.0001;

fn log(message: &str) {
    crate::voice_log::line(message);
}

/// What the controller knows of a running channel.
struct Stats {
    born: Instant,
    /// The milliseconds from `born` to the last audio frame.
    last_frame_ms: AtomicU64,
    frames: AtomicU64,
    turns: AtomicU64,
    /// The recognizer failed, so the session can give no more turns.
    broken: AtomicBool,
    /// The recognizer is working on a push. A busy recognizer is slow, and the microphone is fine.
    pushing: AtomicBool,
}

impl Stats {
    fn new() -> Self {
        Self {
            born: Instant::now(),
            last_frame_ms: AtomicU64::new(0),
            frames: AtomicU64::new(0),
            turns: AtomicU64::new(0),
            broken: AtomicBool::new(false),
            pushing: AtomicBool::new(false),
        }
    }

    fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.born.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn frame(&self) {
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.touch();
    }

    /// The audio was handled just now. A slow recognizer must not look like a dead microphone.
    fn touch(&self) {
        self.last_frame_ms
            .store(self.elapsed_ms(), Ordering::Relaxed);
    }

    fn quiet_for(&self) -> Duration {
        Duration::from_millis(
            self.elapsed_ms()
                .saturating_sub(self.last_frame_ms.load(Ordering::Relaxed)),
        )
    }

    /// Why the channel must be opened again, if it must.
    fn sick(&self, silent_after: Option<Duration>) -> Option<String> {
        if self.broken.load(Ordering::Relaxed) {
            return Some("the recognizer failed".to_owned());
        }
        silent_after
            .filter(|limit| !self.pushing.load(Ordering::Relaxed) && self.quiet_for() > *limit)
            .map(|_| format!("no audio for {} s", self.quiet_for().as_secs()))
    }

    fn summary(&self) -> String {
        format!(
            "frames={} turns={} quiet={}s",
            self.frames.load(Ordering::Relaxed),
            self.turns.load(Ordering::Relaxed),
            self.quiet_for().as_secs()
        )
    }
}

/// What a finished turn needs to reach the commands and the journal. A held
/// microphone turn keeps its own, because its channel can close while it waits.
#[derive(Clone)]
struct Emitter {
    journal: Arc<dyn Journal>,
    info: SessionInfo,
    listener: Option<Arc<dyn Listener>>,
    channel: String,
    stats: Arc<Stats>,
    activity: Option<Arc<dyn ActivitySink>>,
}

/// A microphone turn that waits for the app channel to say if it is a copy.
type HeldTurn = (Emitter, dictation_contract::Turn);

/// The microphone turns that may repeat an app turn, for all channels.
type Duplicates = Arc<Mutex<DuplicateFilter<HeldTurn>>>;

impl Emitter {
    /// Give a finished turn to the commands and the journal.
    fn emit(&self, turn: &dictation_contract::Turn) {
        self.stats.turns.fetch_add(1, Ordering::Relaxed);
        crate::voice_log::trace(&format!("{} commits: {}", self.channel, turn.text));
        if let Some(listener) = &self.listener {
            listener.turn(&self.channel, &turn.text, clock_ms());
        }
        if let Some(utterance) = record(&self.info, turn) {
            match self.journal.append(utterance) {
                Ok(_) => {
                    if let Some(activity) = &self.activity {
                        activity.tell(Happening::Committed);
                    }
                }
                Err(error) => log(&error.to_string()),
            }
        }
    }
}

/// The state of one channel's session: the recognizer, the assembler and the journal.
struct Recorder {
    session: Box<dyn RecognitionSession>,
    assembler: TurnAssembler,
    journal: Arc<dyn Journal>,
    info: SessionInfo,
    /// Hears the words as they come, for the voice commands.
    listener: Option<Arc<dyn Listener>>,
    /// The id of the channel, such as `input:<uid>`.
    channel: String,
    stats: Arc<Stats>,
    /// The samples given to the recognizer, to tell the time of the audio.
    audio_samples: usize,
    /// True while the app's own speech plays.
    speaking: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// The audio time of our own speech, from and to, in seconds, with the tail.
    echo: Vec<(f64, f64)>,
    /// Hears that words come and turns commit.
    activity: Option<Arc<dyn ActivitySink>>,
    /// Finds the microphone turns that only repeat an app turn.
    duplicates: Duplicates,
    /// The wall clock time of the first sample of the audio, in milliseconds.
    /// A block never arrives before its sound, so the smallest difference
    /// between the arrival and the audio time is the best guess.
    origin_ms: Option<i64>,
}

/// `seconds` of audio, in milliseconds.
fn audio_ms(seconds: f64) -> i64 {
    let time = Duration::try_from_secs_f64(seconds).unwrap_or_default();
    i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
}

/// The time now, in milliseconds since the Unix epoch.
fn clock_ms() -> i64 {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

impl Recorder {
    /// `seconds` is the length of the audio that gave `events`. It is the clock
    /// of the assembler, which ends a turn after 2.5 s with no event.
    fn handle(
        &mut self,
        events: Vec<dictation_contract::TranscriptEvent>,
        last: bool,
        seconds: f64,
    ) {
        let mut turns = Vec::new();
        for event in events {
            if !matches!(event, dictation_contract::TranscriptEvent::Partial { .. }) {
                crate::voice_log::trace(&format!("{} event {event:?}", self.channel));
            }
            if let dictation_contract::TranscriptEvent::Partial { text } = &event {
                if let Some(listener) = &self.listener {
                    listener.partial(&self.channel, text, clock_ms());
                }
                if let Some(activity) = &self.activity {
                    activity.tell(Happening::Heard);
                }
            }
            self.note_progress(&event);
            turns.extend(self.assembler.push(event));
        }
        turns.extend(self.assembler.tick(seconds));
        if last {
            turns.extend(self.assembler.finish());
        }
        for turn in turns {
            self.emit(&turn);
        }
        self.settle();
    }

    /// The wall clock time, in milliseconds, of `seconds` of this channel's audio.
    fn wall_ms(&self, seconds: f64) -> i64 {
        self.origin_ms
            .unwrap_or_else(clock_ms)
            .saturating_add(audio_ms(seconds))
    }

    /// An app engine that answers for audio up to a time has passed it: the
    /// microphone turns that wait for it can be decided.
    fn note_progress(&self, event: &dictation_contract::TranscriptEvent) {
        if !self.channel.starts_with("output:") {
            return;
        }
        let at = match event {
            dictation_contract::TranscriptEvent::EndOfTurn { at, .. } => Some(*at),
            dictation_contract::TranscriptEvent::Commit { words }
            | dictation_contract::TranscriptEvent::Replace { words } => {
                words.iter().map(|word| word.end).reduce(f64::max)
            }
            dictation_contract::TranscriptEvent::Partial { .. }
            | dictation_contract::TranscriptEvent::Language { .. } => None,
        };
        if let Some(at) = at {
            lock(&self.duplicates).app_progress(&self.channel, self.wall_ms(at));
        }
    }

    /// Decide the held microphone turns that the app channels have passed.
    fn settle(&self) {
        if self.channel.starts_with("output:") {
            settle_held(&self.duplicates);
        }
    }

    /// The turn overlaps our own speech, on a channel that has a microphone.
    fn is_echo(&self, turn: &dictation_contract::Turn) -> bool {
        self.channel.starts_with("input:")
            && self
                .echo
                .iter()
                .any(|&(from, to)| turn.started_at < to && turn.ended_at > from)
    }

    /// Note the audio time in which our own speech played.
    fn note_echo(&mut self, from: f64, to: f64) {
        let to = to + ECHO_TAIL;
        match self.echo.last_mut() {
            Some(last) if from <= last.1 => last.1 = to,
            _ => self.echo.push((from, to)),
        }
        // A turn is never older than the last minute or so.
        self.echo.retain(|&(_, end)| end + ECHO_KEEP > to);
    }

    fn seconds_heard(&self) -> f64 {
        f64::from(u32::try_from(self.audio_samples).unwrap_or(u32::MAX)) / f64::from(SAMPLE_RATE_HZ)
    }

    fn emitter(&self) -> Emitter {
        Emitter {
            journal: Arc::clone(&self.journal),
            info: self.info.clone(),
            listener: self.listener.clone(),
            channel: self.channel.clone(),
            stats: Arc::clone(&self.stats),
            activity: self.activity.clone(),
        }
    }

    /// Give a finished turn to the commands and the journal, unless it is a copy.
    fn emit(&self, turn: &dictation_contract::Turn) {
        if self.is_echo(turn) {
            // Our own voice, heard by the microphone. It is no note and no command.
            // A «стоп» still works: the commands read it as a partial.
            crate::voice_log::trace(&format!("{} echo dropped: {}", self.channel, turn.text));
            if let Some(listener) = &self.listener {
                listener.partial(&self.channel, &turn.text, clock_ms());
            }
            return;
        }
        let emitter = self.emitter();
        let (start, end) = (self.wall_ms(turn.started_at), self.wall_ms(turn.ended_at));
        if self.channel.starts_with("output:") {
            // The app channel wins: the microphone turns that repeat it are dropped.
            lock(&self.duplicates).app_turn(&self.channel, start, end, &turn.text);
            emitter.emit(turn);
            settle_held(&self.duplicates);
        } else if self.channel.starts_with("input:") {
            let verdict = lock(&self.duplicates).mic_turn(
                clock_ms(),
                start,
                end,
                &turn.text,
                (emitter.clone(), turn.clone()),
            );
            match verdict {
                Mic::Pass(_) => emitter.emit(turn),
                Mic::Drop(_) => crate::voice_log::trace(&format!(
                    "{} copy of an app dropped: {}",
                    self.channel, turn.text
                )),
                Mic::Held => crate::voice_log::trace(&format!(
                    "{} held for an app turn: {}",
                    self.channel, turn.text
                )),
            }
        } else {
            emitter.emit(turn);
        }
    }

    fn push(&mut self, frames: &[f32]) {
        let began = Instant::now();
        let from = self.seconds_heard();
        self.audio_samples = self.audio_samples.saturating_add(frames.len());
        let arrived = clock_ms();
        let heard_ms = audio_ms(self.seconds_heard());
        self.origin_ms = Some(
            self.origin_ms
                .map_or(arrived - heard_ms, |origin| origin.min(arrived - heard_ms)),
        );
        // The sound of an app is noted when it is captured: the app engine may
        // be far behind, and the microphone turns must wait for it.
        if self.channel.starts_with("output:") && level(frames) > APP_SOUND {
            let at = self.wall_ms(self.seconds_heard());
            lock(&self.duplicates).app_sound(&self.channel, at);
        }
        if self.speaking.as_ref().is_some_and(|speaking| speaking()) {
            let to = self.seconds_heard();
            self.note_echo(from, to);
        }
        self.stats.pushing.store(true, Ordering::Relaxed);
        match self.session.push(frames) {
            Ok(events) => {
                // A block is far below 2^53 samples, so the conversion is exact.
                let seconds = f64::from(u32::try_from(frames.len()).unwrap_or(u32::MAX))
                    / f64::from(SAMPLE_RATE_HZ);
                self.handle(events, false, seconds);
            }
            Err(error) => {
                log(&format!("{}: the recognizer failed: {error}", self.channel));
                self.stats.broken.store(true, Ordering::Relaxed);
            }
        }
        // The engine ends a sentence before it sends the last words. If they never come, the live text is the turn.
        if let Some(turn) = self.assembler.settle(self.seconds_heard()) {
            self.emit(&turn);
        }
        self.stats.pushing.store(false, Ordering::Relaxed);
        self.stats.touch();
        if began.elapsed() > SLOW_PUSH {
            log(&format!(
                "{}: the recognizer took {} ms for one push",
                self.channel,
                began.elapsed().as_millis()
            ));
        }
    }

    fn finish(&mut self) {
        match self.session.finish() {
            Ok(events) => self.handle(events, true, 0.0),
            Err(error) => {
                log(&error.to_string());
                self.handle(Vec::new(), true, 0.0);
            }
        }
        if self.channel.starts_with("output:") {
            // Nothing more comes from this app: the turns that waited for it are the user's.
            lock(&self.duplicates).app_closed(&self.channel);
            settle_held(&self.duplicates);
        }
    }
}

/// One open channel.
struct Open {
    source: Box<dyn AudioSource>,
    recorder: Arc<Mutex<Recorder>>,
    stats: Arc<Stats>,
}

impl Open {
    fn close(mut self, channel: &Channel) {
        self.source.stop();
        log(&format!("close {}: {}", channel.id(), self.stats.summary()));
        self.recorder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .finish();
    }
}

/// What the controller thread shares with its owner.
struct Shared {
    ports: Ports,
    /// The peak level since the last read, as `f32` bits. Levels are never negative, so the bits order like the numbers.
    peak: AtomicU32,
    last_error: Mutex<Option<String>>,
    duplicates: Duplicates,
}

#[derive(Debug)]
struct Running {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// Voice input for the whole app.
#[derive(Debug)]
pub struct Voice {
    shared: Arc<Shared>,
    running: Mutex<Option<Running>>,
    /// The controller that was asked to stop and still writes the last words.
    finishing: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Shared")
    }
}

impl Voice {
    /// Voice input that uses `ports`. Nothing runs until [`Voice::start`].
    #[must_use]
    pub fn new(ports: Ports) -> Self {
        Self {
            shared: Arc::new(Shared {
                ports,
                peak: AtomicU32::new(0),
                last_error: Mutex::new(None),
                duplicates: Arc::new(Mutex::new(DuplicateFilter::new())),
            }),
            running: Mutex::new(None),
            finishing: Mutex::new(None),
        }
    }

    /// Start to listen to every channel. It returns at once: the controller
    /// thread opens the channels, which can take a while.
    pub fn start(&self) {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if running.is_some() {
            return;
        }
        // The last session must end before a new one opens the same devices.
        self.wait_for_finish();
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::clone(&self.shared);
        let stopped = Arc::clone(&stop);
        let spawned = thread::Builder::new()
            .name("voice-controller".to_owned())
            .spawn(move || control(&shared, &stopped));
        match spawned {
            Ok(thread) => {
                *running = Some(Running { stop, thread });
                drop(running);
                self.tell(Happening::ListeningStarted);
            }
            Err(error) => log(&error.to_string()),
        }
    }

    fn tell(&self, happening: Happening) {
        if let Some(activity) = &self.shared.ports.activity {
            activity.tell(happening);
        }
    }

    /// Ask to stop listening. It returns at once: the controller writes the
    /// last words to the journal in the background.
    pub fn stop(&self) {
        let running = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(Running { stop, thread }) = running {
            self.tell(Happening::ListeningStopped);
            stop.store(true, Ordering::Release);
            *self
                .finishing
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(thread);
        }
    }

    /// Move a running recording to the recognizer that the next session
    /// asks for: close the channels and open them again. It does nothing
    /// while the app does not listen. It waits for the last words.
    pub fn restart(&self) {
        let listening = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some();
        if listening {
            self.stop();
            self.start();
        }
    }

    /// Stop listening and wait until the last words are in the journal.
    pub fn shutdown(&self) {
        self.stop();
        self.wait_for_finish();
    }

    fn wait_for_finish(&self) {
        let finishing = self
            .finishing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(thread) = finishing {
            // A panic in the controller is its own end.
            drop(thread.join());
        }
    }

    /// The loudest level since the last call, from 0 to 1, for the button.
    #[must_use]
    pub fn take_level(&self) -> f32 {
        f32::from_bits(self.shared.peak.swap(0, Ordering::Relaxed))
    }

    /// The last error of a channel, such as a denied permission.
    #[must_use]
    pub fn last_error(&self) -> Option<String> {
        self.shared
            .last_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Voice input with the real engine, microphones and journal.
    ///
    /// # Errors
    ///
    /// Gives an error if the data folder or the journal cannot open.
    ///
    /// `bluetooth_inputs` says if the microphone of a Bluetooth headset counts as a
    /// channel. The menu changes it, and the next channel poll follows it.
    /// `listener` hears the words of each channel as they come. `speaking` tells
    /// when the app's own speech plays, so the microphone does not take it for the user.
    /// `activity` hears that words come and turns commit, for the satellite.
    pub fn product(
        places: &Locations,
        recognizer: Box<dyn Fn() -> Box<dyn Recognizer> + Send + Sync>,
        bluetooth_inputs: Arc<AtomicBool>,
        listener: Option<Arc<dyn Listener>>,
        speaking: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
        activity: Option<Arc<dyn ActivitySink>>,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(&places.data_dir)
            .map_err(|e| format!("{}: {e}", places.data_dir.display()))?;
        let journal = SqliteJournal::open(places.data_dir.join("transcripts.sqlite"))
            .map_err(|e| e.to_string())?;
        crate::voice_log::install(&places.data_dir);
        dictation_adapters::set_tap_log(crate::voice_log::trace);
        let dev_mic = crate::dev_mic::folder(&places.data_dir);
        let data_dir = places.data_dir.clone();
        let logged: Mutex<HashSet<String>> = Mutex::new(HashSet::new());
        // Core Audio tells when an app starts to play or a device comes, so
        // the channel of a new video opens at once, not at the next poll.
        let audio = Arc::new(dictation_adapters::AudioChanges::new());
        let changed: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || audio.take());
        Ok(Self::new(Ports {
            recognizer,
            source: Box::new(move |channel| match &dev_mic {
                Some(dir) if *channel == crate::dev_mic::channel() => {
                    Box::new(crate::dev_mic::DevMic::new(dir.clone()))
                }
                _ => Box::new(CpalAudioSource::new(channel.clone())),
            }),
            channels: Box::new(move || {
                // The dev app can listen to a folder of files in place of every device.
                if crate::dev_mic::folder(&data_dir).is_some() {
                    // A test copy also hears what `live-audio` plays with `afplay`: a
                    // process with no bundle id, which is no app of the user.
                    let mut all = vec![crate::dev_mic::channel()];
                    all.extend(
                        available_channels(true)
                            .into_iter()
                            .map(|info| info.channel)
                            .filter(|c| matches!(c, Channel::App { bundle } if bundle.starts_with("pid:"))),
                    );
                    return all;
                }
                choose(
                    // A test copy also hears what `live-audio` plays with `afplay`.
                    &available_channels(crate::test_copy::is_test_copy()),
                    bluetooth_inputs.load(Ordering::Acquire),
                    &logged,
                )
            }),
            journal: Arc::new(journal),
            now_ms: Box::new(clock_ms),
            poll: POLL,
            changed: Some(changed),
            listener,
            watch: Watch {
                silent_after: Some(SILENT_AFTER),
                retry_after: RETRY_AFTER,
            },
            speaking,
            activity,
        }))
    }
}

/// Where the product keeps its files and finds its speech engine.
#[derive(Debug, Clone)]
pub struct Locations {
    /// The folder of this app in Application Support.
    pub data_dir: PathBuf,
    /// The speech worker executable.
    pub worker: PathBuf,
    /// The speech model, gzip.
    pub model: PathBuf,
    /// The voice activity model, gzip.
    pub vad: PathBuf,
}

impl Locations {
    /// The places inside the running app bundle, and the data folder of `app_id`.
    ///
    /// # Errors
    ///
    /// Gives an error if the executable or the home folder is unknown.
    pub fn bundle(app_id: &str) -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let macos = exe.parent().ok_or("the executable has no folder")?;
        let models = macos.join("../Resources/models");
        let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
        let data_dir = crate::test_copy::data_dir(app_id).unwrap_or_else(|| {
            PathBuf::from(home)
                .join("Library/Application Support")
                .join(app_id)
        });
        Ok(Self {
            data_dir,
            worker: macos.join("asr-worker"),
            model: models.join("en-ru-uk.tzf.gz"),
            vad: models.join("silero_vad.onnx.gz"),
        })
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn open(
    shared: &Arc<Shared>,
    channel: &Channel,
    session_id: &str,
    started_at_ms: i64,
) -> Result<Open, DictationError> {
    let ports = &shared.ports;
    let mut recognizer = (ports.recognizer)();
    let info = recognizer.info();
    let session = recognizer.start_session()?;
    let stats = Arc::new(Stats::new());
    let recorder = Arc::new(Mutex::new(Recorder {
        session,
        assembler: TurnAssembler::new(channel.clone()),
        journal: Arc::clone(&ports.journal),
        info: SessionInfo {
            session_id: session_id.to_owned(),
            started_at_ms,
            engine: format!("{} {}", info.engine, info.model),
        },
        listener: ports.listener.clone(),
        channel: channel.id(),
        stats: Arc::clone(&stats),
        audio_samples: 0,
        speaking: ports.speaking.clone(),
        echo: Vec::new(),
        activity: ports.activity.clone(),
        duplicates: Arc::clone(&shared.duplicates),
        origin_ms: None,
    }));
    let mut source = (ports.source)(channel);
    let sink_recorder = Arc::clone(&recorder);
    let sink_shared = Arc::clone(shared);
    let sink_stats = Arc::clone(&stats);
    log(&format!("open {}", channel.id()));
    source.start(Box::new(move |frames| {
        sink_stats.frame();
        sink_shared
            .peak
            .fetch_max(level(frames).to_bits(), Ordering::Relaxed);
        sink_recorder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(frames);
    }))?;
    Ok(Open {
        source,
        recorder,
        stats,
    })
}

fn remember(shared: &Shared, channel: &Channel, error: &DictationError) {
    let message = format!("{}: {error}", channel.id());
    log(&message);
    *shared
        .last_error
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(message);
}

/// Close each channel that the device stopped or that went quiet. It opens again after its pause.
fn close_sick(
    watch: &Watch,
    channels: &mut HashMap<Channel, Open>,
    retry: &mut HashMap<Channel, Instant>,
) {
    let sick: Vec<(Channel, String)> = channels
        .iter()
        .filter_map(|(channel, open)| {
            let why = if open.source.failed() {
                Some("the device stopped the stream".to_owned())
            } else {
                // A quiet app, such as a paused video, is no failure: only a
                // microphone must keep sending frames. A tap that fails says so.
                let silent_after = match channel {
                    Channel::App { .. } => None,
                    Channel::Input { .. } | Channel::SystemOutput => watch.silent_after,
                };
                open.stats.sick(silent_after)
            };
            why.map(|why| (channel.clone(), why))
        })
        .collect();
    for (channel, why) in sick {
        log(&format!("{} is sick: {why}", channel.id()));
        if let Some(open) = channels.remove(&channel) {
            open.close(&channel);
        }
        retry.insert(channel, Instant::now());
    }
}

/// The controller thread: open and close channels until `stopped`.
fn control(shared: &Arc<Shared>, stopped: &AtomicBool) {
    let started_at_ms = (shared.ports.now_ms)();
    let session_id = format!("{started_at_ms}-{}", std::process::id());
    let mut channels: HashMap<Channel, Open> = HashMap::new();
    // A channel with a denied permission is not tried again until it leaves the list and comes back.
    let mut failed: HashSet<Channel> = HashSet::new();
    // Any other channel that failed, or went quiet, waits for its turn.
    let mut retry: HashMap<Channel, Instant> = HashMap::new();
    let mut last_beat = Instant::now();
    // A music app is never recognized: the journal gets only the fact of listening.
    let mut music = MusicTracker::default();
    let info = SessionInfo {
        session_id: session_id.clone(),
        started_at_ms,
        engine: String::new(),
    };
    while !stopped.load(Ordering::Acquire) {
        let listed = (shared.ports.channels)();
        let spells = music.update(&listed, (shared.ports.now_ms)());
        record_music(&shared.ports, &info, &spells);
        let wanted: HashSet<Channel> = listed.into_iter().filter(|c| !is_music(c)).collect();
        failed.retain(|c| wanted.contains(c));
        retry.retain(|c, _| wanted.contains(c));
        let gone: Vec<Channel> = channels
            .keys()
            .filter(|c| !wanted.contains(*c))
            .cloned()
            .collect();
        for channel in gone {
            if let Some(open) = channels.remove(&channel) {
                open.close(&channel);
            }
        }
        close_sick(&shared.ports.watch, &mut channels, &mut retry);
        for channel in wanted {
            if channels.contains_key(&channel)
                || failed.contains(&channel)
                || retry.get(&channel).is_some_and(|at| Instant::now() < *at)
            {
                continue;
            }
            match open(shared, &channel, &session_id, started_at_ms) {
                Ok(opened) => {
                    retry.remove(&channel);
                    channels.insert(channel, opened);
                }
                Err(error) => {
                    remember(shared, &channel, &error);
                    if error == DictationError::PermissionDenied {
                        failed.insert(channel);
                    } else {
                        retry.insert(channel, Instant::now() + shared.ports.watch.retry_after);
                    }
                }
            }
        }
        if last_beat.elapsed() >= BEAT {
            last_beat = Instant::now();
            for (channel, open) in &channels {
                log(&format!("beat {}: {}", channel.id(), open.stats.summary()));
            }
        }
        let mut slept = Duration::ZERO;
        while slept < shared.ports.poll && !stopped.load(Ordering::Acquire) {
            thread::sleep(STOP_STEP);
            slept += STOP_STEP;
            release_held(shared, false);
            if shared
                .ports
                .changed
                .as_ref()
                .is_some_and(|changed| changed())
            {
                break;
            }
        }
    }
    for (channel, open) in channels {
        open.close(&channel);
    }
    release_held(shared, true);
    record_music(&shared.ports, &info, &music.finish((shared.ports.now_ms)()));
}

/// Decide the held microphone turns that the app channels have passed.
fn settle_held(duplicates: &Duplicates) {
    let settled = lock(duplicates).settle(clock_ms());
    for (emitter, turn) in settled.dropped {
        crate::voice_log::trace(&format!(
            "{} copy of an app dropped: {}",
            emitter.channel, turn.text
        ));
    }
    for (emitter, turn) in settled.passed {
        emitter.emit(&turn);
    }
    for (emitter, turn) in settled.capped {
        crate::voice_log::trace(&format!(
            "{} waited {} s for an app engine: {}",
            emitter.channel,
            dictation::CAP_MS / 1000,
            turn.text
        ));
        emitter.emit(&turn);
    }
}

/// Give the microphone turns that wait for an app channel, when the listening ends.
fn release_held(shared: &Shared, all: bool) {
    if all {
        let due = lock(&shared.duplicates).release_all();
        for (emitter, turn) in due {
            emitter.emit(&turn);
        }
    } else {
        // The cap of a turn that waits for an engine far behind.
        settle_held(&shared.duplicates);
    }
}

/// Lock `mutex`. A poisoned lock still holds good data.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Write the journal rows for the music that stopped.
fn record_music(ports: &Ports, session: &SessionInfo, spells: &[MusicSpell]) {
    for spell in spells {
        if let Some(event) = music_event(
            session,
            &spell.bundle,
            spell.started_at_ms,
            spell.ended_at_ms,
        ) && let Err(error) = ports.journal.append(event)
        {
            log(&error.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use dictation_contract::{AudioSink, EngineInfo, TranscriptEvent, Word};
    use transcript_journal_contract::Cursor;

    use super::*;

    /// A recognizer whose session commits a word for each batch of audio.
    struct Scripted;

    /// The count of pushes, and the samples heard so far.
    struct ScriptedSession(usize, usize);

    impl Recognizer for Scripted {
        fn info(&self) -> EngineInfo {
            EngineInfo {
                engine: "fake".to_owned(),
                model: "m".to_owned(),
                model_sha256: String::new(),
            }
        }

        fn start_session(&mut self) -> Result<Box<dyn RecognitionSession>, DictationError> {
            Ok(Box::new(ScriptedSession(0, 0)))
        }
    }

    impl RecognitionSession for ScriptedSession {
        fn push(&mut self, frames: &[f32]) -> Result<Vec<TranscriptEvent>, DictationError> {
            self.0 += 1;
            // The words sit in the audio that has just come, as a real engine places them.
            let start = f64::from(u32::try_from(self.1).unwrap_or(u32::MAX)) / 16_000.0;
            self.1 += frames.len();
            let word = Word {
                text: format!("word{}", self.0),
                start,
                end: start + 0.5,
            };
            // The engine sends the end of the sentence before its last words.
            Ok(vec![
                TranscriptEvent::EndOfTurn {
                    at: start + 0.6,
                    probability: 0.9,
                },
                TranscriptEvent::Commit { words: vec![word] },
            ])
        }

        fn finish(&mut self) -> Result<Vec<TranscriptEvent>, DictationError> {
            Ok(Vec::new())
        }
    }

    /// A source that plays a few batches at once when it starts.
    struct Burst(usize);

    impl AudioSource for Burst {
        fn start(&mut self, mut sink: AudioSink) -> Result<(), DictationError> {
            for _ in 0..self.0 {
                sink(&[0.5; 160]);
            }
            Ok(())
        }

        fn stop(&mut self) {}
    }

    struct Broken;

    impl AudioSource for Broken {
        fn start(&mut self, _sink: AudioSink) -> Result<(), DictationError> {
            Err(DictationError::PermissionDenied)
        }

        fn stop(&mut self) {}
    }

    /// No watchdog: the fake sources end by themselves, and a failure waits for ever.
    fn idle() -> Watch {
        Watch {
            silent_after: None,
            retry_after: Duration::from_secs(3600),
        }
    }

    fn mic(name: &str) -> Channel {
        Channel::Input {
            device: name.to_owned(),
        }
    }

    fn voice(channels: Vec<Channel>, journal: Arc<dyn Journal>, broken: &'static str) -> Voice {
        listening(channels, journal, broken, None)
    }

    fn listening(
        channels: Vec<Channel>,
        journal: Arc<dyn Journal>,
        broken: &'static str,
        listener: Option<Arc<dyn Listener>>,
    ) -> Voice {
        Voice::new(Ports {
            recognizer: Box::new(|| Box::new(Scripted)),
            source: Box::new(move |channel| {
                if channel.id().ends_with(broken) {
                    Box::new(Broken)
                } else {
                    Box::new(Burst(2))
                }
            }),
            channels: Box::new(move || channels.clone()),
            journal,
            now_ms: Box::new(|| 1_000_000),
            poll: Duration::from_millis(10),
            changed: None,
            listener,
            watch: idle(),
            speaking: None,
            activity: None,
        })
    }

    fn wait_for(
        journal: &dyn Journal,
        count: usize,
    ) -> Vec<transcript_journal_contract::Utterance> {
        for _ in 0..200 {
            let all = journal.read_since(Cursor(0), 100).unwrap();
            if all.len() >= count {
                return all;
            }
            thread::sleep(Duration::from_millis(10));
        }
        journal.read_since(Cursor(0), 100).unwrap()
    }

    fn recorder_for(
        channel: &str,
        journal: &Arc<dyn Journal>,
        duplicates: &Duplicates,
    ) -> Recorder {
        Recorder {
            session: Scripted.start_session().unwrap(),
            assembler: TurnAssembler::new(Channel::Input {
                device: "x".to_owned(),
            }),
            journal: Arc::clone(journal),
            info: SessionInfo {
                session_id: "s".to_owned(),
                started_at_ms: 0,
                engine: "fake".to_owned(),
            },
            listener: None,
            channel: channel.to_owned(),
            stats: Arc::new(Stats::new()),
            audio_samples: 0,
            speaking: None,
            echo: Vec::new(),
            activity: None,
            duplicates: Arc::clone(duplicates),
            origin_ms: None,
        }
    }

    fn turn_of(channel: &str, text: &str) -> dictation_contract::Turn {
        dictation_contract::Turn {
            channel: Channel::Input {
                device: channel.to_owned(),
            },
            text: text.to_owned(),
            language: None,
            started_at: 0.0,
            ended_at: 1.0,
        }
    }

    fn texts(journal: &Arc<dyn Journal>) -> Vec<String> {
        journal
            .read_since(Cursor(0), 100)
            .unwrap()
            .into_iter()
            .map(|u| u.text)
            .collect()
    }

    #[test]
    fn a_microphone_turn_that_repeats_the_app_turn_is_not_written() {
        let journal: Arc<dyn Journal> = Arc::new(SqliteJournal::open_in_memory().unwrap());
        let duplicates: Duplicates = Arc::new(Mutex::new(DuplicateFilter::new()));
        let app = recorder_for("output:com.google.Chrome", &journal, &duplicates);
        let mic = recorder_for("input:mic", &journal, &duplicates);
        app.emit(&turn_of(
            "a",
            "In my lab we study how memory works and why we forget",
        ));
        mic.emit(&turn_of(
            "m",
            "in my lap we study how memory works and we forget",
        ));
        mic.emit(&turn_of("m", "remind me to call the bank tomorrow morning"));
        release_held_for_test(&duplicates, true);
        let all = texts(&journal);
        assert!(all.iter().any(|t| t.starts_with("In my lab")), "{all:?}");
        assert!(!all.iter().any(|t| t.starts_with("in my lap")), "{all:?}");
        assert!(all.iter().any(|t| t.starts_with("remind me")), "{all:?}");
    }

    #[test]
    fn a_microphone_turn_that_comes_first_is_dropped_when_the_app_turn_follows() {
        let journal: Arc<dyn Journal> = Arc::new(SqliteJournal::open_in_memory().unwrap());
        let duplicates: Duplicates = Arc::new(Mutex::new(DuplicateFilter::new()));
        let app = recorder_for("output:com.google.Chrome", &journal, &duplicates);
        let mic = recorder_for("input:mic", &journal, &duplicates);
        lock(&duplicates).app_sound("output:com.google.Chrome", clock_ms());
        mic.emit(&turn_of("m", "in my lap we study how memory works"));
        assert!(texts(&journal).is_empty(), "the microphone turn waits");
        app.emit(&turn_of(
            "a",
            "In my lab we study how memory works and why we forget",
        ));
        release_held_for_test(&duplicates, true);
        assert_eq!(texts(&journal).len(), 1, "{:?}", texts(&journal));
    }

    fn release_held_for_test(duplicates: &Duplicates, _all: bool) {
        let due = lock(duplicates).release_all();
        for (emitter, turn) in due {
            emitter.emit(&turn);
        }
    }

    #[test]
    fn each_channel_writes_its_turns_to_the_journal() {
        let journal: Arc<dyn Journal> = Arc::new(SqliteJournal::open_in_memory().unwrap());
        let voice = voice(
            vec![
                mic("a"),
                Channel::App {
                    bundle: "com.google.Chrome".to_owned(),
                },
            ],
            Arc::clone(&journal),
            "never",
        );
        voice.start();
        voice.start();
        let all = wait_for(journal.as_ref(), 4);
        voice.shutdown();
        assert_eq!(
            all.len(),
            4,
            "two batches for each of two channels: {all:?}"
        );
        let channels: HashSet<&str> = all.iter().map(|u| u.channel.as_str()).collect();
        assert_eq!(
            channels,
            HashSet::from(["input:a", "output:com.google.Chrome"]),
            "both channels"
        );
        assert!(
            all.iter()
                .all(|u| u.engine == "fake m" && u.started_at_ms >= 1_000_000),
            "engine and time"
        );
        assert!(voice.take_level() > 0.4, "the level reaches the button");
        assert!(
            voice.take_level().abs() < f32::EPSILON,
            "reading takes the peak"
        );
    }

    /// Remembers each turn that it hears.
    #[derive(Default)]
    struct Heard(Mutex<Vec<(String, String)>>);

    impl Listener for Heard {
        fn partial(&self, _channel: &str, _text: &str, _now_ms: i64) {}

        fn turn(&self, channel: &str, text: &str, _now_ms: i64) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((channel.to_owned(), text.to_owned()));
        }
    }

    #[test]
    fn the_listener_hears_each_turn_with_its_channel() {
        let journal: Arc<dyn Journal> = Arc::new(SqliteJournal::open_in_memory().unwrap());
        let heard = Arc::new(Heard::default());
        let voice = listening(
            vec![mic("a")],
            Arc::clone(&journal),
            "none",
            Some(Arc::<Heard>::clone(&heard)),
        );
        voice.start();
        let all = wait_for(journal.as_ref(), 2);
        voice.shutdown();
        let turns = heard
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        assert_eq!(turns.len(), all.len(), "one call for each journal row");
        assert!(
            turns.iter().all(|(channel, _)| channel == "input:a"),
            "{turns:?}"
        );
    }

    #[test]
    fn music_is_recorded_as_a_fact_and_never_recognized() {
        let journal: Arc<dyn Journal> = Arc::new(SqliteJournal::open_in_memory().unwrap());
        let polls = Arc::new(AtomicUsize::new(0));
        let (listed, clock) = (Arc::clone(&polls), Arc::clone(&polls));
        let spotify = Channel::App {
            bundle: "com.spotify.client".to_owned(),
        };
        let voice = Voice::new(Ports {
            // A recognizer or a source for the music app would write speech rows.
            recognizer: Box::new(|| Box::new(Scripted)),
            source: Box::new(|_| Box::new(Burst(1))),
            channels: Box::new(move || {
                // Music plays for the first poll, then stops.
                if listed.fetch_add(1, Ordering::Relaxed) == 0 {
                    vec![spotify.clone()]
                } else {
                    Vec::new()
                }
            }),
            journal: Arc::clone(&journal),
            // Each reading of the clock is 20 minutes later.
            now_ms: Box::new(move || {
                i64::try_from(clock.load(Ordering::Relaxed)).unwrap_or(0) * 1_200_000
            }),
            poll: Duration::from_millis(10),
            changed: None,
            listener: None,
            watch: idle(),
            speaking: None,
            activity: None,
        });
        voice.start();
        let all = wait_for(journal.as_ref(), 1);
        voice.shutdown();
        assert_eq!(all.len(), 1, "one event and no speech: {all:?}");
        let event = all.first().unwrap();
        assert!(event.is_music(), "a music event");
        assert_eq!(event.channel, "output:com.spotify.client", "the app");
        assert!(
            event.ended_at_ms - event.started_at_ms >= 1_200_000,
            "the time of listening"
        );
    }

    #[test]
    fn a_channel_that_fails_does_not_stop_the_others() {
        let journal: Arc<dyn Journal> = Arc::new(SqliteJournal::open_in_memory().unwrap());
        let voice = voice(vec![mic("bad"), mic("good")], Arc::clone(&journal), "bad");
        voice.start();
        let all = wait_for(journal.as_ref(), 2);
        voice.shutdown();
        assert!(
            all.iter().all(|u| u.channel == "input:good"),
            "only the good channel: {all:?}"
        );
        assert!(!all.is_empty(), "the good channel works");
        assert!(
            voice.last_error().is_some_and(|e| e.contains("input:bad")),
            "the error is kept"
        );
    }

    #[test]
    fn a_device_that_appears_later_opens_its_own_channel() {
        let journal: Arc<dyn Journal> = Arc::new(SqliteJournal::open_in_memory().unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        let voice = Voice::new(Ports {
            recognizer: Box::new(|| Box::new(Scripted)),
            source: Box::new(|_| Box::new(Burst(1))),
            channels: Box::new(move || {
                if seen.fetch_add(1, Ordering::Relaxed) < 2 {
                    vec![mic("a")]
                } else {
                    vec![mic("b")]
                }
            }),
            journal: Arc::clone(&journal),
            now_ms: Box::new(|| 0),
            poll: Duration::from_millis(10),
            changed: None,
            listener: None,
            watch: idle(),
            speaking: None,
            activity: None,
        });
        voice.start();
        let all = wait_for(journal.as_ref(), 2);
        voice.shutdown();
        let channels: HashSet<&str> = all.iter().map(|u| u.channel.as_str()).collect();
        assert_eq!(
            channels,
            HashSet::from(["input:a", "input:b"]),
            "a closed, b opened: {all:?}"
        );
    }

    #[test]
    fn a_bluetooth_microphone_is_skipped_until_the_user_allows_it() {
        use dictation_contract::Transport;

        let info = |device: &str, transport| ChannelInfo {
            channel: Channel::Input {
                device: device.to_owned(),
            },
            transport,
        };
        let found = vec![
            info("coreaudio:08-65-18-8E-FE-B5:input", Transport::Bluetooth),
            info("coreaudio:BuiltInMicrophoneDevice", Transport::Other),
        ];
        let logged = Mutex::new(HashSet::new());
        let ids = |allowed| -> Vec<String> {
            choose(&found, allowed, &logged)
                .iter()
                .map(Channel::id)
                .collect()
        };
        assert_eq!(
            ids(false),
            vec!["input:coreaudio:BuiltInMicrophoneDevice"],
            "headset mic closed"
        );
        assert_eq!(ids(true).len(), 2, "open after the user allows it");
        assert_eq!(
            logged.lock().unwrap().len(),
            3,
            "each decision is logged once"
        );
    }
    /// Runs `ports` on one channel `a` and waits for `count` rows.
    fn run_one(
        source: SourceFactory,
        recognizer: Box<dyn Fn() -> Box<dyn Recognizer> + Send + Sync>,
        listener: Option<Arc<dyn Listener>>,
        watch: Watch,
        count: usize,
    ) -> Vec<transcript_journal_contract::Utterance> {
        let journal: Arc<dyn Journal> = Arc::new(SqliteJournal::open_in_memory().unwrap());
        let voice = Voice::new(Ports {
            recognizer,
            source,
            channels: Box::new(|| vec![mic("a")]),
            journal: Arc::clone(&journal),
            now_ms: Box::new(|| 0),
            poll: Duration::from_millis(10),
            changed: None,
            listener,
            watch,
            speaking: None,
            activity: None,
        });
        voice.start();
        let all = wait_for(journal.as_ref(), count);
        voice.shutdown();
        all
    }

    /// Gives one batch when it starts, then no more audio at all.
    struct Stalls;

    impl AudioSource for Stalls {
        fn start(&mut self, mut sink: AudioSink) -> Result<(), DictationError> {
            sink(&[0.5; 160]);
            Ok(())
        }

        fn stop(&mut self) {}
    }

    #[test]
    fn a_channel_that_goes_quiet_is_opened_again() {
        let starts = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&starts);
        let all = run_one(
            Box::new(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                Box::new(Stalls)
            }),
            Box::new(|| Box::new(Scripted)),
            None,
            Watch {
                silent_after: Some(Duration::from_millis(100)),
                retry_after: Duration::ZERO,
            },
            3,
        );
        assert!(all.len() >= 3, "each reopening commits again: {all:?}");
        assert!(starts.load(Ordering::SeqCst) >= 3, "the source reopened");
    }

    #[test]
    fn an_app_channel_that_goes_quiet_stays_open() {
        // A paused video is no failure: reopening it would rebuild the tap and
        // disturb the sound of the app.
        let starts = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&starts);
        let journal: Arc<dyn Journal> = Arc::new(SqliteJournal::open_in_memory().unwrap());
        let voice = Voice::new(Ports {
            recognizer: Box::new(|| Box::new(Scripted)),
            source: Box::new(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                Box::new(Stalls)
            }),
            channels: Box::new(|| {
                vec![Channel::App {
                    bundle: "com.google.Chrome".to_owned(),
                }]
            }),
            journal,
            now_ms: Box::new(|| 0),
            poll: Duration::from_millis(10),
            changed: None,
            listener: None,
            watch: Watch {
                silent_after: Some(Duration::from_millis(100)),
                retry_after: Duration::ZERO,
            },
            speaking: None,
            activity: None,
        });
        voice.start();
        thread::sleep(Duration::from_millis(600));
        voice.shutdown();
        assert_eq!(starts.load(Ordering::SeqCst), 1, "opened once");
    }

    /// Fails to start the first time, with an error that is not a denied permission.
    struct FlakySource(Arc<AtomicUsize>);

    impl AudioSource for FlakySource {
        fn start(&mut self, mut sink: AudioSink) -> Result<(), DictationError> {
            if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
                return Err(DictationError::Unavailable("device busy".to_owned()));
            }
            sink(&[0.5; 160]);
            Ok(())
        }

        fn stop(&mut self) {}
    }

    #[test]
    fn a_channel_that_failed_to_open_is_tried_again() {
        let tries = Arc::new(AtomicUsize::new(0));
        let shared = Arc::clone(&tries);
        let all = run_one(
            Box::new(move |_| Box::new(FlakySource(Arc::clone(&shared)))),
            Box::new(|| Box::new(Scripted)),
            None,
            Watch {
                silent_after: None,
                retry_after: Duration::from_millis(20),
            },
            1,
        );
        assert_eq!(all.len(), 1, "the second try works: {all:?}");
        assert_eq!(tries.load(Ordering::SeqCst), 2, "two tries");
    }

    #[test]
    fn a_denied_permission_is_not_tried_again() {
        let starts = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&starts);
        let all = run_one(
            Box::new(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                Box::new(Broken)
            }),
            Box::new(|| Box::new(Scripted)),
            None,
            Watch {
                silent_after: None,
                retry_after: Duration::ZERO,
            },
            1,
        );
        assert!(all.is_empty(), "nothing is heard");
        assert_eq!(starts.load(Ordering::SeqCst), 1, "one try");
    }

    /// A recognizer whose first session fails on its second push.
    struct Crashes(Arc<AtomicUsize>);

    struct CrashingSession(usize, bool);

    impl Recognizer for Crashes {
        fn info(&self) -> EngineInfo {
            Scripted.info()
        }

        fn start_session(&mut self) -> Result<Box<dyn RecognitionSession>, DictationError> {
            let first = self.0.fetch_add(1, Ordering::SeqCst) == 0;
            Ok(Box::new(CrashingSession(0, first)))
        }
    }

    impl RecognitionSession for CrashingSession {
        fn push(&mut self, frames: &[f32]) -> Result<Vec<TranscriptEvent>, DictationError> {
            self.0 += 1;
            if self.1 && self.0 == 2 {
                return Err(DictationError::Failed("the worker died".to_owned()));
            }
            ScriptedSession(self.0, 0).push(frames)
        }

        fn finish(&mut self) -> Result<Vec<TranscriptEvent>, DictationError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn a_dead_recognizer_session_is_replaced() {
        let sessions = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&sessions);
        let all = run_one(
            Box::new(|_| Box::new(Burst(2))),
            Box::new(move || Box::new(Crashes(Arc::clone(&counted)))),
            None,
            Watch {
                silent_after: None,
                retry_after: Duration::ZERO,
            },
            3,
        );
        assert!(all.len() >= 3, "turns keep coming after the crash: {all:?}");
        assert!(sessions.load(Ordering::SeqCst) >= 2, "a new session");
    }

    /// Takes a while to handle a turn, as a speaker does while it talks.
    struct Slow;

    impl Listener for Slow {
        fn partial(&self, _channel: &str, _text: &str, _now_ms: i64) {}

        fn turn(&self, _channel: &str, _text: &str, _now_ms: i64) {
            thread::sleep(Duration::from_millis(150));
        }
    }

    /// Plays batches with a pause between them, like speech with a pause.
    struct Paused;

    impl AudioSource for Paused {
        fn start(&mut self, mut sink: AudioSink) -> Result<(), DictationError> {
            for _ in 0..3 {
                sink(&[0.5; 160]);
                thread::sleep(Duration::from_millis(60));
            }
            Ok(())
        }

        fn stop(&mut self) {}
    }

    #[test]
    fn speech_after_a_slow_turn_is_still_written() {
        let all = run_one(
            Box::new(|_| Box::new(Paused)),
            Box::new(|| Box::new(Scripted)),
            Some(Arc::new(Slow)),
            idle(),
            3,
        );
        assert_eq!(all.len(), 3, "every batch commits: {all:?}");
    }

    /// Says the end of a sentence at once, and the last words never.
    struct EndsEarly(bool);

    impl RecognitionSession for EndsEarly {
        fn push(&mut self, _frames: &[f32]) -> Result<Vec<TranscriptEvent>, DictationError> {
            if self.0 {
                return Ok(Vec::new());
            }
            self.0 = true;
            Ok(vec![
                TranscriptEvent::Partial {
                    text: "Стоп".to_owned(),
                },
                TranscriptEvent::EndOfTurn {
                    at: 0.1,
                    probability: 0.9,
                },
            ])
        }

        fn finish(&mut self) -> Result<Vec<TranscriptEvent>, DictationError> {
            Ok(Vec::new())
        }
    }

    struct EndsEarlyEngine;

    impl Recognizer for EndsEarlyEngine {
        fn info(&self) -> EngineInfo {
            Scripted.info()
        }

        fn start_session(&mut self) -> Result<Box<dyn RecognitionSession>, DictationError> {
            Ok(Box::new(EndsEarly(false)))
        }
    }

    /// One short batch, then two seconds of silence.
    struct SpeechThenSilence;

    impl AudioSource for SpeechThenSilence {
        fn start(&mut self, mut sink: AudioSink) -> Result<(), DictationError> {
            sink(&[0.5; 160]);
            sink(&vec![0.0; 32_000]);
            Ok(())
        }

        fn stop(&mut self) {}
    }

    #[test]
    fn a_sentence_end_with_no_last_words_still_gives_its_turn_before_the_next_speech() {
        let all = run_one(
            Box::new(|_| Box::new(SpeechThenSilence)),
            Box::new(|| Box::new(EndsEarlyEngine)),
            None,
            idle(),
            1,
        );
        assert_eq!(
            all.iter().map(|u| u.text.as_str()).collect::<Vec<_>>(),
            ["Стоп"],
            "the turn does not wait for later speech"
        );
    }

    /// Gives audio at first, then the device pauses it and says so, as cpal does.
    struct Paused2(bool);

    impl AudioSource for Paused2 {
        fn start(&mut self, mut sink: AudioSink) -> Result<(), DictationError> {
            sink(&[0.5; 160]);
            self.0 = true;
            Ok(())
        }

        fn stop(&mut self) {}

        fn failed(&self) -> bool {
            self.0
        }
    }

    #[test]
    fn a_stream_that_the_device_stopped_is_opened_again() {
        let starts = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&starts);
        let all = run_one(
            Box::new(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                Box::new(Paused2(false))
            }),
            Box::new(|| Box::new(Scripted)),
            None,
            Watch {
                silent_after: None,
                retry_after: Duration::ZERO,
            },
            3,
        );
        assert!(all.len() >= 3, "each new stream commits: {all:?}");
        assert!(starts.load(Ordering::SeqCst) >= 3, "reopened");
    }

    /// A recognizer that needs a while for each push, as one on a busy Mac does.
    struct Sluggish;

    struct SluggishSession;

    impl Recognizer for Sluggish {
        fn info(&self) -> EngineInfo {
            Scripted.info()
        }

        fn start_session(&mut self) -> Result<Box<dyn RecognitionSession>, DictationError> {
            Ok(Box::new(SluggishSession))
        }
    }

    impl RecognitionSession for SluggishSession {
        fn push(&mut self, frames: &[f32]) -> Result<Vec<TranscriptEvent>, DictationError> {
            thread::sleep(Duration::from_millis(400));
            ScriptedSession(0, 0).push(frames)
        }

        fn finish(&mut self) -> Result<Vec<TranscriptEvent>, DictationError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn a_slow_recognizer_is_not_a_dead_microphone() {
        let starts = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&starts);
        let all = run_one(
            Box::new(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                Box::new(Burst(1))
            }),
            Box::new(|| Box::new(Sluggish)),
            None,
            Watch {
                silent_after: Some(Duration::from_millis(100)),
                retry_after: Duration::ZERO,
            },
            1,
        );
        assert_eq!(all.len(), 1, "the turn comes: {all:?}");
        assert_eq!(starts.load(Ordering::SeqCst), 1, "no reopening");
    }

    /// Gives `n` blocks of one second each.
    struct Seconds(usize);

    impl AudioSource for Seconds {
        fn start(&mut self, mut sink: AudioSink) -> Result<(), DictationError> {
            for _ in 0..self.0 {
                sink(&vec![0.1; 16_000]);
            }
            Ok(())
        }

        fn stop(&mut self) {}
    }

    /// Remembers the turns and the partials that it hears.
    #[derive(Default)]
    struct Everything {
        turns: Mutex<Vec<String>>,
        partials: Mutex<Vec<String>>,
    }

    impl Listener for Everything {
        fn partial(&self, _channel: &str, text: &str, _now_ms: i64) {
            self.partials.lock().unwrap().push(text.to_owned());
        }

        fn turn(&self, _channel: &str, text: &str, _now_ms: i64) {
            self.turns.lock().unwrap().push(text.to_owned());
        }
    }

    /// Runs the channels `a` (a microphone) with `speaking` as the state of our own speech.
    fn echo_run(
        blocks: usize,
        speaking: Arc<dyn Fn() -> bool + Send + Sync>,
        channel: Channel,
        ears: &Arc<Everything>,
    ) -> Vec<transcript_journal_contract::Utterance> {
        let journal: Arc<dyn Journal> = Arc::new(SqliteJournal::open_in_memory().unwrap());
        let listener: Arc<dyn Listener> = Arc::<Everything>::clone(ears);
        let voice = Voice::new(Ports {
            recognizer: Box::new(|| Box::new(Scripted)),
            source: Box::new(move |_| Box::new(Seconds(blocks))),
            channels: Box::new(move || vec![channel.clone()]),
            journal: Arc::clone(&journal),
            now_ms: Box::new(|| 0),
            poll: Duration::from_millis(10),
            changed: None,
            listener: Some(listener),
            watch: idle(),
            speaking: Some(speaking),
            activity: None,
        });
        voice.start();
        // The last turn of a session comes when it ends, so wait for the session to run.
        thread::sleep(Duration::from_millis(400));
        voice.shutdown();
        journal.read_since(Cursor(0), 100).unwrap()
    }

    #[test]
    fn our_own_speech_on_the_microphone_is_no_note_and_no_command() {
        let ears = Arc::new(Everything::default());
        let all = echo_run(3, Arc::new(|| true), mic("a"), &ears);
        assert!(all.is_empty(), "the journal holds no echo: {all:?}");
        assert!(
            ears.turns.lock().unwrap().is_empty(),
            "no command from echo"
        );
    }

    #[test]
    fn a_stop_during_our_own_speech_still_reaches_the_commands() {
        let ears = Arc::new(Everything::default());
        echo_run(3, Arc::new(|| true), mic("a"), &ears);
        assert!(
            ears.partials.lock().unwrap().iter().any(|t| t == "word1"),
            "the words of an echo turn go to the commands as partials, where a stop is heard"
        );
    }

    #[test]
    fn speech_after_ours_ends_is_written_again() {
        let ears = Arc::new(Everything::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        // Our speech plays during the first block only. The tail covers the second.
        let all = echo_run(
            4,
            Arc::new(move || counted.fetch_add(1, Ordering::SeqCst) == 0),
            mic("a"),
            &ears,
        );
        let texts: Vec<&str> = all.iter().map(|u| u.text.as_str()).collect();
        assert_eq!(texts, ["word3", "word4"], "the user is heard again");
    }

    #[test]
    fn an_app_channel_is_never_taken_for_echo() {
        let ears = Arc::new(Everything::default());
        let video = Channel::App {
            bundle: "com.google.Chrome".to_owned(),
        };
        let all = echo_run(2, Arc::new(|| true), video, &ears);
        assert_eq!(all.len(), 2, "a video keeps its rows: {all:?}");
    }
}
