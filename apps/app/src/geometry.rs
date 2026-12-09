//! Pure layout math for the floating button, with no `AppKit` calls.

use objc2_foundation::{NSPoint, NSRect};

/// The side of the square panel, in points.
pub(crate) const PANEL_SIDE: f64 = 72.0;
/// The gap between the glass circle and the panel edge. The hover scale
/// needs it, so the circle never leaves the panel.
pub(crate) const GLASS_INSET: f64 = 6.0;
/// The gap between the panel and the screen edges at launch.
const SCREEN_MARGIN: f64 = 24.0;
/// A press that moves less than this is a click, not a drag.
const DRAG_THRESHOLD: f64 = 3.0;

/// Gives the panel origin near the bottom-right corner of the visible frame.
pub(crate) fn resting_origin(visible: NSRect) -> NSPoint {
    NSPoint::new(
        visible.origin.x + visible.size.width - PANEL_SIDE - SCREEN_MARGIN,
        visible.origin.y + SCREEN_MARGIN,
    )
}

/// Gives the window origin after the mouse moves from `press` to `now`.
pub(crate) fn dragged_origin(window_at_press: NSPoint, press: NSPoint, now: NSPoint) -> NSPoint {
    NSPoint::new(
        window_at_press.x + now.x - press.x,
        window_at_press.y + now.y - press.y,
    )
}

/// Tells if the mouse moved far enough from `press` to start a drag.
pub(crate) fn is_drag(press: NSPoint, now: NSPoint) -> bool {
    (now.x - press.x).hypot(now.y - press.y) >= DRAG_THRESHOLD
}

#[cfg(test)]
mod tests {
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    use super::{dragged_origin, is_drag, resting_origin};

    #[test]
    fn resting_origin_is_near_bottom_right() {
        let visible = NSRect::new(NSPoint::new(0.0, 25.0), NSSize::new(1440.0, 875.0));
        assert_eq!(
            resting_origin(visible),
            NSPoint::new(1344.0, 49.0),
            "the panel sits 24 pt from the right and bottom edges"
        );
    }

    #[test]
    fn dragged_origin_follows_the_mouse() {
        let origin = dragged_origin(
            NSPoint::new(100.0, 100.0),
            NSPoint::new(130.0, 130.0),
            NSPoint::new(140.0, 120.0),
        );
        assert_eq!(
            origin,
            NSPoint::new(110.0, 90.0),
            "the window moves by the mouse delta"
        );
    }

    #[test]
    fn small_moves_are_clicks() {
        let press = NSPoint::new(10.0, 10.0);
        assert!(
            !is_drag(press, NSPoint::new(11.0, 11.0)),
            "a 1.4 pt move is a click"
        );
        assert!(
            is_drag(press, NSPoint::new(13.0, 10.0)),
            "a 3 pt move is a drag"
        );
    }
}
