//! Which input devices connect over Bluetooth.
//!
//! cpal does not tell the transport on macOS, so this asks Core Audio for the
//! transport type of every device and keeps the uids of the Bluetooth ones.
#![expect(
    unsafe_code,
    reason = "Core Audio property reads are C functions with no safe binding"
)]

use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr::NonNull;

use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, kAudioDevicePropertyDeviceUID, kAudioDevicePropertyIsHidden,
    kAudioDevicePropertyTransportType, kAudioDeviceTransportTypeBluetooth,
    kAudioDeviceTransportTypeBluetoothLE, kAudioHardwarePropertyDevices,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject,
};
use objc2_core_foundation::{CFRetained, CFString};

pub(crate) const fn address(selector: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

/// Read one value of type `T` from a property, or `None` if Core Audio refuses.
///
/// # Safety
///
/// `T` must be the type that Core Audio writes for `selector`.
pub(crate) unsafe fn read<T: Default>(object: AudioObjectID, selector: u32) -> Option<T> {
    let address = address(selector);
    let mut value = T::default();
    let mut size = u32::try_from(size_of::<T>()).ok()?;
    // SAFETY: the pointers refer to live locals, `size` holds the size of
    // `value`, and the caller promises that `T` matches the property.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            0,
            std::ptr::null::<c_void>(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    (status == 0).then_some(value)
}

fn device_ids() -> Vec<AudioObjectID> {
    object_list(kAudioHardwarePropertyDevices)
}

/// The objects in a list property of the system object, such as the devices
/// or the audio processes.
pub(crate) fn object_list(selector: u32) -> Vec<AudioObjectID> {
    let address = address(selector);
    let mut size = 0_u32;
    let system = AudioObjectID::try_from(kAudioObjectSystemObject).unwrap_or(1);
    // SAFETY: the pointers refer to live locals, and the property has no qualifier.
    let size_status = unsafe {
        AudioObjectGetPropertyDataSize(
            system,
            NonNull::from(&address),
            0,
            std::ptr::null::<c_void>(),
            NonNull::from(&mut size),
        )
    };
    let Some(count) = (size_status == 0)
        .then(|| {
            usize::try_from(size)
                .ok()
                .map(|bytes| bytes / size_of::<AudioObjectID>())
        })
        .flatten()
    else {
        return Vec::new();
    };
    let mut ids = vec![0_u32; count];
    let mut bytes = size;
    // SAFETY: `ids` has room for `size` bytes, and the property is an array of device ids.
    let status = unsafe {
        AudioObjectGetPropertyData(
            system,
            NonNull::from(&address),
            0,
            std::ptr::null::<c_void>(),
            NonNull::from(&mut bytes),
            NonNull::new(ids.as_mut_ptr().cast()).unwrap_or(NonNull::dangling()),
        )
    };
    if status == 0 { ids } else { Vec::new() }
}

/// A string property of an object, such as a device uid or a bundle id.
pub(crate) fn text(object: AudioObjectID, selector: u32) -> Option<String> {
    // SAFETY: the properties that this crate reads are CFStringRefs under the create rule.
    let raw: Option<*mut CFString> = unsafe { read(object, selector) };
    let pointer = NonNull::new(raw?)?;
    // SAFETY: Core Audio gave a +1 reference, which `CFRetained` now owns.
    let string = unsafe { CFRetained::from_raw(pointer) };
    Some(string.to_string())
}

fn uid(device: AudioObjectID) -> Option<String> {
    text(device, kAudioDevicePropertyDeviceUID)
}

/// The uids of the devices that connect over Bluetooth or Bluetooth LE.
pub(crate) fn bluetooth_uids() -> HashSet<String> {
    device_ids()
        .into_iter()
        .filter(|device| {
            // SAFETY: the transport type is a u32.
            let kind: Option<u32> = unsafe { read(*device, kAudioDevicePropertyTransportType) };
            kind == Some(kAudioDeviceTransportTypeBluetooth)
                || kind == Some(kAudioDeviceTransportTypeBluetoothLE)
        })
        .filter_map(uid)
        .collect()
}

/// The uids of the devices that Core Audio hides from the user, such as a
/// private aggregate device. They are no microphones.
pub(crate) fn hidden_uids() -> HashSet<String> {
    device_ids()
        .into_iter()
        .filter(|device| {
            // SAFETY: the hidden flag is a u32.
            let hidden: Option<u32> = unsafe { read(*device, kAudioDevicePropertyIsHidden) };
            hidden == Some(1)
        })
        .filter_map(uid)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_does_not_fail_without_devices() {
        // CI may have no sound card. The call must not crash, and a uid is never empty.
        assert!(bluetooth_uids().iter().all(|uid| !uid.is_empty()), "uids");
    }
}
