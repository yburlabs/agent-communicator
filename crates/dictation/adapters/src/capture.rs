//! Live audio from the Mac: an input device, or everything that the Mac plays.

use std::collections::HashSet;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{DeviceId, ErrorKind, SampleFormat, Stream, StreamConfig};
use dictation_contract::{AudioSink, AudioSource, Channel, ChannelInfo, DictationError, Transport};
use rtrb::RingBuffer;

use crate::microphone;
use crate::process_tap::{self, ProcessTap};
use crate::resample::{Downsampler, downmix};
use crate::transport;

/// How much audio the ring buffer holds between the device callback and the worker thread.
const BUFFER_SECONDS: u32 = 2;
/// How long the worker thread sleeps when the ring buffer is empty.
const IDLE_SLEEP: Duration = Duration::from_millis(5);

fn log(message: &str) {
    // Nothing more can be done if stderr is closed.
    let _ignored: std::io::Result<()> = writeln!(std::io::stderr(), "capture: {message}");
}

/// The channels that exist now: every input device, and each app that plays
/// sound.
///
/// Each input says if it connects over Bluetooth. With `unbundled`,
/// a process with no bundle id is an app too, named `pid:<pid>`: only the
/// live test asks for it.
#[must_use]
pub fn available_channels(unbundled: bool) -> Vec<ChannelInfo> {
    let host = cpal::default_host();
    let bluetooth = transport::bluetooth_uids();
    let hidden = transport::hidden_uids();
    let mut channels: Vec<ChannelInfo> = host
        .input_devices()
        .into_iter()
        .flatten()
        .filter_map(|device| device.id().ok())
        .filter(|id| is_microphone(id.id(), &hidden))
        .map(|id| {
            let transport = classify(&id, &bluetooth);
            let device = id.to_string();
            ChannelInfo {
                channel: Channel::Input { device },
                transport,
            }
        })
        .collect();
    channels.extend(
        process_tap::playing_apps(unbundled)
            .into_iter()
            .map(|app| ChannelInfo {
                channel: Channel::App { bundle: app.bundle },
                transport: Transport::Other,
            }),
    );
    channels
}

/// Tells if the device with `uid` can be a microphone. The aggregate device of
/// our own tap shows in the list as an input, but it has no audio of its own:
/// opening it makes a channel that never hears anything. A hidden device is
/// private and is no microphone either.
fn is_microphone(uid: &str, hidden: &HashSet<String>) -> bool {
    !uid.starts_with(process_tap::AGGREGATE_UID_PREFIX) && !hidden.contains(uid)
}

/// The transport of a device. `bluetooth` holds bare Core Audio uids, but
/// the text of a cpal id has the host in front (`coreaudio:<uid>`), so the
/// lookup uses [`DeviceId::id`], which is the bare uid.
fn classify(id: &DeviceId, bluetooth: &HashSet<String>) -> Transport {
    if bluetooth.contains(id.id()) {
        Transport::Bluetooth
    } else {
        Transport::Other
    }
}

/// The device to read for a channel. An app channel also gives its tap,
/// which must stay alive as long as the stream runs.
fn find_device(channel: &Channel) -> Result<(cpal::Device, Option<ProcessTap>), DictationError> {
    let host = cpal::default_host();
    let unavailable = || DictationError::Unavailable(format!("no device for {}", channel.id()));
    match channel {
        Channel::Input { device } => {
            let id: DeviceId = device
                .parse()
                .map_err(|e| DictationError::Unavailable(format!("device id {device}: {e}")))?;
            host.device_by_id(&id)
                .map(|found| (found, None))
                .ok_or_else(unavailable)
        }
        Channel::App { bundle } => {
            let objects = process_tap::objects_of(bundle);
            if objects.is_empty() {
                // The scan saw the app play, but it stopped before the open.
                return Err(DictationError::Unavailable(format!(
                    "{bundle} plays no sound now, so there is nothing to tap"
                )));
            }
            let tap = ProcessTap::open(&objects).map_err(DictationError::Unavailable)?;
            let id: DeviceId = format!("coreaudio:{}", tap.uid())
                .parse()
                .map_err(|e| DictationError::Unavailable(format!("tap id: {e}")))?;
            let found = host.device_by_id(&id).ok_or_else(|| {
                DictationError::Unavailable(format!(
                    "the aggregate device {} of the tap of {bundle} is not in the device list",
                    tap.uid()
                ))
            })?;
            Ok((found, Some(tap)))
        }
        // The app no longer offers the system output as one channel.
        Channel::SystemOutput => Err(unavailable()),
    }
}

fn map_error(error: &cpal::Error) -> DictationError {
    if error.kind() == ErrorKind::PermissionDenied {
        DictationError::PermissionDenied
    } else {
        DictationError::Unavailable(error.to_string())
    }
}

/// A running capture. Dropping it stops the stream and the thread.
struct Running {
    stream: Stream,
    /// Declared after the stream, so the tap outlives its reader.
    _tap: Option<ProcessTap>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// An [`AudioSource`] for one [`Channel`].
///
/// For `Channel::App` the stream reads a Core Audio tap on the processes of
/// that app (macOS 14.4 and later), so the app needs the
/// `NSAudioCaptureUsageDescription` permission.
#[derive(Debug)]
pub struct CpalAudioSource {
    channel: Channel,
    running: Option<RunningHandle>,
    /// Set by the stream's error callback: cpal pauses the stream and never resumes it.
    broken: Arc<AtomicBool>,
}

/// `Running` holds a `cpal::Stream`, which is not `Debug`.
struct RunningHandle(Running);

impl std::fmt::Debug for RunningHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Running")
    }
}

impl CpalAudioSource {
    /// A source for `channel`. Nothing runs until `start`.
    #[must_use]
    pub fn new(channel: Channel) -> Self {
        Self {
            channel,
            running: None,
            broken: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// The worker thread: it takes the audio from the ring buffer, converts it to
/// 16 kHz and gives it to the sink, until `stopped` is set.
fn run_capture(
    rate: u32,
    mut consumer: rtrb::Consumer<f32>,
    stopped: &AtomicBool,
    mut sink: AudioSink,
    ready: &mpsc::Sender<Result<(), DictationError>>,
) {
    // The converter objects are not Send, so this thread makes and keeps them.
    let mut downsampler = match Downsampler::new(rate) {
        Ok(downsampler) => downsampler,
        Err(error) => {
            // The caller may be gone, and then nobody needs the error.
            if ready.send(Err(error)).is_err() {
                return;
            }
            return;
        }
    };
    if ready.send(Ok(())).is_err() {
        return;
    }
    let mut block = Vec::new();
    while !stopped.load(Ordering::Acquire) {
        block.clear();
        while let Ok(sample) = consumer.pop() {
            block.push(sample);
        }
        if block.is_empty() {
            thread::sleep(IDLE_SLEEP);
        } else if let Err(error) = downsampler.push(&block, &mut |frames| sink(frames)) {
            log(&format!("the converter failed: {error}"));
            break;
        }
    }
}

impl AudioSource for CpalAudioSource {
    /// Start the stream. For an input device this asks for the microphone
    /// permission first and blocks until the user answers.
    fn start(&mut self, sink: AudioSink) -> Result<(), DictationError> {
        self.stop();
        // Find the device first: an unknown device must fail before the system asks the user.
        let (device, tap) = find_device(&self.channel)?;
        if matches!(self.channel, Channel::Input { .. }) {
            microphone::ensure_access()?;
        }
        let supported = device.default_input_config().map_err(|e| map_error(&e))?;
        if supported.sample_format() != SampleFormat::F32 {
            return Err(DictationError::Unavailable(format!(
                "sample format {}",
                supported.sample_format()
            )));
        }
        let config: StreamConfig = supported.into();
        let channels = config.channels;
        let rate = config.sample_rate;
        let capacity = usize::try_from(rate.saturating_mul(BUFFER_SECONDS))
            .map_err(|e| DictationError::Failed(e.to_string()))?;
        let (mut producer, consumer) = RingBuffer::<f32>::new(capacity);
        self.broken.store(false, Ordering::Release);
        let broken = Arc::clone(&self.broken);
        let mut mono = Vec::new();
        let stream = device
            .build_input_stream(
                config,
                move |data: &[f32], _| {
                    downmix(data, channels, &mut mono);
                    // A full buffer means the worker is behind: drop the newest audio.
                    for sample in &mono {
                        if producer.push(*sample).is_err() {
                            break;
                        }
                    }
                },
                // cpal pauses a stream when its device changes rate or goes away, and
                // then reports it here. The controller sees the silence and reopens the channel.
                move |error| {
                    broken.store(true, Ordering::Release);
                    log(&format!("the audio stream stopped: {error}"));
                },
                None,
            )
            .map_err(|e| map_error(&e))?;

        let (ready_tx, ready_rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("dictation-capture".to_owned())
            .spawn(move || run_capture(rate, consumer, &stopped, sink, &ready_tx))
            .map_err(|e| DictationError::Failed(e.to_string()))?;
        ready_rx
            .recv()
            .map_err(|e| DictationError::Failed(e.to_string()))
            .and_then(|started| started)
            .inspect_err(|_| stop.store(true, Ordering::Release))?;
        stream.play().map_err(|e| map_error(&e))?;
        self.running = Some(RunningHandle(Running {
            _tap: tap,
            stream,
            stop,
            thread,
        }));
        Ok(())
    }

    fn failed(&self) -> bool {
        self.broken.load(Ordering::Acquire)
    }

    fn stop(&mut self) {
        if let Some(RunningHandle(running)) = self.running.take() {
            drop(running.stream);
            running.stop.store(true, Ordering::Release);
            // The thread ends after its current block, so a panic in it is its own end.
            drop(running.thread.join());
        }
    }
}

impl Drop for CpalAudioSource {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_device_is_unavailable() {
        let mut source = CpalAudioSource::new(Channel::Input {
            device: "not-a-device".to_owned(),
        });
        // The lookup fails before the microphone check, so the test never asks for permission.
        assert!(source.start(Box::new(|_| {})).is_err(), "no such device");
        source.stop();
    }

    #[test]
    fn the_aggregate_of_a_tap_and_a_hidden_device_are_no_microphones() {
        let hidden: HashSet<String> = ["hidden-uid".to_owned()].into();
        assert!(!is_microphone(
            "com.yburlabs.agent-communicator.tap.7909.3",
            &hidden
        ));
        assert!(!is_microphone("hidden-uid", &hidden));
        assert!(is_microphone("BuiltInMicrophoneDevice", &hidden));
        assert!(is_microphone("AppleUSBAudioEngine:Mic:1", &hidden));
    }

    #[test]
    fn a_cpal_id_matches_the_bare_uid_of_a_bluetooth_device() {
        // The real AirPods uid has colons, and cpal puts `coreaudio:` in front of it.
        let bluetooth: HashSet<String> = ["08-65-18-8E-FE-B5:input".to_owned()].into();
        let airpods: DeviceId = "coreaudio:08-65-18-8E-FE-B5:input".parse().unwrap();
        let built_in: DeviceId = "coreaudio:BuiltInMicrophoneDevice".parse().unwrap();
        assert_eq!(
            classify(&airpods, &bluetooth),
            Transport::Bluetooth,
            "airpods"
        );
        assert_eq!(
            classify(&built_in, &bluetooth),
            Transport::Other,
            "built-in"
        );
    }

    #[test]
    fn the_list_of_channels_does_not_fail_without_devices() {
        // CI has no sound card, so the list may be empty. It must not panic.
        let channels = available_channels(true);
        assert!(
            channels
                .iter()
                .all(|c| Channel::parse(&c.channel.id()).as_ref() == Some(&c.channel)),
            "ids parse"
        );
    }
}
