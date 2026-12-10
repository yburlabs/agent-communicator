//! The microphone permission. cpal does not ask for it: without it a stream
//! gives silence. `AVFoundation` asks the user once and remembers the answer.
#![expect(
    unsafe_code,
    reason = "AVFoundation has no safe binding for the permission request"
)]

use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use dictation_contract::DictationError;
use objc2::runtime::Bool;
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};

/// How long to wait for the user to answer the system prompt.
const PROMPT_TIMEOUT: Duration = Duration::from_secs(300);

/// Make sure that the app may use the microphone. Asks the user the first
/// time, and blocks until they answer, so call it off the main thread.
///
/// # Errors
///
/// Returns [`DictationError::PermissionDenied`] if the user denied access.
pub(crate) fn ensure_access() -> Result<(), DictationError> {
    // SAFETY: AVMediaTypeAudio is a constant that AVFoundation always sets.
    let media = unsafe { AVMediaTypeAudio }.ok_or_else(|| {
        DictationError::Unavailable("AVFoundation has no audio media type".to_owned())
    })?;
    // SAFETY: the call reads a global status and has no other precondition.
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(media) };
    if status == AVAuthorizationStatus::Authorized {
        return Ok(());
    }
    if status != AVAuthorizationStatus::NotDetermined {
        return Err(DictationError::PermissionDenied);
    }
    let (sender, receiver) = mpsc::channel();
    let handler = RcBlock::new(move |granted: Bool| {
        // The receiver may have timed out, and then nobody needs the answer.
        if sender.send(granted.as_bool()).is_err() {}
    });
    // SAFETY: the block takes one BOOL, as the API says, and RcBlock keeps it alive until called.
    unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &handler) };
    match receiver.recv_timeout(PROMPT_TIMEOUT) {
        Ok(true) => Ok(()),
        Ok(false) | Err(_) => Err(DictationError::PermissionDenied),
    }
}
