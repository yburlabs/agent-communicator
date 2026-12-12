//! The windows of the screen. The list needs no permission for the owner,
//! the number and the bounds of a window: only its name and its picture do.
#![expect(
    unsafe_code,
    reason = "CGWindowListCopyWindowInfo gives untyped Core Foundation dictionaries"
)]

use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{
    CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowBounds,
    kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerName,
};

use crate::{Rect, Window};

/// The owner name of the windows that the helper may look at.
const CHROME: &str = "Google Chrome";

/// A window smaller than this is a popup or a tooltip, not a page.
const SMALLEST: i32 = 200;

fn number(dict: &CFDictionary<CFString, CFType>, key: &CFString) -> Option<f64> {
    dict.get(key)?.downcast_ref::<CFNumber>()?.as_f64()
}

fn rect_of(bounds: &CFDictionary<CFString, CFType>) -> Option<Rect> {
    let part = |name: &str| {
        let value = number(bounds, &CFString::from_str(name))?;
        // The bounds are whole points: a rounding to i32 loses nothing.
        #[expect(clippy::as_conversions, reason = "a window side fits in i32")]
        #[expect(clippy::cast_possible_truncation, reason = "a window side fits in i32")]
        Some(value.round() as i32)
    };
    Some(Rect {
        x: part("X")?,
        y: part("Y")?,
        width: part("Width")?,
        height: part("Height")?,
    })
}

/// A window of Chrome that is a page: layer 0 and not small.
fn describe(dict: &CFDictionary<CFString, CFType>) -> Option<Window> {
    // SAFETY: the keys are constants of Core Graphics, valid for the whole run.
    let (owner_key, layer_key, bounds_key, number_key) = unsafe {
        (
            kCGWindowOwnerName,
            kCGWindowLayer,
            kCGWindowBounds,
            kCGWindowNumber,
        )
    };
    let owner = dict.get(owner_key)?.downcast_ref::<CFString>()?.to_string();
    if owner != CHROME || number(dict, layer_key)? != 0.0 {
        return None;
    }
    let value = dict.get(bounds_key)?;
    let bounds = value.downcast_ref::<CFDictionary>()?;
    // SAFETY: Core Graphics documents the bounds of a window as a dictionary
    // from the strings X, Y, Width and Height to numbers.
    let bounds = unsafe { bounds.cast_unchecked::<CFString, CFType>() };
    let rect = rect_of(bounds)?;
    (rect.width >= SMALLEST && rect.height >= SMALLEST).then_some(Window {
        id: u32::try_from(number_value(number(dict, number_key)?)?).ok()?,
        rect,
    })
}

#[expect(
    clippy::as_conversions,
    reason = "a window number is a small whole number"
)]
#[expect(
    clippy::cast_possible_truncation,
    reason = "a window number is a small whole number"
)]
fn number_value(value: f64) -> Option<i64> {
    value.is_finite().then_some(value as i64)
}

/// The front window of Google Chrome on the screen. The system lists the
/// windows from the front to the back.
pub(crate) fn front_chrome() -> Option<Window> {
    let list: CFRetained<_> = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        kCGNullWindowID,
    )?;
    // SAFETY: the list holds one dictionary for each window, as the docs say.
    let list = unsafe { list.cast_unchecked::<CFDictionary<CFString, CFType>>() };
    (0..list.len()).find_map(|i| {
        let dict: CFRetained<CFDictionary<CFString, CFType>> = list.get(i)?;
        describe(&dict)
    })
}
