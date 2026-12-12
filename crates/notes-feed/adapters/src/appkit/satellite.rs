//! The satellite: a small glass orb with the feed's mark, which circles the
//! button and takes its pulses.
//!
//! The orbit is one Core Animation keyframe animation on the orb's layer, so
//! the render server moves it and the app's thread stays idle. The arm of
//! the pulses turns with it, in the same transaction. The window holds the
//! whole path and lets every click through, except while the pointer rests
//! on the orb.
#![expect(
    unsafe_code,
    reason = "CGPath building, the presentation layer and CA keys are bound as unsafe"
)]

use core::cell::Cell;
use core::f64::consts::TAU;
use core::ptr::null;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAutoresizingMaskOptions, NSBackingStoreType, NSBox, NSBoxType, NSColor,
    NSFloatingWindowLevel, NSFont, NSFontWeightSemibold, NSGlassEffectView, NSGlassEffectViewStyle,
    NSPanel, NSTextAlignment, NSTextField, NSTitlePosition, NSView, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, ns_string};
use objc2_quartz_core::{CAKeyframeAnimation, CAMediaTiming, CATransaction, kCAAnimationPaced};

use notes_feed::{ORBIT_SECONDS, Orbit, Rect, bounce};

use super::art::SatelliteArt;
use super::draw::point;
use super::widgets::ns;

/// The key of the orbit animation on the orb's layer.
const ORBIT_KEY: &str = "orbit";
/// The keyframes of one swing of an orb that bounces off a screen edge.
const BOUNCE_STEPS: usize = 97;

/// The satellite window and its orb.
#[derive(Debug)]
pub(crate) struct Satellite {
    window: Retained<NSPanel>,
    orb: Retained<NSView>,
    glass: Retained<NSGlassEffectView>,
    solid: Retained<NSBox>,
    count: Retained<NSTextField>,
    /// A screen-like backdrop and the button's place, drawn only in
    /// snapshots.
    backdrop: Retained<NSBox>,
    stand_in: Retained<NSBox>,
    orbit: Cell<Orbit>,
    angle: Cell<f64>,
    orbiting: Cell<bool>,
    /// The orb swings on an arc and turns back at the screen's edges.
    bouncing: Cell<bool>,
    /// The mark in the orb, and the pulses around the button.
    art: SatelliteArt,
}

impl Satellite {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(120.0, 120.0));
        let window = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            frame,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: the satellite owns the window, so AppKit must not free it on close.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        // A window shadow would follow the moving orb on every frame.
        window.setHasShadow(false);
        // One level above the button, so a pulse shows over the button's
        // glass as it leaves the figure.
        window.setLevel(NSFloatingWindowLevel + 1);
        window.setIgnoresMouseEvents(true);
        window.setAcceptsMouseMovedEvents(true);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        let host = NSView::initWithFrame(NSView::alloc(mtm), frame);
        host.setWantsLayer(true);
        window.setContentView(Some(&host));

        let backdrop = circle_box(mtm, &NSColor::underPageBackgroundColor());
        backdrop.setFrame(frame);
        backdrop.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        backdrop.setHidden(true);
        host.addSubview(&backdrop);
        let stand_in = circle_box(mtm, &glass_stand_in());
        stand_in.setHidden(true);
        host.addSubview(&stand_in);

        let side = NSRect::new(NSPoint::ZERO, NSSize::new(21.0, 21.0));
        let orb = NSView::initWithFrame(NSView::alloc(mtm), side);
        orb.setWantsLayer(true);
        let glass = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), side);
        // The clear glass of the button at rest, and the same alpha.
        glass.setStyle(NSGlassEffectViewStyle::Clear);
        glass.setAlphaValue(GLASS_ALPHA);
        let solid = circle_box(mtm, &glass_stand_in());
        solid.setHidden(true);
        let layers: [&NSView; 2] = [&solid, &glass];
        for layer_view in layers {
            layer_view.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            layer_view.setFrame(side);
            orb.addSubview(layer_view);
        }
        let art = SatelliteArt::new(mtm, &orb, &host);
        orb.addSubview(art.art_view());
        let count = NSTextField::labelWithString(&ns(""), mtm);
        count.setAlignment(NSTextAlignment::Center);
        // SAFETY: the weight is a constant that AppKit defines.
        let weight = unsafe { NSFontWeightSemibold };
        count.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
            11.0, weight,
        )));
        count.setTextColor(Some(&NSColor::labelColor()));
        // The orb shows no number: the count is its tooltip and its label.
        count.setHidden(true);
        orb.addSubview(&count);
        host.addSubview(art.effects_view());
        host.addSubview(&orb);
        orb.setAccessibilityElement(true);
        orb.setAccessibilityLabel(Some(&ns(notes_feed::FEED_MARK.name)));
        Self {
            window,
            orb,
            glass,
            solid,
            count,
            backdrop,
            stand_in,
            orbit: Cell::new(Orbit::around(Rect::new(0.0, 0.0, 64.0, 64.0))),
            angle: Cell::new(0.0),
            orbiting: Cell::new(false),
            bouncing: Cell::new(false),
            art,
        }
    }

    /// The mark and the pulses.
    pub(crate) const fn art(&self) -> &SatelliteArt {
        &self.art
    }

    /// Tells if the satellite is on screen.
    pub(crate) fn is_shown(&self) -> bool {
        self.window.isVisible()
    }

    /// Sets the path around `button` and parks the orb at `angle`.
    pub(crate) fn place(&self, button: Rect, angle: f64) {
        self.stop_orbit();
        let orbit = Orbit::around(button);
        self.orbit.set(orbit);
        let bounds = orbit.bounds();
        self.window.setFrame_display(rect(bounds), false);
        let local = |frame: Rect| {
            NSRect::new(
                NSPoint::new(frame.x - bounds.x, frame.y - bounds.y),
                NSSize::new(frame.width, frame.height),
            )
        };
        self.stand_in.setFrame(local(button));
        self.stand_in
            .setCornerRadius(button.width.min(button.height) / 2.0);
        let side = orbit.orb;
        self.glass.setCornerRadius(side / 2.0);
        self.solid.setCornerRadius(side / 2.0);
        self.orb.setFrameSize(NSSize::new(side, side));
        self.art.lay_out(side);
        self.art
            .show_planet(local(button), !self.stand_in.isHidden());
        let text_height = 14.0;
        self.count.setFrame(NSRect::new(
            NSPoint::new(0.0, (side - text_height) / 2.0),
            NSSize::new(side, text_height),
        ));
        self.park(angle);
    }

    /// Follows the button to `button` on `screen`. An orb that circles
    /// the whole way keeps circling: its path is in the window's own points,
    /// so the window moves and the path moves with it. An orb near an edge
    /// starts its swing again from where it shows. A resting orb parks again
    /// at `angle`.
    pub(crate) fn follow(&self, button: Rect, angle: f64, screen: Rect) {
        let orbit = Orbit::around(button);
        if !self.orbiting.get() || (orbit.orb - self.orbit.get().orb).abs() >= 0.01 {
            self.place(button, angle);
            return;
        }
        let shown = self.shown_angle().unwrap_or_else(|| self.angle.get());
        let whole = orbit.fits(screen, shown) && orbit.free_arc(screen, shown).is_none();
        if whole && !self.bouncing.get() {
            self.orbit.set(orbit);
            let bounds = orbit.bounds();
            self.window.setFrameOrigin(NSPoint::new(bounds.x, bounds.y));
            return;
        }
        let from = if orbit.fits(screen, shown) {
            shown
        } else {
            angle
        };
        self.place(button, from);
        self.start_orbit(screen);
    }

    /// Puts the orb at `angle` on the path, with no animation.
    fn park(&self, angle: f64) {
        self.angle.set(angle.rem_euclid(TAU));
        let bounds = self.orbit.get().bounds();
        let at = self.orbit.get().orb_at(angle);
        let orb = NSRect::new(
            NSPoint::new(at.x - bounds.x, at.y - bounds.y),
            NSSize::new(at.width, at.height),
        );
        self.orb.setFrame(orb);
        self.art.aim(self.stand_in.frame(), orb);
    }

    /// The orb's frame on the screen, where it rests now.
    pub(crate) fn orb_frame(&self) -> Rect {
        self.orbit.get().orb_at(self.angle.get())
    }

    /// Sets the count in the orb, and the newest title as its tooltip.
    pub(crate) fn set_text(&self, badge: &str, title: &str, label: &str) {
        self.count.setStringValue(&ns(badge));
        let size = if badge.len() > 2 { 8.5 } else { 11.0 };
        // SAFETY: the weight is a constant that AppKit defines.
        let weight = unsafe { NSFontWeightSemibold };
        self.count
            .setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
                size, weight,
            )));
        self.orb.setToolTip(Some(&ns(title)));
        self.orb.setAccessibilityLabel(Some(&ns(label)));
    }

    /// Starts to circle the button from where the orb rests: one turn in
    /// [`ORBIT_SECONDS`], counterclockwise, again and again. Where the path
    /// would leave `screen`, the orb swings on the part that stays on it and
    /// turns back softly at each edge, so it never leaves the screen.
    pub(crate) fn start_orbit(&self, screen: Rect) {
        if self.orbiting.get() {
            return;
        }
        let Some(layer) = self.orb.layer() else {
            return;
        };
        let orbit = self.orbit.get();
        let bounds = orbit.bounds();
        let anchor = layer.anchorPoint();
        // The layer's position is its anchor point, not its center.
        let shift_x = (anchor.x - 0.5) * orbit.orb;
        let shift_y = (anchor.y - 0.5) * orbit.orb;
        let (cx, cy) = (
            orbit.center_x - bounds.x + shift_x,
            orbit.center_y - bounds.y + shift_y,
        );
        let (start, end, r) = (self.angle.get(), self.angle.get() + TAU, orbit.radius);
        if let Some(arc) = orbit.free_arc(screen, start) {
            let (angles, seconds) = bounce(arc, start, BOUNCE_STEPS);
            let points: Vec<_> = angles
                .iter()
                .map(|angle| {
                    let (sin, cos) = angle.sin_cos();
                    point(r.mul_add(cos, cx), r.mul_add(sin, cy))
                })
                .collect();
            let animation = CAKeyframeAnimation::animationWithKeyPath(Some(ns_string!("position")));
            // SAFETY: a position takes point values.
            unsafe { animation.setValues(Some(&NSArray::from_retained_slice(&points))) };
            animation.setDuration(seconds);
            animation.setRepeatCount(f32::INFINITY);
            CATransaction::begin();
            layer.addAnimation_forKey(&animation, Some(&ns(ORBIT_KEY)));
            let turns: Vec<f64> = angles.iter().map(|angle| angle - start).collect();
            self.art.swing(&turns, seconds);
            CATransaction::commit();
            self.orbiting.set(true);
            self.bouncing.set(true);
            return;
        }
        let path = CGMutablePath::new();
        // SAFETY: the path is new and valid, and a null transform means none.
        unsafe { CGMutablePath::add_arc(Some(&path), null(), cx, cy, r, start, end, false) };
        let animation = CAKeyframeAnimation::animationWithKeyPath(Some(ns_string!("position")));
        animation.setPath(Some(&path));
        // SAFETY: the constant is a calculation mode that Core Animation defines.
        animation.setCalculationMode(unsafe { kCAAnimationPaced });
        animation.setDuration(ORBIT_SECONDS);
        animation.setRepeatCount(f32::INFINITY);
        // One transaction starts the orbit and the turn of the pulses' arm,
        // so a pulse on its way always meets the orb.
        CATransaction::begin();
        layer.addAnimation_forKey(&animation, Some(&ns(ORBIT_KEY)));
        self.art.turn();
        CATransaction::commit();
        self.orbiting.set(true);
        self.bouncing.set(false);
    }

    /// Stops the orbit and keeps the orb where it is on the screen now, so
    /// the pointer can catch it.
    pub(crate) fn freeze(&self) {
        if !self.orbiting.get() {
            return;
        }
        let angle = self.shown_angle().unwrap_or_else(|| self.angle.get());
        self.stop_orbit();
        self.park(angle);
    }

    /// The angle where the render server shows the orb now.
    fn shown_angle(&self) -> Option<f64> {
        let layer = self.orb.layer()?;
        // SAFETY: the layer is in a window, so its presentation copy is valid
        // to read on the main thread.
        let shown = unsafe { layer.presentationLayer() }?;
        let orbit = self.orbit.get();
        let bounds = orbit.bounds();
        let position = shown.position();
        let anchor = shown.anchorPoint();
        let x = (0.5 - anchor.x).mul_add(orbit.orb, position.x) + bounds.x;
        let y = (0.5 - anchor.y).mul_add(orbit.orb, position.y) + bounds.y;
        Some(orbit.angle_of(x, y))
    }

    fn stop_orbit(&self) {
        if let Some(layer) = self.orb.layer() {
            layer.removeAnimationForKey(&ns(ORBIT_KEY));
        }
        self.art.stop_turn();
        self.orbiting.set(false);
        self.bouncing.set(false);
    }

    /// Tells if the orb circles the button now.
    pub(crate) const fn is_orbiting(&self) -> bool {
        self.orbiting.get()
    }

    /// Lets clicks reach the orb (`true`) or pass through the window.
    pub(crate) fn accept_mouse(&self, accept: bool) {
        self.window.setIgnoresMouseEvents(!accept);
    }

    pub(crate) fn window(&self) -> &NSPanel {
        &self.window
    }

    /// Shows the satellite with `alpha`, in front of other windows.
    pub(crate) fn show(&self, alpha: f64) {
        self.window.setAlphaValue(alpha);
        self.window.orderFrontRegardless();
        self.art.start_beat();
    }

    pub(crate) fn hide(&self) {
        self.stop_orbit();
        self.art.stop_beat();
        self.accept_mouse(false);
        self.window.orderOut(None);
    }

    /// Draws a solid orb and a stand-in for the button, for snapshots: the
    /// glass does not draw offscreen.
    pub(crate) fn use_solid(&self, solid: bool) {
        self.art.show_planet(self.stand_in.frame(), solid);
        // A box in the orb does not draw offscreen; a layer does.
        self.art.set_backing(solid.then(glass_stand_in).as_deref());
        self.solid.setHidden(!solid);
        self.glass.setHidden(solid);
        self.stand_in.setHidden(!solid);
        self.backdrop.setHidden(!solid);
    }

    /// The content view, to draw it into a file.
    pub(crate) fn content(&self) -> Option<Retained<NSView>> {
        self.window.contentView()
    }

    /// The count that the orb shows.
    pub(crate) fn badge(&self) -> String {
        self.count.stringValue().to_string()
    }
}

/// A frame in `AppKit` from a core rectangle.
const fn rect(frame: Rect) -> NSRect {
    NSRect::new(
        NSPoint::new(frame.x, frame.y),
        NSSize::new(frame.width, frame.height),
    )
}

/// The alpha of the clear glass, as the button has at rest.
const GLASS_ALPHA: f64 = 0.6;

/// The fill that stands in for the clear glass over a desktop, in
/// snapshots: the glass does not draw offscreen.
fn glass_stand_in() -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(0.11, 0.11, 0.13, 0.82)
}

/// A round box filled with `color`.
fn circle_box(mtm: MainThreadMarker, color: &NSColor) -> Retained<NSBox> {
    let circle = NSBox::new(mtm);
    circle.setBoxType(NSBoxType::Custom);
    circle.setTitlePosition(NSTitlePosition::NoTitle);
    circle.setBorderWidth(0.0);
    circle.setFillColor(color);
    circle.setContentViewMargins(NSSize::ZERO);
    circle
}
