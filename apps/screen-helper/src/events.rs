//! The real mouse: it posts events with Core Graphics. They work only if the
//! user gave this program the Accessibility permission. The program never asks.

use std::path::Path;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{
    CGEvent, CGEventTapLocation, CGEventType, CGMouseButton, CGPreflightPostEventAccess,
    CGPreflightScreenCaptureAccess, CGScrollEventUnit,
};

use crate::{Point, Sink, Window, windows};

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

    fn window(&self) -> Option<Window> {
        windows::front_chrome()
    }

    fn capture(&mut self, window: Window, path: &Path) -> Result<(), String> {
        // Without the permission `screencapture` writes a picture with no window.
        if !CGPreflightScreenCaptureAccess() {
            return Err("no screen recording permission".to_owned());
        }
        let shot = path.with_extension("raw.png");
        let id = window.id.to_string();
        let out = shot.to_string_lossy().into_owned();
        // -o: no shadow, -x: no sound, -l: this window only.
        run(SCREENCAPTURE, &["-x", "-o", "-t", "png", "-l", &id, &out])?;
        let height = window.rect.height.to_string();
        let width = window.rect.width.to_string();
        let target = path.to_string_lossy().into_owned();
        let resized = run(SIPS, &["-z", &height, &width, &out, "--out", &target]);
        drop(std::fs::remove_file(&shot));
        resized
    }

    fn status(&self) -> String {
        format!(
            "access={} screen={}",
            yes(CGPreflightPostEventAccess()),
            yes(CGPreflightScreenCaptureAccess())
        )
    }
}

/// The tools that make the picture. `screencapture` takes the window by its
/// number, and its pixels follow the display. `sips` brings them to points,
/// which is what the model reads. Both run as children of the helper, so the
/// Screen Recording permission of the helper covers them.
const SCREENCAPTURE: &str = "/usr/sbin/screencapture";
const SIPS: &str = "/usr/bin/sips";

fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    out.status
        .success()
        .then_some(())
        .ok_or_else(|| format!("{program} failed"))
}

const fn yes(flag: bool) -> &'static str {
    if flag { "yes" } else { "no" }
}
