//! Where the mini card and the full panel go: beside the button, on the
//! side with more free screen space, and always inside the visible frame.
//!
//! All rectangles use screen points with the origin at the bottom left, as
//! `AppKit` does.

/// A rectangle in screen points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// The left edge.
    pub x: f64,
    /// The bottom edge.
    pub y: f64,
    /// The width.
    pub width: f64,
    /// The height.
    pub height: f64,
}

impl Rect {
    /// A rectangle from its left and bottom edges and its size.
    #[must_use]
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    const fn right(&self) -> f64 {
        self.x + self.width
    }

    const fn top(&self) -> f64 {
        self.y + self.height
    }
}

/// The points between the button and the panel.
pub const GAP: f64 = 8.0;

/// The frame of a panel of `width` by `height` beside `button`, inside
/// `visible`: the screen without the menu bar and the Dock.
///
/// The panel goes to the left or the right of the button, on the side with
/// more room, and lines up with the button's center. If neither side has
/// room, it goes above or below. It never leaves `visible`, and it shrinks
/// to fit a small screen.
#[must_use]
pub fn place(button: Rect, width: f64, height: f64, visible: Rect) -> Rect {
    let width = width.min(visible.width).max(0.0);
    let height = height.min(visible.height).max(0.0);
    let left_room = button.x - visible.x - GAP;
    let right_room = visible.right() - button.right() - GAP;
    let center_y = button.y + button.height / 2.0;
    let center_x = button.x + button.width / 2.0;
    let (x, y) = if left_room.max(right_room) >= width {
        let x = if right_room >= left_room {
            button.right() + GAP
        } else {
            button.x - GAP - width
        };
        (x, center_y - height / 2.0)
    } else {
        let below_room = button.y - visible.y - GAP;
        let above_room = visible.top() - button.top() - GAP;
        let y = if above_room >= below_room {
            button.top() + GAP
        } else {
            button.y - GAP - height
        };
        (center_x - width / 2.0, y)
    };
    Rect::new(
        clamp(x, visible.x, visible.right() - width),
        clamp(y, visible.y, visible.top() - height),
        width,
        height,
    )
}

/// `value` inside `low..=high`; `low` wins if the range is empty.
const fn clamp(value: f64, low: f64, high: f64) -> f64 {
    value.min(high).max(low)
}

#[cfg(test)]
mod tests {
    use super::{GAP, Rect, place};

    const SCREEN: Rect = Rect::new(0.0, 0.0, 1440.0, 875.0);

    #[test]
    fn a_button_at_the_right_edge_opens_to_the_left() {
        let button = Rect::new(1360.0, 40.0, 64.0, 64.0);
        let frame = place(button, 380.0, 560.0, SCREEN);
        assert!((frame.x - (1360.0 - GAP - 380.0)).abs() < 1e-9);
        // The center lines up, but the panel stays on the screen.
        assert!(frame.y.abs() < 1e-9);
    }

    #[test]
    fn a_button_at_the_left_edge_opens_to_the_right() {
        let button = Rect::new(20.0, 400.0, 64.0, 64.0);
        let frame = place(button, 240.0, 64.0, SCREEN);
        assert!((frame.x - (84.0 + GAP)).abs() < 1e-9);
        assert!((frame.y - 400.0).abs() < 1e-9);
    }

    #[test]
    fn a_narrow_screen_puts_the_panel_above_or_below() {
        let narrow = Rect::new(0.0, 0.0, 500.0, 900.0);
        let button = Rect::new(218.0, 20.0, 64.0, 64.0);
        let frame = place(button, 380.0, 500.0, narrow);
        assert!((frame.y - (84.0 + GAP)).abs() < 1e-9);
        assert!((frame.x - 60.0).abs() < 1e-9);
    }

    #[test]
    fn a_panel_never_leaves_the_visible_frame() {
        let small = Rect::new(0.0, 25.0, 300.0, 300.0);
        let button = Rect::new(100.0, 100.0, 64.0, 64.0);
        let frame = place(button, 380.0, 560.0, small);
        assert!(frame.x >= small.x && frame.y >= small.y);
        assert!(frame.x + frame.width <= 300.0 + 1e-9);
        assert!(frame.y + frame.height <= 325.0 + 1e-9);
    }
}
