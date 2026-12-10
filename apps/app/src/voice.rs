//! Voice input: one click listens to every channel, the next click stops.
//!
//! [`Voice`] runs a controller thread while the user listens. For each
//! channel (an input device or the system output) the thread opens a
//! recognizer session and an audio source. The recognizer events become
//! turns, and each turn goes to the journal. The thread also polls the
//! list of channels, so a device that the user plugs in or removes opens or
//! closes its own channel and the others keep running.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use dictation::{MusicSpell, MusicTracker, TurnAssembler, is_music, level, wanted};
use dictation_adapters::{CpalAudioSource, ProcessRecognizer, available_channels};
use dictation_contract::{
    AudioSource, Channel, ChannelInfo, DictationError, EngineInfo, RecognitionSession, Recognizer,
};
use transcript_journal::{SessionInfo, music_event, record};
use transcript_journal_adapters::SqliteJournal;
use transcript_journal_contract::Journal;
use voice_commands_contract::Listener;

/// How often the product reads the list of channels.
const POLL: Duration = Duration::from_secs(2);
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
    /// How often to read the list of channels.
    pub poll: Duration,
    /// Hears the words as they come. The voice commands use it.
    pub listener: Option<Arc<dyn Listener>>,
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

fn log(message: &str) {
    // Nothing more can be done if stderr is closed.
    let _ignored: std::io::Result<()> = writeln!(std::io::stderr(), "voice: {message}");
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
            if let (Some(listener), dictation_contract::TranscriptEvent::Partial { text }) =
                (&self.listener, &event)
            {
                listener.partial(&self.channel, text, clock_ms());
            }
            turns.extend(self.assembler.push(event));
        }
        turns.extend(self.assembler.tick(seconds));
        if last {
            turns.extend(self.assembler.finish());
        }
        for turn in turns {
            if let Some(listener) = &self.listener {
                listener.turn(&self.channel, &turn.text, clock_ms());
            }
            if let Some(utterance) = record(&self.info, &turn)
                && let Err(error) = self.journal.append(utterance)
            {
                log(&error.to_string());
            }
        }
    }

    fn push(&mut self, frames: &[f32]) {
        match self.session.push(frames) {
            Ok(events) => {
                // A block is far below 2^53 samples, so the conversion is exact.
                let seconds = f64::from(u32::try_from(frames.len()).unwrap_or(u32::MAX))
                    / f64::from(dictation_contract::SAMPLE_RATE_HZ);
                self.handle(events, false, seconds);
            }
            Err(error) => log(&error.to_string()),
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
    }
}

/// One open channel.
struct Open {
    source: Box<dyn AudioSource>,
    recorder: Arc<Mutex<Recorder>>,
}

impl Open {
    fn close(mut self) {
        self.source.stop();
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
            Ok(thread) => *running = Some(Running { stop, thread }),
            Err(error) => log(&error.to_string()),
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
            stop.store(true, Ordering::Release);
            *self
                .finishing
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(thread);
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
    /// `listener` hears the words of each channel as they come.
    pub fn product(
        places: &Locations,
        bluetooth_inputs: Arc<AtomicBool>,
        listener: Option<Arc<dyn Listener>>,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(&places.data_dir)
            .map_err(|e| format!("{}: {e}", places.data_dir.display()))?;
        let journal = SqliteJournal::open(places.data_dir.join("transcripts.sqlite"))
            .map_err(|e| e.to_string())?;
        let places = places.clone();
        let logged: Mutex<HashSet<String>> = Mutex::new(HashSet::new());
        Ok(Self::new(Ports {
            recognizer: Box::new(move || {
                let info = EngineInfo {
                    engine: "tinyasr".to_owned(),
                    model: "en-ru-uk".to_owned(),
                    model_sha256: String::new(),
                };
                Box::new(ProcessRecognizer::new(
                    places.worker.clone(),
                    places.model.clone(),
                    places.vad.clone(),
                    info,
                ))
            }),
            source: Box::new(|channel| Box::new(CpalAudioSource::new(channel.clone()))),
            channels: Box::new(move || {
                choose(
                    &available_channels(),
                    bluetooth_inputs.load(Ordering::Acquire),
                    &logged,
                )
            }),
            journal: Arc::new(journal),
            now_ms: Box::new(clock_ms),
            poll: POLL,
            listener,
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
        Ok(Self {
            data_dir: PathBuf::from(home)
                .join("Library/Application Support")
                .join(app_id),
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
    }));
    let mut source = (ports.source)(channel);
    let sink_recorder = Arc::clone(&recorder);
    let sink_shared = Arc::clone(shared);
    source.start(Box::new(move |frames| {
        sink_shared
            .peak
            .fetch_max(level(frames).to_bits(), Ordering::Relaxed);
        sink_recorder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(frames);
    }))?;
    Ok(Open { source, recorder })
}

fn remember(shared: &Shared, channel: &Channel, error: &DictationError) {
    let message = format!("{}: {error}", channel.id());
    log(&message);
    *shared
        .last_error
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(message);
}

/// The controller thread: open and close channels until `stopped`.
fn control(shared: &Arc<Shared>, stopped: &AtomicBool) {
    let started_at_ms = (shared.ports.now_ms)();
    let session_id = format!("{started_at_ms}-{}", std::process::id());
    let mut channels: HashMap<Channel, Open> = HashMap::new();
    // A channel that failed to open is not tried again until it leaves the list and comes back.
    let mut failed: HashSet<Channel> = HashSet::new();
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
        let gone: Vec<Channel> = channels
            .keys()
            .filter(|c| !wanted.contains(*c))
            .cloned()
            .collect();
        for channel in gone {
            if let Some(open) = channels.remove(&channel) {
                open.close();
            }
        }
        for channel in wanted {
            if channels.contains_key(&channel) || failed.contains(&channel) {
                continue;
            }
            match open(shared, &channel, &session_id, started_at_ms) {
                Ok(opened) => {
                    channels.insert(channel, opened);
                }
                Err(error) => {
                    remember(shared, &channel, &error);
                    failed.insert(channel);
                }
            }
        }
        let mut slept = Duration::ZERO;
        while slept < shared.ports.poll && !stopped.load(Ordering::Acquire) {
            thread::sleep(STOP_STEP);
            slept += STOP_STEP;
        }
    }
    for (_, open) in channels {
        open.close();
    }
    record_music(&shared.ports, &info, &music.finish((shared.ports.now_ms)()));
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

    use dictation_contract::{AudioSink, TranscriptEvent, Word};
    use transcript_journal_contract::Cursor;

    use super::*;

    /// A recognizer whose session commits a word for each batch of audio.
    struct Scripted;

    struct ScriptedSession(usize);

    impl Recognizer for Scripted {
        fn info(&self) -> EngineInfo {
            EngineInfo {
                engine: "fake".to_owned(),
                model: "m".to_owned(),
                model_sha256: String::new(),
            }
        }

        fn start_session(&mut self) -> Result<Box<dyn RecognitionSession>, DictationError> {
            Ok(Box::new(ScriptedSession(0)))
        }
    }

    impl RecognitionSession for ScriptedSession {
        fn push(&mut self, _frames: &[f32]) -> Result<Vec<TranscriptEvent>, DictationError> {
            self.0 += 1;
            let word = Word {
                text: format!("word{}", self.0),
                start: 0.0,
                end: 0.5,
            };
            Ok(vec![
                TranscriptEvent::Commit { words: vec![word] },
                TranscriptEvent::EndOfTurn {
                    at: 0.6,
                    probability: 0.9,
                },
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
            listener,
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
            listener: None,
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
            listener: None,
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
}
