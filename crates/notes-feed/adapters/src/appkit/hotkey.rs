//! The global shortcut that opens the feed: Control-Option-N.
//!
//! The Carbon hot key API is the one system API that gives a global
//! shortcut with no Accessibility or Input Monitoring permission. It has no
//! Objective-C or safe Rust binding, so this module declares the 3 calls.
#![expect(unsafe_code, reason = "the Carbon hot key API has no safe binding")]

use core::ffi::c_void;
use core::ptr;
use std::cell::RefCell;

/// The key of the shortcut, as the menu shows it.
pub const SHORTCUT_KEY: &str = "n";

/// The shortcut as a person reads it.
pub const SHORTCUT_TEXT: &str = "⌃⌥N";

/// The virtual key code of N on an ANSI keyboard (`kVK_ANSI_N`).
const KEY_N: u32 = 0x2D;
/// `controlKey | optionKey` from Carbon's `Events.h`.
const CONTROL_OPTION: u32 = 0x1000 | 0x0800;
/// `kEventClassKeyboard`: the four letters `keyb`.
const KEYBOARD_CLASS: u32 = u32::from_be_bytes(*b"keyb");
/// `kEventHotKeyPressed`.
const HOT_KEY_PRESSED: u32 = 5;
/// The signature of this app's hot keys: the four letters `ACfd`.
const SIGNATURE: u32 = u32::from_be_bytes(*b"ACfd");

#[repr(C)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[repr(C)]
struct EventHotKeyId {
    signature: u32,
    id: u32,
}

type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Handler,
        count: u32,
        types: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        id: EventHotKeyId,
        target: *mut c_void,
        options: u32,
        out_ref: *mut *mut c_void,
    ) -> i32;
}

thread_local! {
    /// What the shortcut does. Carbon calls the handler on the main thread.
    static ACTION: RefCell<Option<Box<dyn Fn()>>> = RefCell::new(None);
}

extern "C" fn on_hot_key(_call: *mut c_void, _event: *mut c_void, _data: *mut c_void) -> i32 {
    ACTION.with(|action| {
        if let Some(action) = action.borrow().as_ref() {
            action();
        }
    });
    0
}

/// Makes Control-Option-N run `action` in every app. Call it once, on the
/// main thread, after the app starts.
///
/// # Errors
///
/// Gives an error if the system refuses the shortcut, such as when another
/// app holds it.
pub fn register_shortcut(action: Box<dyn Fn()>) -> Result<(), String> {
    ACTION.with(|slot| slot.replace(Some(action)));
    let spec = EventTypeSpec {
        event_class: KEYBOARD_CLASS,
        event_kind: HOT_KEY_PRESSED,
    };
    let mut handler_ref = ptr::null_mut();
    let mut hot_key_ref = ptr::null_mut();
    // SAFETY: the target is the app's own, the handler lives for the whole
    // process, `spec` outlives the call, and the out pointers are valid.
    let installed = unsafe {
        InstallEventHandler(
            GetApplicationEventTarget(),
            on_hot_key,
            1,
            &raw const spec,
            ptr::null_mut(),
            &raw mut handler_ref,
        )
    };
    if installed != 0 {
        return Err(format!("the shortcut handler failed: {installed}"));
    }
    let id = EventHotKeyId {
        signature: SIGNATURE,
        id: 1,
    };
    // SAFETY: as above; the hot key stays for the whole process.
    let registered = unsafe {
        RegisterEventHotKey(
            KEY_N,
            CONTROL_OPTION,
            id,
            GetApplicationEventTarget(),
            0,
            &raw mut hot_key_ref,
        )
    };
    if registered == 0 {
        Ok(())
    } else {
        Err(format!("the system refused {SHORTCUT_TEXT}: {registered}"))
    }
}
