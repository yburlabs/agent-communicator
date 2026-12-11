//! The real mouse: it posts events with Core Graphics. They work only if the
//! user gave this program the Accessibility permission. The program never asks.

use std::thread::sleep;
use std::time::Duration;

use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{
    CGEvent, CGEventTapLocation, CGEventType, CGMouseButton, CGPreflightPostEventAccess,
    CGPreflightScreenCaptureAccess, CGScrollEventUnit,
};

use crate::{Point, Sink};

/// The pause between the events of one click, so an app sees a real press.
const PRESS: Duration = Duration::from_millis(40);

/// The mouse of this Mac.
#[derive(Default)]
pub(crate) struct System {
    down: Option<CGPoint>,
}

fn cg(at: Point) -> CGPoint {
    CGPoint {
        x: f64::from(at.x),
        y: f64::from(at.y),
    }
}

fn post(kind: CGEventType, at: CGPoint) -> Result<(), String> {
    let event = CGEvent::new_mouse_event(None, kind, at, CGMouseButton::Left)
        .ok_or_else(|| "no event".to_owned())?;
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
    Ok(())
}

impl Sink for System {
    fn click(&mut self, at: Point) -> Result<(), String> {
        if !CGPreflightPostEventAccess() {
            return Err("no accessibility permission".to_owned());
        }
        let at = cg(at);
        post(CGEventType::MouseMoved, at)?;
        sleep(PRESS);
        self.down = Some(at);
        post(CGEventType::LeftMouseDown, at)?;
        sleep(PRESS);
        post(CGEventType::LeftMouseUp, at)?;
        self.down = None;
        Ok(())
    }

    fn scroll(&mut self, at: Point, lines: i32) -> Result<(), String> {
        if !CGPreflightPostEventAccess() {
            return Err("no accessibility permission".to_owned());
        }
        post(CGEventType::MouseMoved, cg(at))?;
        let event = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Line, 1, lines, 0, 0)
            .ok_or_else(|| "no event".to_owned())?;
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
        Ok(())
    }

    fn release(&mut self) {
        if let Some(at) = self.down.take() {
            // A failure here has no one to tell: the helper is ending.
            drop(post(CGEventType::LeftMouseUp, at));
        }
    }

    fn status(&self) -> String {
        format!(
            "access={} screen={}",
            yes(CGPreflightPostEventAccess()),
            yes(CGPreflightScreenCaptureAccess())
        )
    }
}

const fn yes(flag: bool) -> &'static str {
    if flag { "yes" } else { "no" }
}
