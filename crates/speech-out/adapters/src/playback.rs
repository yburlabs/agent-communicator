//! Plays speech through the default sound output.
//!
//! One thread owns the output stream (a `cpal` stream cannot move between
//! threads). It takes the sound of each sentence, resamples it to the rate of
//! the device and tells when each sentence starts to play.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use rtrb::RingBuffer;
use speech_out_contract::{SpeechError, SpeechEvent};

use crate::resample::Resampler;

/// How much sound the buffer of the device holds, in seconds.
const BUFFER_SECONDS: u32 = 10;
/// How long the playback thread waits for a command before it checks the buffer.
const TICK: Duration = Duration::from_millis(5);

/// What the speaker tells the playback.
#[derive(Debug)]
pub(crate) enum Command {
    /// The sentence `index` of `count` starts with the next sound.
    Sentence { index: usize, count: usize },
    /// Mono sound at `rate` samples for each second.
    Audio { rate: u32, samples: Vec<f32> },
    /// No more sound comes. The playback ends when it has played all.
    End,
}

/// A playing speech. Dropping it stops the sound at once.
#[derive(Debug)]
pub(crate) struct Playback {
    commands: mpsc::Sender<Command>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Playback {
    /// Open the sound output. `events` gets the events of the speech from the
    /// playback thread. `ended` runs once, when the playback is over.
    pub(crate) fn start(
        events: impl Fn(SpeechEvent) + Send + 'static,
        ended: impl FnOnce() + Send + 'static,
    ) -> Result<Self, SpeechError> {
        let (commands, incoming) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("speech-playback".to_owned())
            .spawn(move || {
                run(&events, &incoming, &stopped, &ready_tx);
                ended();
            })
            .map_err(|e| SpeechError::Failed(e.to_string()))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                commands,
                stop,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                // The thread ends by itself after it reported the error.
                drop(thread.join());
                Err(error)
            }
            Err(_) => Err(SpeechError::Failed("the playback thread ended".to_owned())),
        }
    }

    /// A handle that sends commands from another thread. It is ignored after the playback ended.
    pub(crate) fn sender(&self) -> mpsc::Sender<Command> {
        self.commands.clone()
    }

    /// Give the playback a command. It is ignored after the playback ended.
    pub(crate) fn send(&self, command: Command) {
        // A closed channel means the playback is over, so nothing is lost.
        let sent: Result<(), mpsc::SendError<Command>> = self.commands.send(command);
        drop(sent);
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            // A panic in the thread is its own end.
            drop(thread.join());
        }
    }
}

struct Output {
    stream: cpal::Stream,
    producer: rtrb::Producer<f32>,
    rate: u32,
    /// Frames that the device took from the buffer.
    played: Arc<AtomicU64>,
    failed: Arc<AtomicBool>,
}

fn open_output() -> Result<Output, SpeechError> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or(SpeechError::NotAvailable)?;
    let supported = device
        .default_output_config()
        .map_err(|e| SpeechError::Failed(e.to_string()))?;
    if supported.sample_format() != SampleFormat::F32 {
        return Err(SpeechError::Failed(format!(
            "sample format {}",
            supported.sample_format()
        )));
    }
    let config: StreamConfig = supported.into();
    let rate = config.sample_rate;
    let channels = usize::from(config.channels).max(1);
    let capacity = usize::try_from(rate.saturating_mul(BUFFER_SECONDS))
        .map_err(|e| SpeechError::Failed(e.to_string()))?;
    let (producer, mut consumer) = RingBuffer::<f32>::new(capacity);
    let played = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&played);
    let failed = Arc::new(AtomicBool::new(false));
    let broken = Arc::clone(&failed);
    let stream = device
        .build_output_stream(
            config,
            move |data: &mut [f32], _| {
                let mut frames = 0_u64;
                for frame in data.chunks_mut(channels) {
                    let sample = consumer.pop().map_or(0.0, |sample| {
                        frames += 1;
                        sample
                    });
                    frame.fill(sample);
                }
                counted.fetch_add(frames, Ordering::Release);
            },
            move |_| broken.store(true, Ordering::Release),
            None,
        )
        .map_err(|e| SpeechError::Failed(e.to_string()))?;
    stream
        .play()
        .map_err(|e| SpeechError::Failed(e.to_string()))?;
    Ok(Output {
        stream,
        producer,
        rate,
        played,
        failed,
    })
}

/// A sentence mark: the frame where the sentence starts.
struct Mark {
    frame: u64,
    index: usize,
    count: usize,
}

struct Progress {
    resampler: Option<Resampler>,
    /// Output sound that did not fit in the buffer yet.
    queue: VecDeque<f32>,
    marks: VecDeque<Mark>,
    /// Frames that were queued or pushed so far.
    total: u64,
    started: bool,
    ended_input: bool,
}

fn run(
    events: &impl Fn(SpeechEvent),
    incoming: &mpsc::Receiver<Command>,
    stop: &AtomicBool,
    ready: &mpsc::Sender<Result<(), SpeechError>>,
) {
    let mut output = match open_output() {
        Ok(output) => output,
        Err(error) => {
            // Nobody waits for the answer if the caller is gone.
            let sent: Result<(), _> = ready.send(Err(error));
            drop(sent);
            return;
        }
    };
    if ready.send(Ok(())).is_err() {
        return;
    }
    let mut progress = Progress {
        resampler: None,
        queue: VecDeque::new(),
        marks: VecDeque::new(),
        total: 0,
        started: false,
        ended_input: false,
    };
    while !stop.load(Ordering::Acquire) {
        if let Ok(command) = incoming.recv_timeout(TICK) {
            take(&mut progress, command, output.rate);
            while let Ok(more) = incoming.try_recv() {
                take(&mut progress, more, output.rate);
            }
        }
        fill(&mut progress, &mut output.producer);
        if output.failed.load(Ordering::Acquire) {
            if !stop.load(Ordering::Acquire) {
                events(SpeechEvent::Failed("the sound output failed".to_owned()));
            }
            return;
        }
        let played = output.played.load(Ordering::Acquire);
        while progress
            .marks
            .front()
            .is_some_and(|mark| mark.frame <= played)
        {
            let Some(mark) = progress.marks.pop_front() else {
                break;
            };
            if stop.load(Ordering::Acquire) {
                return;
            }
            if !progress.started {
                progress.started = true;
                events(SpeechEvent::Started);
            }
            events(SpeechEvent::Sentence {
                index: mark.index,
                count: mark.count,
            });
        }
        let all_played = played >= progress.total && progress.queue.is_empty();
        if progress.ended_input && all_played {
            if !stop.load(Ordering::Acquire) {
                events(SpeechEvent::Finished);
            }
            break;
        }
    }
    // The stream stops when it drops, after the sound is out.
    drop(output.stream);
}

fn take(progress: &mut Progress, command: Command, device_rate: u32) {
    match command {
        Command::Sentence { index, count } => progress.marks.push_back(Mark {
            frame: progress.total,
            index,
            count,
        }),
        Command::Audio { rate, samples } => {
            let same = progress
                .resampler
                .as_ref()
                .is_some_and(|r| r.rate_in() == u64::from(rate));
            if !same {
                progress.resampler = Some(Resampler::new(rate, device_rate));
            }
            if let Some(resampler) = progress.resampler.as_mut() {
                let out = resampler.push(&samples);
                progress.total = progress
                    .total
                    .saturating_add(u64::try_from(out.len()).unwrap_or(0));
                progress.queue.extend(out);
            }
        }
        Command::End => progress.ended_input = true,
    }
}

fn fill(progress: &mut Progress, producer: &mut rtrb::Producer<f32>) {
    while let Some(sample) = progress.queue.front().copied() {
        if producer.push(sample).is_err() {
            break;
        }
        progress.queue.pop_front();
    }
}
