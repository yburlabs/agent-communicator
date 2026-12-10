//! Tells at once when the sound of the system changes.
//!
//! The list of channels used to change only at a poll, so the first words of a
//! new video or call were lost for up to one poll. Core Audio tells when the
//! list of audio processes or devices changes, and when a process starts or
//! stops its output. A listener only raises a flag: the controller reads the
//! list again when it sees the flag. A slow poll stays as a fallback.
#![expect(
    unsafe_code,
    reason = "Core Audio property listeners are C functions with no safe binding"
)]

use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use objc2_core_audio::{
    AudioObjectAddPropertyListener, AudioObjectID, AudioObjectPropertyAddress,
    AudioObjectRemovePropertyListener, kAudioHardwarePropertyDefaultOutputDevice,
    kAudioHardwarePropertyDevices, kAudioHardwarePropertyProcessObjectList,
    kAudioObjectSystemObject, kAudioProcessPropertyIsRunningOutput,
};

use crate::transport::{address, object_list};

/// Core Audio called a listener since the last [`AudioChanges::take`].
static CHANGED: AtomicBool = AtomicBool::new(false);

/// The listener. It runs on a thread of Core Audio, so it only raises a flag.
unsafe extern "C-unwind" fn raise(
    _object: AudioObjectID,
    _count: u32,
    _addresses: NonNull<AudioObjectPropertyAddress>,
    _data: *mut c_void,
) -> i32 {
    CHANGED.store(true, Ordering::Release);
    0
}

fn add(object: AudioObjectID, selector: u32) -> bool {
    let property = address(selector);
    // SAFETY: the address refers to a live local, the listener is a function
    // that lives for the whole run, and it uses no client data.
    let status = unsafe {
        AudioObjectAddPropertyListener(
            object,
            NonNull::from(&property),
            Some(raise),
            std::ptr::null_mut(),
        )
    };
    status == 0
}

fn remove(object: AudioObjectID, selector: u32) {
    let property = address(selector);
    // SAFETY: as in `add`. A refusal means that the object is gone, so the
    // listener is gone with it.
    let _status = unsafe {
        AudioObjectRemovePropertyListener(
            object,
            NonNull::from(&property),
            Some(raise),
            std::ptr::null_mut(),
        )
    };
}

/// After a change, the list is read again this often for [`BURST`]: a new
/// process shows in the list a little before it starts its output, and Core
/// Audio does not always tell the second step.
const BURST_STEP: Duration = Duration::from_millis(250);
const BURST: Duration = Duration::from_secs(3);

/// The time of the last change and of the last read that it caused.
#[derive(Debug, Default)]
struct Burst {
    changed_at: Option<Instant>,
    read_at: Option<Instant>,
}

/// The listeners of the system object and of each audio process.
#[derive(Debug)]
pub struct AudioChanges {
    system: AudioObjectID,
    processes: Mutex<HashSet<AudioObjectID>>,
    burst: Mutex<Burst>,
}

/// The lists of the system object that change when the world changes.
const SYSTEM_SELECTORS: [u32; 3] = [
    kAudioHardwarePropertyProcessObjectList,
    kAudioHardwarePropertyDevices,
    kAudioHardwarePropertyDefaultOutputDevice,
];

impl AudioChanges {
    /// Listen to Core Audio. The first [`take`](Self::take) is true, so the
    /// first read of the list is not missed.
    #[must_use]
    pub fn new() -> Self {
        let system = AudioObjectID::try_from(kAudioObjectSystemObject).unwrap_or(1);
        for selector in SYSTEM_SELECTORS {
            add(system, selector);
        }
        let changes = Self {
            system,
            processes: Mutex::new(HashSet::new()),
            burst: Mutex::new(Burst::default()),
        };
        changes.follow_processes();
        CHANGED.store(true, Ordering::Release);
        changes
    }

    /// Tells if the list of channels should be read again: something changed
    /// since the last call, or a change was lately and the burst goes on.
    pub fn take(&self) -> bool {
        let now = Instant::now();
        let (changed, again) = {
            let mut burst = self.burst.lock().unwrap_or_else(PoisonError::into_inner);
            let changed = CHANGED.swap(false, Ordering::AcqRel);
            if changed {
                burst.changed_at = Some(now);
            }
            let lately = burst
                .changed_at
                .is_some_and(|at| now.duration_since(at) < BURST);
            let due = burst
                .read_at
                .is_none_or(|at| now.duration_since(at) >= BURST_STEP);
            let again = changed || (lately && due);
            if again {
                burst.read_at = Some(now);
            }
            drop(burst);
            (changed, again)
        };
        if changed {
            self.follow_processes();
        }
        again
    }

    /// Listen to the output flag of each process that Core Audio lists now,
    /// and forget the processes that left.
    fn follow_processes(&self) {
        let now: HashSet<AudioObjectID> = object_list(kAudioHardwarePropertyProcessObjectList)
            .into_iter()
            .collect();
        let mut known = self
            .processes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for object in now.difference(&known) {
            add(*object, kAudioProcessPropertyIsRunningOutput);
        }
        for object in known.difference(&now) {
            remove(*object, kAudioProcessPropertyIsRunningOutput);
        }
        *known = now;
    }
}

impl Default for AudioChanges {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AudioChanges {
    fn drop(&mut self) {
        for selector in SYSTEM_SELECTORS {
            remove(self.system, selector);
        }
        let known = std::mem::take(
            &mut *self
                .processes
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for object in known {
            remove(object, kAudioProcessPropertyIsRunningOutput);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listener_call_raises_the_flag() {
        let changes = AudioChanges::new();
        let _first = changes.take();
        // SAFETY: `raise` uses none of its arguments but the call itself.
        unsafe {
            raise(
                0,
                0,
                NonNull::from(&address(kAudioHardwarePropertyDevices)),
                std::ptr::null_mut(),
            )
        };
        assert!(changes.take());
    }
}
