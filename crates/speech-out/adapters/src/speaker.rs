//! The speaker: it runs the speech worker and plays what the worker makes.
//!
//! One supervisor thread owns all the state, so the methods of the
//! [`Speaker`] only send it a message and return at once. The worker starts
//! at the first speech and stops after it has been idle for a while, because
//! the voices take a few hundred megabytes of memory.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::io::{BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use speech_out::{language_base, voice_for};
use speech_out_contract::{Speaker, SpeechError, SpeechEvent, SpeechHandler};

use crate::catalog::VoiceSource;
use crate::framing::{
    Reply, Request, VoiceFiles, read_reply, write_load_from_files, write_request,
};
use crate::playback::{Command as Play, Playback};

/// How long the worker stays after the last speech.
const IDLE: Duration = Duration::from_secs(60);

/// Tells when a voice that was asked to load is ready (`true`) or failed.
pub type Done = Box<dyn FnOnce(bool) + Send>;

/// How ready a voice is to speak.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarmState {
    /// The worker has not loaded the voice: the first speech waits for it.
    Cold,
    /// The worker loads the voice now.
    Warming,
    /// The worker holds the voice: a speech starts at once.
    Ready,
}

/// The voices that the worker holds or loads, as `(language, voice)`. The
/// supervisor writes it and any thread reads it, so a menu can show it.
#[derive(Debug, Default)]
struct Book {
    ready: HashSet<(String, String)>,
    loading: HashSet<(String, String)>,
}

type SharedBook = Arc<Mutex<Book>>;

fn book_of(book: &SharedBook) -> std::sync::MutexGuard<'_, Book> {
    book.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the speaker needs to start.
#[derive(Clone, Debug)]
pub struct SpeakerConfig {
    /// The speech worker executable.
    pub worker: PathBuf,
    /// The ONNX Runtime library, which the worker loads.
    pub runtime: PathBuf,
    /// The voices, in the order of choice.
    pub voices: Vec<VoiceSource>,
    /// More arguments for the worker, after the runtime. They name its engine.
    pub args: Vec<OsString>,
}

/// Gives events to the handler of one speech, until it closes.
pub(crate) struct Gate {
    handler: Mutex<Option<SpeechHandler>>,
}

impl Gate {
    pub(crate) fn new(handler: SpeechHandler) -> Self {
        Self {
            handler: Mutex::new(Some(handler)),
        }
    }

    pub(crate) fn emit(&self, event: SpeechEvent) {
        if let Some(handler) = self
            .handler
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            handler(event);
        }
    }

    /// No call to the handler starts after this returns, and none runs.
    pub(crate) fn close(&self) {
        drop(
            self.handler
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
    }
}

enum Message {
    Speak {
        id: u64,
        language: String,
        voice: String,
        text: String,
        gate: Arc<Gate>,
    },
    /// Start the worker and load the voice, so the next speech starts at once.
    Warm {
        language: String,
        voice: String,
        done: Option<Done>,
    },
    Stop,
    /// A reply of the worker with the number of the worker that wrote it.
    Reply(u64, Reply),
    /// The worker closed its output.
    WorkerGone(u64),
    /// The playback of a speech is over.
    Played(u64),
    Shutdown,
}

struct Worker {
    number: u64,
    /// The voice that the worker holds for each language, asked or loaded.
    loaded: HashMap<String, String>,
    /// The worker said it started: it sends `Ready` once, then once for each load.
    started: bool,
    /// The loads that the worker did not confirm yet, oldest first.
    loads: VecDeque<Load>,
    child: Child,
    stdin: ChildStdin,
    reader: Option<JoinHandle<()>>,
}

impl Worker {
    fn stop(mut self) {
        // Closing the pipe ends the worker; a kill covers a worker that hangs.
        drop(self.stdin);
        drop(self.child.kill());
        drop(self.child.wait());
        if let Some(reader) = self.reader.take() {
            drop(reader.join());
        }
    }
}

struct Load {
    language: String,
    voice: String,
    done: Vec<Done>,
}

struct Current {
    id: u64,
    gate: Arc<Gate>,
    playback: Option<Playback>,
}

struct Supervisor {
    config: SpeakerConfig,
    inbox: mpsc::Sender<Message>,
    book: SharedBook,
    worker: Option<Worker>,
    workers: u64,
    current: Option<Current>,
    last_used: Instant,
}

impl Supervisor {
    fn spawn_worker(&mut self) -> Result<(), SpeechError> {
        let fail = |e: &dyn std::fmt::Display| SpeechError::Failed(e.to_string());
        let mut child = Command::new(&self.config.worker)
            .arg(&self.config.runtime)
            .args(&self.config.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| fail(&e))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            drop(child.kill());
            return Err(SpeechError::Failed("the worker has no pipes".to_owned()));
        };
        self.workers += 1;
        let number = self.workers;
        let inbox = self.inbox.clone();
        let reader = thread::Builder::new()
            .name("speech-worker-replies".to_owned())
            .spawn(move || {
                let mut stdout = BufReader::new(stdout);
                while let Ok(reply) = read_reply(&mut stdout) {
                    if inbox.send(Message::Reply(number, reply)).is_err() {
                        return;
                    }
                }
                // The supervisor may be gone already.
                let sent: Result<(), _> = inbox.send(Message::WorkerGone(number));
                drop(sent);
            })
            .map_err(|e| fail(&e))?;
        self.worker = Some(Worker {
            number,
            loaded: HashMap::new(),
            started: false,
            loads: VecDeque::new(),
            child,
            stdin,
            reader: Some(reader),
        });
        Ok(())
    }

    fn send_request(&mut self, request: &Request) -> Result<(), SpeechError> {
        let worker = self
            .worker
            .as_mut()
            .ok_or_else(|| SpeechError::Failed("no worker".to_owned()))?;
        write_request(&mut worker.stdin, request)
            .and_then(|()| worker.stdin.flush())
            .map_err(|e| SpeechError::Failed(e.to_string()))
    }

    /// Send the voice for `language` to the worker, once. A voice that no
    /// speech needs stays out of the memory of the worker. The files go in
    /// pieces from the disk, so the app never holds them.
    fn ensure_voice(&mut self, language: &str, voice: &str) -> Result<(), SpeechError> {
        let loaded = self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.loaded.get(language).is_some_and(|v| v == voice));
        if loaded {
            return Ok(());
        }
        let source = self
            .config
            .voices
            .iter()
            .find(|source| source.voice.language == language)
            .ok_or(SpeechError::NotAvailable)?;
        let worker = self
            .worker
            .as_mut()
            .ok_or_else(|| SpeechError::Failed("no worker".to_owned()))?;
        if source.by_path {
            let folder = source.config.parent().unwrap_or(&source.config);
            write_request(
                &mut worker.stdin,
                &Request::Load(VoiceFiles {
                    language: language.to_owned(),
                    config: folder.to_string_lossy().into_owned().into_bytes(),
                    model: Vec::new(),
                    voice: voice.to_owned(),
                    extra: Vec::new(),
                }),
            )
        } else {
            write_load_from_files(
                &mut worker.stdin,
                language,
                voice,
                &source.config,
                &source.model,
                &source.extra,
            )
        }
        .and_then(|()| worker.stdin.flush())
        .map_err(|e| SpeechError::Failed(e.to_string()))?;
        worker.loaded.insert(language.to_owned(), voice.to_owned());
        worker.loads.push_back(Load {
            language: language.to_owned(),
            voice: voice.to_owned(),
            done: Vec::new(),
        });
        book_of(&self.book)
            .loading
            .insert((language.to_owned(), voice.to_owned()));
        Ok(())
    }

    fn cancel(&mut self) {
        if self.current.take().is_some() {
            // A dead worker has nothing to cancel.
            let sent: Result<(), SpeechError> = self.send_request(&Request::Cancel);
            drop(sent);
        }
    }

    fn fail_current(&mut self, reason: &str) {
        if let Some(current) = self.current.take() {
            current.gate.emit(SpeechEvent::Failed(reason.to_owned()));
            current.gate.close();
        }
    }

    /// Load `voice` for `language` and tell `done` when the worker holds it. A
    /// failure is not told to the user: the next speech tries again and says why.
    fn warm(&mut self, language: &str, voice: &str, done: Option<Done>) {
        let key = (language.to_owned(), voice.to_owned());
        if self.current.is_some() {
            // A speech runs: do not load now. The caller marked the voice as
            // loading, so take the mark back unless a load is on its way.
            let on_its_way = self.worker.as_ref().is_some_and(|w| {
                w.loads
                    .iter()
                    .any(|l| l.language == language && l.voice == voice)
            });
            let ready = book_of(&self.book).ready.contains(&key);
            if !on_its_way {
                book_of(&self.book).loading.remove(&key);
            }
            if let Some(done) = done {
                done(ready);
            }
            return;
        }
        self.last_used = Instant::now();
        let started = if self.worker.is_none() {
            self.spawn_worker()
        } else {
            Ok(())
        };
        if started
            .and_then(|()| self.ensure_voice(language, voice))
            .is_err()
        {
            // This tells the callbacks of the loads that were on their way.
            self.drop_worker();
            if let Some(done) = done {
                done(false);
            }
            return;
        }
        let Some(done) = done else { return };
        let waiting = self.worker.as_mut().and_then(|w| {
            w.loads
                .iter_mut()
                .rfind(|l| l.language == language && l.voice == voice)
        });
        match waiting {
            Some(load) => load.done.push(done),
            None => done(true),
        }
    }

    fn speak(&mut self, id: u64, language: &str, voice: &str, text: &str, gate: &Arc<Gate>) {
        self.cancel();
        self.last_used = Instant::now();
        let started = if self.worker.is_none() {
            self.spawn_worker()
        } else {
            Ok(())
        };
        if let Err(error) = started.and_then(|()| self.ensure_voice(language, voice)) {
            gate.emit(SpeechEvent::Failed(error.to_string()));
            return;
        }
        let inbox = self.inbox.clone();
        let events = Arc::clone(gate);
        let playback = Playback::start(
            move |event| events.emit(event),
            move || {
                // The supervisor may be gone already.
                let sent: Result<(), _> = inbox.send(Message::Played(id));
                drop(sent);
            },
        );
        match playback {
            Ok(playback) => {
                self.current = Some(Current {
                    id,
                    gate: Arc::clone(gate),
                    playback: Some(playback),
                });
                let request = Request::Speak {
                    id,
                    language: language.to_owned(),
                    text: text.to_owned(),
                };
                if let Err(error) = self.send_request(&request) {
                    self.fail_current(&error.to_string());
                    self.drop_worker();
                }
            }
            Err(error) => gate.emit(SpeechEvent::Failed(error.to_string())),
        }
    }

    fn reply(&mut self, number: u64, reply: Reply) {
        if self.worker.as_ref().is_none_or(|w| w.number != number) {
            return;
        }
        match reply {
            Reply::Ready => self.confirm_load(),
            Reply::Failed(reason) => {
                self.fail_current(&reason);
                // A worker that failed to load has no voices, so it is no use.
                self.drop_worker();
            }
            Reply::Sentence { id, index, count } => self.play(
                id,
                Play::Sentence {
                    index: usize::try_from(index).unwrap_or(usize::MAX),
                    count: usize::try_from(count).unwrap_or(usize::MAX),
                },
            ),
            Reply::Audio { id, rate, samples } => self.play(id, Play::Audio { rate, samples }),
            Reply::Done { id } => {
                self.last_used = Instant::now();
                self.play(id, Play::End);
            }
        }
    }

    fn play(&self, id: u64, command: Play) {
        if let Some(current) = self.current.as_ref().filter(|c| c.id == id)
            && let Some(playback) = current.playback.as_ref()
        {
            playback.send(command);
        }
    }

    /// The worker sent `Ready`: it started, or it finished the oldest load.
    fn confirm_load(&mut self) {
        let Some(worker) = self.worker.as_mut() else {
            return;
        };
        if !worker.started {
            worker.started = true;
            return;
        }
        let Some(load) = worker.loads.pop_front() else {
            return;
        };
        {
            let mut book = book_of(&self.book);
            let key = (load.language, load.voice);
            book.loading.remove(&key);
            // A language holds one voice: the new one replaced the old one.
            book.ready.retain(|(language, _)| *language != key.0);
            book.ready.insert(key)
        };
        for done in load.done {
            done(true);
        }
    }

    fn drop_worker(&mut self) {
        if let Some(mut worker) = self.worker.take() {
            let loads = std::mem::take(&mut worker.loads);
            worker.stop();
            {
                let mut book = book_of(&self.book);
                book.ready.clear();
                book.loading.clear();
            };
            for done in loads.into_iter().flat_map(|load| load.done) {
                done(false);
            }
        }
    }

    fn handle(&mut self, message: Message) -> bool {
        match message {
            Message::Speak {
                id,
                language,
                voice,
                text,
                gate,
            } => self.speak(id, &language, &voice, &text, &gate),
            Message::Warm {
                language,
                voice,
                done,
            } => self.warm(&language, &voice, done),
            Message::Stop => self.cancel(),
            Message::Reply(number, reply) => self.reply(number, reply),
            Message::WorkerGone(number) => {
                if self.worker.as_ref().is_some_and(|w| w.number == number) {
                    self.fail_current("the speech worker stopped");
                    self.drop_worker();
                }
            }
            Message::Played(id) => {
                if self.current.as_ref().is_some_and(|c| c.id == id) {
                    self.current = None;
                    self.last_used = Instant::now();
                }
            }
            Message::Shutdown => return false,
        }
        true
    }
}

fn supervise(
    config: SpeakerConfig,
    inbox: mpsc::Sender<Message>,
    messages: &mpsc::Receiver<Message>,
    book: SharedBook,
) {
    let mut supervisor = Supervisor {
        config,
        inbox,
        book,
        worker: None,
        workers: 0,
        current: None,
        last_used: Instant::now(),
    };
    loop {
        match messages.recv_timeout(Duration::from_secs(5)) {
            Ok(message) => {
                if !supervisor.handle(message) {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if supervisor.current.is_none() && supervisor.last_used.elapsed() > IDLE {
                    supervisor.drop_worker();
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    supervisor.current = None;
    supervisor.drop_worker();
}

/// A [`Speaker`] that runs the speech worker as a process and plays through
/// the default sound output.
pub struct ProcessSpeaker {
    voices: Vec<speech_out::Voice>,
    book: SharedBook,
    inbox: mpsc::Sender<Message>,
    next_id: AtomicU64,
    /// The gate of the speech that runs, so `stop` can close it at once.
    gate: Mutex<Option<Arc<Gate>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for ProcessSpeaker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProcessSpeaker")
    }
}

impl ProcessSpeaker {
    /// A speaker for `config`. Nothing runs until the first speech.
    ///
    /// # Errors
    ///
    /// Returns a text if the supervisor thread cannot start.
    pub fn new(config: SpeakerConfig) -> Result<Self, String> {
        let voices = config.voices.iter().map(|v| v.voice.clone()).collect();
        let (inbox, messages) = mpsc::channel();
        let own = inbox.clone();
        let book = SharedBook::default();
        let shared = Arc::clone(&book);
        let thread = thread::Builder::new()
            .name("speech-supervisor".to_owned())
            .spawn(move || supervise(config, own, &messages, shared))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            voices,
            book,
            inbox,
            next_id: AtomicU64::new(1),
            gate: Mutex::new(None),
            thread: Mutex::new(Some(thread)),
        })
    }

    fn close_gate(&self) {
        let gate = self
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(gate) = gate {
            gate.close();
        }
    }
    /// Read `text` with the voice `voice` of the model, such as a speaker. An
    /// empty `voice` is the only voice of the model.
    ///
    /// # Errors
    ///
    /// Returns [`SpeechError::NotAvailable`] if no voice speaks `language`.
    pub fn speak_as(
        &self,
        voice: &str,
        text: &str,
        language: &str,
        events: SpeechHandler,
    ) -> Result<(), SpeechError> {
        let wanted = language_base(language);
        if voice_for(&self.voices, &wanted).is_none() {
            return Err(SpeechError::NotAvailable);
        }
        self.close_gate();
        let gate = Arc::new(Gate::new(events));
        *self.gate.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&gate));
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.inbox
            .send(Message::Speak {
                id,
                language: wanted,
                voice: voice.to_owned(),
                text: text.to_owned(),
                gate,
            })
            .map_err(|_e| SpeechError::Failed("the speaker is closed".to_owned()))
    }

    /// Start the worker and load `voice` for `language` now, without a speech.
    /// The worker still ends after the idle time.
    pub fn warm(&self, voice: &str, language: &str) {
        self.warm_then(voice, language, None);
    }

    /// As [`Self::warm`], and `done` runs when the worker holds the voice
    /// (`true`), or when it cannot load it (`false`). It runs on another thread.
    pub fn warm_then(&self, voice: &str, language: &str, done: Option<Done>) {
        let wanted = language_base(language);
        if voice_for(&self.voices, &wanted).is_none() {
            if let Some(done) = done {
                done(false);
            }
            return;
        }
        let key = (wanted.clone(), voice.to_owned());
        {
            let mut book = book_of(&self.book);
            if book.ready.contains(&key) {
                drop(book);
                if let Some(done) = done {
                    done(true);
                }
                return;
            }
            // The menu shows the voice as loading from now on, not from the
            // moment the supervisor thread reads the message.
            book.loading.insert(key)
        };
        // A closed inbox means the speaker is gone, and there is nothing to warm.
        let sent: Result<(), _> = self.inbox.send(Message::Warm {
            language: wanted,
            voice: voice.to_owned(),
            done,
        });
        drop(sent);
    }

    /// How ready `voice` is for `language`.
    #[must_use]
    pub fn warm_state(&self, voice: &str, language: &str) -> WarmState {
        let key = (language_base(language), voice.to_owned());
        let book = book_of(&self.book);
        if book.ready.contains(&key) {
            WarmState::Ready
        } else if book.loading.contains(&key) {
            WarmState::Warming
        } else {
            WarmState::Cold
        }
    }
}

impl Speaker for ProcessSpeaker {
    fn speak(&self, text: &str, language: &str, events: SpeechHandler) -> Result<(), SpeechError> {
        self.speak_as("", text, language, events)
    }

    fn stop(&self) {
        self.close_gate();
        // A closed inbox means the speaker is gone, and nothing plays.
        let sent: Result<(), _> = self.inbox.send(Message::Stop);
        drop(sent);
    }
}

impl Drop for ProcessSpeaker {
    fn drop(&mut self) {
        self.close_gate();
        let sent: Result<(), _> = self.inbox.send(Message::Shutdown);
        drop(sent);
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(thread) = thread {
            // A panic in the supervisor is its own end.
            drop(thread.join());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_with_no_voice_is_not_available() {
        let speaker = ProcessSpeaker::new(SpeakerConfig {
            worker: PathBuf::from("/nonexistent"),
            runtime: PathBuf::from("/nonexistent"),
            voices: Vec::new(),
            args: Vec::new(),
        })
        .unwrap();
        let result = speaker.speak("Привет.", "ru", Box::new(|_| {}));
        assert_eq!(result, Err(SpeechError::NotAvailable));
    }
}
