//! The thin progress ring around the play button while a note plays: a
//! faint track and an accent arc that grows clockwise from the top.
#![expect(
    unsafe_code,
    reason = "CGPath building is bound as unsafe, for its transform pointer"
)]

use core::f64::consts::{FRAC_PI_2, TAU};
use core::ptr::null;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSColor, NSView};
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CAShapeLayer;

/// The width of the ring's line.
const LINE: f64 = 2.0;

/// A ring view and its arc layer.
#[derive(Debug)]
pub(crate) struct Ring {
    pub(crate) view: Retained<NSView>,
    arc: Retained<CAShapeLayer>,
    track: Retained<CAShapeLayer>,
}

impl Ring {
    /// A ring `side` points square, at 0 %.
    pub(crate) fn new(mtm: MainThreadMarker, side: f64) -> Self {
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(side, side));
        let view = NSView::initWithFrame(NSView::alloc(mtm), frame);
        view.setWantsLayer(true);
        let center = side / 2.0;
        let radius = center - LINE / 2.0;
        let path = CGMutablePath::new();
        // The arc starts at the top and runs clockwise. The layer is not
        // flipped, so clockwise is as it looks.
        let (top, end) = (FRAC_PI_2, FRAC_PI_2 - TAU);
        let (c, r) = (center, radius);
        // SAFETY: the path is new and valid, and a null transform means none.
        unsafe { CGMutablePath::add_arc(Some(&path), null(), c, c, r, top, end, true) };
        let shape = |stroke_end: f64| {
            let layer = CAShapeLayer::new();
            layer.setFrame(frame);
            layer.setPath(Some(&path));
            layer.setFillColor(None);
            layer.setLineWidth(LINE);
            layer.setLineCap(round_cap());
            layer.setStrokeEnd(stroke_end);
            layer
        };
        let track = shape(1.0);
        let arc = shape(0.0);
        if let Some(host) = view.layer() {
            host.addSublayer(&track);
            host.addSublayer(&arc);
        }
        let ring = Self { view, arc, track };
        ring.paint();
        ring
    }

    /// Takes the colors again, such as after a change of light or dark mode.
    pub(crate) fn paint(&self) {
        let accent = NSColor::controlAccentColor().CGColor();
        let track = NSColor::tertiaryLabelColor().CGColor();
        self.arc.setStrokeColor(Some(&accent));
        self.track.setStrokeColor(Some(&track));
    }

    /// Shows `share` of the ring, from 0 to 1.
    pub(crate) fn set_share(&self, share: f64) {
        self.arc.setStrokeEnd(share.clamp(0.0, 1.0));
    }

    /// The share of the ring that shows.
    pub(crate) fn share(&self) -> f64 {
        self.arc.strokeEnd()
    }
}

/// The round line cap.
fn round_cap() -> &'static objc2_quartz_core::CAShapeLayerLineCap {
    // SAFETY: the constant is a line cap, which Core Animation defines.
    unsafe { objc2_quartz_core::kCALineCapRound }
}
