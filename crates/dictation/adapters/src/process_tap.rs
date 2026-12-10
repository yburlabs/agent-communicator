//! A tap on the sound that some processes play.
//!
//! Core Audio (macOS 14.4 and later) can tap the output of chosen processes.
//! A tap and a private aggregate device that holds only the tap give an
//! input stream, which `cpal` can read like a microphone. The aggregate has
//! no input subdevice, so it never opens a microphone and never switches a
//! Bluetooth headset to the call profile.
#![expect(
    unsafe_code,
    reason = "process taps are C functions and Objective-C classes with no safe binding"
)]

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::io::Write;
use std::ptr::NonNull;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, Message};
use objc2_core_audio::{
    AudioHardwareCreateAggregateDevice, AudioHardwareCreateProcessTap,
    AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap, AudioObjectID,
    AudioObjectSetPropertyData, CATapDescription, CATapMuteBehavior,
    kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey,
    kAudioAggregateDeviceUIDKey, kAudioDevicePropertyNominalSampleRate,
    kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyProcessObjectList,
    kAudioObjectSystemObject, kAudioProcessPropertyBundleID, kAudioProcessPropertyIsRunningOutput,
    kAudioProcessPropertyPID, kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey,
    kAudioTapPropertyFormat,
};
use objc2_core_foundation::CFDictionary;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

use crate::transport::{address, object_list, read, text};

/// An app that plays sound now.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PlayingApp {
    /// The bundle id of the app, such as `com.google.Chrome`.
    pub bundle: String,
    /// The Core Audio process objects of the app that play sound now.
    pub objects: Vec<AudioObjectID>,
}

/// The name of a process with no bundle id, such as `afplay`: `pid:<pid>`.
pub(crate) const PID_PREFIX: &str = "pid:";

/// The apps that play sound now, except this app. Several processes of one
/// app, such as the helpers of a browser, make one entry. A process with no
/// bundle id, such as a command-line tool, is left out unless `unbundled`:
/// then it is an entry of its own, named `pid:<pid>`. Only the live test
/// asks for those: a user's copy never hears what a test plays with `afplay`.
pub(crate) fn playing_apps(unbundled: bool) -> Vec<PlayingApp> {
    let own = i32::try_from(std::process::id()).ok();
    let mut apps: BTreeMap<String, Vec<AudioObjectID>> = BTreeMap::new();
    for object in object_list(kAudioHardwarePropertyProcessObjectList) {
        // SAFETY: both properties are a 32-bit integer.
        let running: Option<u32> = unsafe { read(object, kAudioProcessPropertyIsRunningOutput) };
        // SAFETY: see above.
        let pid: Option<i32> = unsafe { read(object, kAudioProcessPropertyPID) };
        if running != Some(1) || pid == own {
            continue;
        }
        let bundle = text(object, kAudioProcessPropertyBundleID).filter(|b| !b.is_empty());
        let name = match (bundle, pid) {
            (Some(bundle), _) => dictation::app_of(&bundle).to_owned(),
            (None, Some(pid)) if unbundled => format!("{PID_PREFIX}{pid}"),
            (None, _) => continue,
        };
        apps.entry(name).or_default().push(object);
    }
    apps.into_iter()
        .map(|(bundle, objects)| PlayingApp { bundle, objects })
        .collect()
}

/// The objects of the processes that play sound now for `bundle`.
pub(crate) fn objects_of(bundle: &str) -> Vec<AudioObjectID> {
    playing_apps(bundle.starts_with(PID_PREFIX))
        .into_iter()
        .find(|app| app.bundle == bundle)
        .map_or_default(|app| app.objects)
}

/// The `AudioStreamBasicDescription` of a tap: the rate comes first.
#[repr(C)]
#[derive(Default)]
struct StreamFormat {
    rate: f64,
    rest: [u32; 8],
}

/// The sample rate that a Core Audio object runs at, in Hz.
fn nominal_rate(device: AudioObjectID) -> Option<f64> {
    // SAFETY: the nominal rate is an `f64`.
    unsafe { read(device, kAudioDevicePropertyNominalSampleRate) }
}

/// The sample rate that a tap delivers, in Hz.
fn tap_rate(tap: AudioObjectID) -> Option<f64> {
    // SAFETY: the format of a tap is an `AudioStreamBasicDescription`.
    let format: Option<StreamFormat> = unsafe { read(tap, kAudioTapPropertyFormat) };
    format.map(|f| f.rate)
}

/// The device that plays the sound of the system now.
fn default_output() -> Option<AudioObjectID> {
    let system = AudioObjectID::try_from(kAudioObjectSystemObject).ok()?;
    // SAFETY: the default output device is an `AudioObjectID`.
    unsafe { read(system, kAudioHardwarePropertyDefaultOutputDevice) }
}

/// Set the rate of `device` to `rate`. Returns whether Core Audio accepted it.
fn set_rate(device: AudioObjectID, rate: f64) -> bool {
    let property = address(kAudioDevicePropertyNominalSampleRate);
    let Ok(size) = u32::try_from(size_of::<f64>()) else {
        return false;
    };
    // SAFETY: the pointers refer to live locals, and the property is an `f64`.
    let status = unsafe {
        AudioObjectSetPropertyData(
            device,
            NonNull::from(&property),
            0,
            std::ptr::null::<c_void>(),
            size,
            NonNull::from(&rate).cast(),
        )
    };
    status == 0
}

/// One line of the log that tells what the tap did to the sound. The user
/// heard a tapped video get louder and worse, so each tap writes its rates.
fn note(message: &str) {
    // Nothing more can be done if stderr is closed.
    let _ignored: std::io::Result<()> = writeln!(std::io::stderr(), "tap: {message}");
    if let Some(sink) = SINK.get() {
        sink(&format!("tap: {message}"));
    }
}

static SINK: OnceLock<fn(&str)> = OnceLock::new();

/// Send each line of the tap log to `sink` too, such as the dev log file.
pub fn set_log(sink: fn(&str)) {
    // A second call keeps the first sink.
    let _kept = SINK.set(sink);
}

/// The start of the uid of every aggregate device that a tap makes. The
/// device list shows such a device as an input, but it has no microphone.
pub(crate) const AGGREGATE_UID_PREFIX: &str = "com.yburlabs.agent-communicator.tap";

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn any<T: Message>(object: Retained<T>) -> Retained<AnyObject> {
    // SAFETY: every Objective-C object is an `AnyObject`.
    unsafe { Retained::cast_unchecked(object) }
}

fn dictionary(
    pairs: Vec<(&str, Retained<AnyObject>)>,
) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys: Vec<Retained<NSString>> = pairs.iter().map(|(k, _)| NSString::from_str(k)).collect();
    let values: Vec<Retained<AnyObject>> = pairs.into_iter().map(|(_, v)| v).collect();
    NSDictionary::from_retained_objects(&keys.iter().map(|k| &**k).collect::<Vec<_>>(), &values)
}

/// A tap on some processes, with its aggregate device. Dropping it destroys both.
#[derive(Debug)]
pub(crate) struct ProcessTap {
    tap: AudioObjectID,
    aggregate: AudioObjectID,
    uid: String,
    /// The rate of the output device before the tap, to compare at the end.
    output_rate: Option<f64>,
}

impl ProcessTap {
    /// The uid of the aggregate device, which is also its `cpal` device id.
    pub(crate) fn uid(&self) -> &str {
        &self.uid
    }

    /// Tap the sound of the process `objects`. The sound still plays.
    pub(crate) fn open(objects: &[AudioObjectID]) -> Result<Self, String> {
        let numbers: Vec<Retained<NSNumber>> =
            objects.iter().map(|o| NSNumber::new_u32(*o)).collect();
        let processes = NSArray::from_retained_slice(&numbers);
        let instance = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        // SAFETY: the description is made and used here; the calls follow the
        // documented order of Apple's `CATapDescription` and `AudioHardwareCreateProcessTap`.
        let (description, tap) = unsafe {
            let description = CATapDescription::initStereoMixdownOfProcesses(
                CATapDescription::alloc(),
                &processes,
            );
            description.setName(&NSString::from_str(&format!(
                "agent-communicator tap {pid}.{instance}"
            )));
            description.setPrivate(true);
            description.setMuteBehavior(CATapMuteBehavior::Unmuted);
            let mut tap: AudioObjectID = 0;
            let status = AudioHardwareCreateProcessTap(Some(&description), &raw mut tap);
            if status != 0 {
                return Err(format!("process tap failed with status {status}"));
            }
            (description, tap)
        };
        // SAFETY: the description lives until here.
        let tap_uid = unsafe { description.UUID().UUIDString() };
        let uid = format!("{AGGREGATE_UID_PREFIX}.{pid}.{instance}");
        let sub_tap = dictionary(vec![
            (to_str(kAudioSubTapUIDKey), any(tap_uid)),
            (
                to_str(kAudioSubTapDriftCompensationKey),
                any(NSNumber::new_bool(true)),
            ),
        ]);
        let properties = dictionary(vec![
            (
                to_str(kAudioAggregateDeviceNameKey),
                any(NSString::from_str("agent-communicator tap")),
            ),
            (
                to_str(kAudioAggregateDeviceUIDKey),
                any(NSString::from_str(&uid)),
            ),
            (
                to_str(kAudioAggregateDeviceTapListKey),
                any(NSArray::from_retained_slice(&[sub_tap])),
            ),
            (
                to_str(kAudioAggregateDeviceTapAutoStartKey),
                any(NSNumber::new_bool(true)),
            ),
            (
                to_str(kAudioAggregateDeviceIsPrivateKey),
                any(NSNumber::new_bool(true)),
            ),
        ]);
        let output_rate = default_output().and_then(nominal_rate);
        let mut aggregate: AudioObjectID = 0;
        // SAFETY: an `NSDictionary` is toll-free bridged to `CFDictionary`, and
        // the out pointer refers to a live local.
        let status = unsafe {
            let bridged = &*Retained::as_ptr(&properties).cast::<CFDictionary>();
            AudioHardwareCreateAggregateDevice(bridged, NonNull::from(&mut aggregate))
        };
        if status != 0 {
            // SAFETY: `tap` was made above and is not used again.
            unsafe { AudioHardwareDestroyProcessTap(tap) };
            return Err(format!("aggregate device failed with status {status}"));
        }
        // The aggregate has no clock of its own, so it must run at the rate of the
        // tap. A mismatch makes Core Audio convert the rate of the played sound.
        let wanted = tap_rate(tap);
        let found = nominal_rate(aggregate);
        let pinned = match (wanted, found) {
            (Some(w), Some(f)) if (w - f).abs() > 0.5 => set_rate(aggregate, w),
            _ => false,
        };
        note(&format!(
            "open: tap {wanted:?} Hz, aggregate {found:?} Hz (pinned: {pinned}), output {output_rate:?} Hz"
        ));
        Ok(Self {
            tap,
            aggregate,
            uid,
            output_rate,
        })
    }
}

fn to_str(key: &'static std::ffi::CStr) -> &'static str {
    key.to_str().unwrap_or_default()
}

impl Drop for ProcessTap {
    fn drop(&mut self) {
        note(&format!(
            "close: aggregate {:?} Hz, output {:?} Hz, before the tap {:?} Hz",
            nominal_rate(self.aggregate),
            default_output().and_then(nominal_rate),
            self.output_rate
        ));
        // SAFETY: both objects belong to this value. A failed destroy leaves nothing to do.
        unsafe {
            AudioHardwareDestroyAggregateDevice(self.aggregate);
            AudioHardwareDestroyProcessTap(self.tap);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_playing_apps_does_not_fail() {
        // CI plays nothing. The call must not crash, and a bundle is never empty.
        assert!(
            playing_apps(true)
                .iter()
                .all(|a| !a.bundle.is_empty() && !a.objects.is_empty()),
            "apps"
        );
    }
}
