//! The art of the satellite: a still mark on the button's tint, and the
//! pulses that flow from the button into it.
//!
//! - The orb holds the tint (a gradient of the button's colors at rest), a
//!   glow, a landing ring, the mark and the amber dot. The mark never moves.
//! - The window holds the arm: a layer that turns about the button's middle
//!   with the orb, so a pulse on its way always reaches the orb.
//! - The beat is one group of repeating keyframe animations on the pulse
//!   line, the ring, the glow and the tint, all added at once, so they stay
//!   in step. The render server runs them; the app runs no timer.
//! - Every value comes from a curve of `notes_feed` core, so a snapshot
//!   draws any frame as still values.
//! - Under Reduce Motion nothing moves: no beat, no turn and no pulse. A
//!   signal is a short tint of the mark.
#![expect(
    unsafe_code,
    reason = "CGPath building, CA values and the completion block are bound as unsafe"
)]

use core::cell::{Cell, RefCell};
use core::f64::consts::TAU;
use core::ptr::null;
use std::rc::Rc;

use block2::RcBlock;
use objc2::Message as _;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSColor, NSView};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGColor, CGMutablePath, CGPath};
use objc2_foundation::{NSArray, NSNumber, NSPoint, NSRect, NSSize, NSString, ns_string};
use objc2_quartz_core::{
    CAAnimation, CAAnimationGroup, CABasicAnimation, CAFrameRateRange, CAGradientLayer,
    CAKeyframeAnimation, CALayer, CAMediaTiming, CAShapeLayer, CATransaction, kCAFillModeForwards,
    kCALineCapRound, kCALineJoinRound,
};

use notes_feed::{
    BLOOM_SECONDS, FEED_MARK, HEARD_SECONDS, MARK_SHARE, Mood, ORBIT_SECONDS, PULSE_SECONDS,
    SETTLE_SECONDS, beat_seconds, bloom, breath, hue_shift, landing, murmur, samples, settle,
    travel,
};
use notes_feed_contract::SatelliteLook;

/// The key of the beat's animations, on each layer of the beat.
const BEAT_KEY: &str = "beat";
/// The key of the sway of the tint's gradient.
const SWAY_KEY: &str = "sway";
/// The key of the arm's turn with the orbit.
const TURN_KEY: &str = "turn";
/// The keyframes of each motion.
const STEPS: usize = 32;
/// The points of a lit part of a pulse's path. Every part has as many, so
/// one morphs into the next.
const SEGMENT_POINTS: usize = 16;
/// The frame rate of the beat: enough for a smooth flight, and little
/// work for the render server.
const BEAT_RATE: f32 = 30.0;
/// The width of a pulse line, of a faint one and of the landing ring, in
/// points.
const PULSE_WIDTH: f64 = 2.2;
const MURMUR_WIDTH: f64 = 1.1;
const RING_WIDTH: f64 = 1.5;
/// Where a pulse leaves the button: the edge of its figure, as a share of
/// the button's radius.
const FIGURE_EDGE: f64 = 0.8;
/// The thinnest mark line, in points.
const MIN_LINE: f64 = 1.2;
/// The side of the amber dot, in points.
const DOT_SIDE: f64 = 5.0;
/// How far the tint's gradient sways each way, in degrees, over 4 beats.
const SWAY_DEG: f64 = 30.0;

fn object<T: objc2::Message>(value: Retained<T>) -> Retained<AnyObject> {
    // SAFETY: every Objective-C object is an AnyObject.
    unsafe { Retained::cast_unchecked(value) }
}

fn path_object(path: &CGPath) -> Retained<AnyObject> {
    let object: &AnyObject = path.as_ref();
    object.retain()
}

fn number(value: f64) -> Retained<AnyObject> {
    object(NSNumber::new_f64(value))
}

fn point(x: f64, y: f64) -> Retained<AnyObject> {
    // SAFETY: the value boxes a plain point.
    object(unsafe { objc2_foundation::NSValue::valueWithPoint(NSPoint::new(x, y)) })
}

fn color_object(color: &CGColor) -> Retained<AnyObject> {
    let object: &AnyObject = color.as_ref();
    object.retain()
}

/// An sRGB color.
type Rgb = (f64, f64, f64);

/// The mix of `from` and `to`: `share` 0 is `from`, 1 is `to`.
fn mix(from: Rgb, to: Rgb, share: f64) -> Rgb {
    let share = share.clamp(0.0, 1.0);
    let part = |a: f64, b: f64| (b - a).mul_add(share, a);
    (part(from.0, to.0), part(from.1, to.1), part(from.2, to.2))
}

/// A `CGColor` of `rgb` with `alpha`.
fn cg((r, g, b): Rgb, alpha: f64) -> Retained<CGColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, alpha.clamp(0.0, 1.0)).CGColor()
}

/// The sRGB parts of `color`, or white.
fn parts(color: &NSColor) -> Rgb {
    color
        .colorUsingColorSpace(&objc2_app_kit::NSColorSpace::sRGBColorSpace())
        .map_or((1.0, 1.0, 1.0), |color| {
            (
                color.redComponent(),
                color.greenComponent(),
                color.blueComponent(),
            )
        })
}

/// A color of the tint, made lighter so a thin line of it shows on glass.
fn light(color: Rgb) -> Rgb {
    mix(color, (1.0, 1.0, 1.0), 0.4)
}

/// The ring of a landing: lighter than its glow, so it shows on it.
fn ring_color(color: Rgb) -> Rgb {
    mix(color, (1.0, 1.0, 1.0), 0.6)
}

/// A circle of `radius` around the middle of a square of `side`.
fn ring_path(side: f64, radius: f64) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    let center = side / 2.0;
    // SAFETY: the path is new and valid, and a null transform means none.
    unsafe {
        CGMutablePath::add_arc(
            Some(&path),
            null(),
            center,
            center,
            radius.max(0.0),
            0.0,
            TAU,
            false,
        );
    };
    path
}

/// A closed path through `points` of the unit circle, in a square of `side`.
fn figure_path(points: &[(f64, f64)], side: f64) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    let (center, radius) = (side / 2.0, 0.9 * side / 2.0);
    for (index, &(x, y)) in points.iter().enumerate() {
        let (px, py) = (x.mul_add(radius, center), y.mul_add(radius, center));
        // SAFETY: the transform is null, so the point is used as it is.
        unsafe {
            if index == 0 {
                CGMutablePath::move_to_point(Some(&path), null(), px, py);
            } else {
                CGMutablePath::add_line_to_point(Some(&path), null(), px, py);
            }
        };
    }
    if !points.is_empty() {
        CGMutablePath::close_subpath(Some(&path));
    }
    path
}

/// The mark's strokes in an orb of `side`.
fn mark_path(side: f64) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    let (center, radius) = (side / 2.0, MARK_SHARE * side / 2.0);
    for [(ax, ay), (bx, by)] in FEED_MARK.strokes {
        // SAFETY: the transform is null, so the points are used as they are.
        unsafe {
            CGMutablePath::move_to_point(
                Some(&path),
                null(),
                ax.mul_add(radius, center),
                ay.mul_add(radius, center),
            );
            CGMutablePath::add_line_to_point(
                Some(&path),
                null(),
                bx.mul_add(radius, center),
                by.mul_add(radius, center),
            );
        };
    }
    path
}

/// The point at `t` on the quad curve `[start, control, end]`.
fn on_quad([(ax, ay), (bx, by), (cx, cy)]: [(f64, f64); 3], t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    (
        (t * t).mul_add(cx, (2.0 * u * t).mul_add(bx, u * u * ax)),
        (t * t).mul_add(cy, (2.0 * u * t).mul_add(by, u * u * ay)),
    )
}

/// The part of `curve` from `tail` to `head`, as shares of it, in
/// [`SEGMENT_POINTS`] points.
fn segment(curve: [(f64, f64); 3], tail: f64, head: f64) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    let last = SEGMENT_POINTS - 1;
    for index in 0..SEGMENT_POINTS {
        let share = f64::from(u32::try_from(index).unwrap_or(0))
            / f64::from(u32::try_from(last).unwrap_or(1));
        let (x, y) = on_quad(curve, (head - tail).mul_add(share, tail));
        // SAFETY: the transform is null, so the point is used as it is.
        unsafe {
            if index == 0 {
                CGMutablePath::move_to_point(Some(&path), null(), x, y);
            } else {
                CGMutablePath::add_line_to_point(Some(&path), null(), x, y);
            }
        };
    }
    path
}

/// The flight of a pulse: from the edge of the button's figure toward the
/// middle of the orb, with a small arc, to the edge of the mark.
fn pulse_curve(button: NSRect, orb: NSRect) -> [(f64, f64); 3] {
    let (bx, by) = middle(button);
    let (ox, oy) = middle(orb);
    let (dx, dy) = (ox - bx, oy - by);
    let length = dx.hypot(dy).max(1.0);
    let (ux, uy) = (dx / length, dy / length);
    let leave = FIGURE_EDGE * button.size.width / 2.0;
    let arrive = MARK_SHARE * orb.size.width / 2.0;
    let start = (ux.mul_add(leave, bx), uy.mul_add(leave, by));
    let end = (ux.mul_add(-arrive, ox), uy.mul_add(-arrive, oy));
    // The line arcs, as a thrown thing does, so the short way between the
    // button and the orb still shows a flight.
    let bend = 0.5 * (length - leave - arrive).max(0.0);
    let control = (
        uy.mul_add(-bend, f64::midpoint(start.0, end.0)),
        ux.mul_add(bend, f64::midpoint(start.1, end.1)),
    );
    [start, control, end]
}

fn middle(rect: NSRect) -> (f64, f64) {
    (
        rect.origin.x + rect.size.width / 2.0,
        rect.origin.y + rect.size.height / 2.0,
    )
}

/// The start and end points of a gradient at `degrees`, 0 up, in the unit
/// square.
fn gradient_points(degrees: f64) -> ((f64, f64), (f64, f64)) {
    let (dx, dy) = (
        degrees.to_radians().sin() / 2.0,
        degrees.to_radians().cos() / 2.0,
    );
    ((0.5 - dx, 0.5 - dy), (0.5 + dx, 0.5 + dy))
}

/// A keyframe animation of `key` through `values`, in `seconds`.
fn keyframes(
    key: &NSString,
    values: &[Retained<AnyObject>],
    seconds: f64,
) -> Retained<CAAnimation> {
    let animation = CAKeyframeAnimation::animationWithKeyPath(Some(key));
    // SAFETY: each caller gives values of the type that its key path takes.
    unsafe { animation.setValues(Some(&NSArray::from_retained_slice(values))) };
    animation.setDuration(seconds);
    Retained::into_super(Retained::into_super(animation))
}

/// Repeats `animation` until it is removed, at the beat's frame rate. A
/// session with no screen completes animations at once, so it stays.
fn forever(animation: &CAAnimation) {
    animation.setRepeatCount(f32::INFINITY);
    animation.setRemovedOnCompletion(false);
    animation.setPreferredFrameRateRange(CAFrameRateRange {
        minimum: BEAT_RATE / 2.0,
        maximum: BEAT_RATE,
        preferred: BEAT_RATE,
    });
}

/// Runs `parts` together on `layer` once, in `seconds`.
fn group(layer: &CALayer, key: &NSString, parts: &[Retained<CAAnimation>], seconds: f64) {
    let group = CAAnimationGroup::animation();
    group.setAnimations(Some(&NSArray::from_retained_slice(parts)));
    group.setDuration(seconds);
    group.setFillMode(
        // SAFETY: the fill mode is a constant that Core Animation defines.
        unsafe { kCAFillModeForwards },
    );
    group.setRemovedOnCompletion(false);
    layer.addAnimation_forKey(&group, Some(key));
}

/// Sets model values with no implicit animation.
fn quietly(change: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    change();
    CATransaction::commit();
}

/// A line layer with round ends and no fill.
fn line_layer(width: f64) -> Retained<CAShapeLayer> {
    let layer = CAShapeLayer::new();
    quietly(|| {
        layer.setFillColor(None);
        layer.setLineWidth(width);
        // SAFETY: the join and the cap are constants that Core Animation defines.
        unsafe {
            layer.setLineJoin(kCALineJoinRound);
            layer.setLineCap(kCALineCapRound);
        };
        layer.setStrokeColor(None);
    });
    layer
}

/// One frame of a motion, for a snapshot.
#[derive(Debug, Clone)]
pub(crate) enum Pose {
    /// The beat at progress 0 to 1: a pulse on its way, then its landing.
    Beat(f64),
    /// A faint pulse at progress 0 to 1.
    Heard(f64),
    /// A bloom at progress 0 to 1, in the note's color.
    Bloom(f64, Retained<NSColor>),
    /// A settle at progress 0 to 1.
    Settle(f64),
}

/// The art of the orb, and the arm of the pulses around the button.
#[derive(Debug)]
pub(crate) struct SatelliteArt {
    /// In the orb, above the glass.
    art: Retained<NSView>,
    /// The fill that stands in for the glass in snapshots, under the tint.
    backing: Retained<CALayer>,
    /// The button's colors over the glass.
    tint: Retained<CAGradientLayer>,
    glow: Retained<CALayer>,
    ring: Retained<CAShapeLayer>,
    mark: Retained<CAShapeLayer>,
    dot: Retained<CALayer>,
    /// The whole window, below the orb.
    effects: Retained<NSView>,
    /// Turns about the button's middle with the orb.
    arm: Retained<CALayer>,
    /// The pulse of the beat.
    beam: Retained<CAShapeLayer>,
    /// The button's own figure, in the stand-in of the button: snapshots only.
    planet: Retained<CAShapeLayer>,
    look: RefCell<SatelliteLook>,
    mood: Cell<Mood>,
    still: Cell<bool>,
    side: Cell<f64>,
    /// The flight of a pulse, in the window's view.
    curve: Cell<[(f64, f64); 3]>,
    /// The satellite shows, so the beat runs unless the figure is still.
    beating: Cell<bool>,
    /// The one-shot motions that still play.
    motions: Rc<Cell<usize>>,
}

impl SatelliteArt {
    pub(crate) fn new(mtm: MainThreadMarker, orb: &NSView, host: &NSView) -> Self {
        let sizable = NSAutoresizingMaskOptions::ViewWidthSizable
            | NSAutoresizingMaskOptions::ViewHeightSizable;
        let art = NSView::initWithFrame(NSView::alloc(mtm), orb.bounds());
        art.setWantsLayer(true);
        art.setAutoresizingMask(sizable);
        let effects = NSView::initWithFrame(NSView::alloc(mtm), host.bounds());
        effects.setWantsLayer(true);
        effects.setAutoresizingMask(sizable);
        let backing = CALayer::new();
        backing.setHidden(true);
        let tint = CAGradientLayer::new();
        let glow = CALayer::new();
        let ring = line_layer(RING_WIDTH);
        let mark = line_layer(MIN_LINE);
        let dot = CALayer::new();
        dot.setBackgroundColor(Some(
            &NSColor::systemOrangeColor()
                .colorWithAlphaComponent(0.6)
                .CGColor(),
        ));
        dot.setHidden(true);
        let planet = line_layer(1.0);
        planet.setHidden(true);
        let arm = CALayer::new();
        let beam = line_layer(PULSE_WIDTH);
        arm.addSublayer(&beam);
        if let Some(layer) = effects.layer() {
            layer.addSublayer(&planet);
            layer.addSublayer(&arm);
        }
        if let Some(layer) = art.layer() {
            for part in [&*backing, &tint, &glow, &ring, &mark, &dot] {
                layer.addSublayer(part);
            }
        }
        Self {
            art,
            backing,
            tint,
            glow,
            ring,
            mark,
            dot,
            effects,
            arm,
            beam,
            planet,
            look: RefCell::new(SatelliteLook::default()),
            mood: Cell::new(Mood::Calm),
            still: Cell::new(false),
            side: Cell::new(orb.bounds().size.width),
            curve: Cell::new([(0.0, 0.0); 3]),
            beating: Cell::new(false),
            motions: Rc::new(Cell::new(0)),
        }
    }

    /// The view of the art, for the orb.
    pub(crate) fn art_view(&self) -> &NSView {
        &self.art
    }

    /// The view of the pulses, for the window.
    pub(crate) fn effects_view(&self) -> &NSView {
        &self.effects
    }

    /// Lays the layers out for an orb of `side` points.
    pub(crate) fn lay_out(&self, side: f64) {
        self.side.set(side);
        quietly(|| {
            let bounds = NSRect::new(NSPoint::ZERO, NSSize::new(side, side));
            let middle = NSPoint::new(side / 2.0, side / 2.0);
            for layer in [
                &*self.backing,
                &self.tint,
                &self.glow,
                &self.ring,
                &self.mark,
            ] {
                layer.setBounds(bounds);
                layer.setPosition(middle);
            }
            for layer in [&*self.backing, &self.tint, &self.glow] {
                layer.setCornerRadius(side / 2.0);
            }
            self.mark.setPath(Some(&mark_path(side)));
            self.dot
                .setBounds(NSRect::new(NSPoint::ZERO, NSSize::new(DOT_SIDE, DOT_SIDE)));
            self.dot.setCornerRadius(DOT_SIDE / 2.0);
            self.dot
                .setPosition(NSPoint::new(side - DOT_SIDE / 2.0, side - DOT_SIDE / 2.0));
        });
        self.paint();
        self.rest();
    }

    /// Takes the colors, the line and the tempo of the button's look.
    pub(crate) fn set_look(&self, look: SatelliteLook) {
        self.look.replace(look);
        self.paint();
        self.rest();
        self.restart();
    }

    /// The tint's color at `share` of its stops: 0 the first, 1 the last.
    fn stop(&self, share: f64) -> Rgb {
        let look = self.look.borrow();
        let colors = &look.colors;
        let Some(&first) = colors.first() else {
            return (0.55, 0.6, 0.95);
        };
        let spans = f64::from(u32::try_from(colors.len().saturating_sub(1)).unwrap_or(1));
        let at = share.clamp(0.0, 1.0) * spans;
        colors
            .windows(2)
            .zip(0u32..)
            .find_map(|(pair, index)| match pair {
                [below, above] if at <= f64::from(index) + 1.0 => {
                    Some(mix(*below, *above, at - f64::from(index)))
                }
                _ => None,
            })
            .unwrap_or(first)
    }

    /// The color of a pulse as it leaves the button, and as it lands: the
    /// ends of the button's lit gradient.
    fn pulse_colors(&self) -> (Rgb, Rgb) {
        let look = self.look.borrow();
        let ends = (look.pulse_colors.first(), look.pulse_colors.last());
        match ends {
            (Some(&from), Some(&to)) => (from, to),
            _ => (light(self.stop(0.0)), light(self.stop(1.0))),
        }
    }

    /// The tint's colors with `share` of its alpha.
    fn tint_colors(&self, share: f64) -> Retained<NSArray> {
        let alpha = (self.look.borrow().tint_alpha.max(0.18) * share).min(0.75);
        let colors: Vec<Retained<AnyObject>> = [0.0, 0.5, 1.0]
            .iter()
            .map(|&at| color_object(&cg(self.stop(at), alpha)))
            .collect();
        NSArray::from_retained_slice(&colors)
    }

    /// Paints the mark, its shadow and the tint, for the orb's size now.
    fn paint(&self) {
        let look = self.look.borrow().clone();
        let side = self.side.get();
        let mark_radius = MARK_SHARE * side / 2.0;
        let (shadow, shadow_alpha, blur) = look.shadow;
        let ((sx, sy), (ex, ey)) = gradient_points(look.angle_deg);
        quietly(|| {
            for layer in [&*self.mark, &self.planet] {
                layer.setShadowColor(Some(&cg(shadow, 1.0)));
                layer.setShadowOpacity(NSNumber::new_f64(shadow_alpha.clamp(0.0, 1.0)).as_f32());
                layer.setShadowOffset(NSSize::new(0.0, -0.5));
            }
            self.mark.setLineWidth((0.2 * mark_radius).max(MIN_LINE));
            self.mark.setShadowRadius((blur * side / 2.0).max(0.5));
            self.tint.setStartPoint(NSPoint::new(sx, sy));
            self.tint.setEndPoint(NSPoint::new(ex, ey));
            self.beam
                .setShadowColor(Some(&cg(self.pulse_colors().1, 1.0)));
            self.beam.setShadowOpacity(0.8);
            self.beam.setShadowRadius(2.0);
            self.beam.setShadowOffset(NSSize::ZERO);
        });
    }

    /// Puts every layer of the art at rest: no pulse, no ring, no glow.
    fn rest(&self) {
        let line = self.look.borrow().line;
        let trouble = !self.dot.isHidden();
        let colors = self.tint_colors(if self.still.get() { 1.0 } else { breath(0.0) });
        quietly(|| {
            self.beam.setPath(None);
            self.ring.setPath(None);
            self.glow.setBackgroundColor(None);
            self.mark
                .setStrokeColor(Some(&cg(line, if trouble { 0.55 } else { 1.0 })));
            // SAFETY: a gradient takes an array of CGColor values.
            unsafe { self.tint.setColors(Some(&colors)) };
        });
    }

    /// Fills the orb with `color` in place of the glass, for a snapshot, or
    /// takes the fill away.
    pub(crate) fn set_backing(&self, color: Option<&NSColor>) {
        quietly(|| {
            self.backing.setHidden(color.is_none());
            if let Some(color) = color {
                self.backing.setBackgroundColor(Some(&color.CGColor()));
            }
        });
    }

    /// Draws the button's own figure over `button`, for a snapshot.
    pub(crate) fn show_planet(&self, button: NSRect, shown: bool) {
        let look = self.look.borrow();
        let side = button.size.width;
        quietly(|| {
            self.planet.setHidden(!shown || look.planet.is_empty());
            self.planet.setFrame(button);
            self.planet.setPath(Some(&figure_path(&look.planet, side)));
            let radius = 0.9 * side / 2.0;
            self.planet
                .setLineWidth((look.planet_line_width * radius).max(1.0));
            self.planet.setStrokeColor(Some(&cg(look.line, 1.0)));
            self.planet
                .setShadowRadius((look.shadow.2 * radius).max(0.5));
        });
    }

    /// Aims the pulses from `button` at the orb at `orb`, both in the
    /// window's view: the arm turns about the button's middle.
    pub(crate) fn aim(&self, button: NSRect, orb: NSRect) {
        self.curve.set(pulse_curve(button, orb));
        let bounds = self.effects.bounds();
        let (cx, cy) = middle(button);
        quietly(|| {
            self.arm.setBounds(bounds);
            self.arm.setAnchorPoint(NSPoint::new(
                cx / bounds.size.width.max(1.0),
                cy / bounds.size.height.max(1.0),
            ));
            self.arm.setPosition(NSPoint::new(cx, cy));
            self.beam.setFrame(bounds);
        });
        self.restart();
    }

    /// Turns the arm once in [`ORBIT_SECONDS`], again and again, with the
    /// orb. Call it in the transaction that starts the orbit.
    pub(crate) fn turn(&self) {
        if self.still.get() {
            return;
        }
        let spin = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.rotation.z")));
        // SAFETY: a rotation takes a number, in radians.
        unsafe {
            spin.setFromValue(Some(&number(0.0)));
            spin.setToValue(Some(&number(TAU)));
        };
        spin.setDuration(ORBIT_SECONDS);
        spin.setRepeatCount(f32::INFINITY);
        spin.setRemovedOnCompletion(false);
        self.arm
            .addAnimation_forKey(&spin, Some(&NSString::from_str(TURN_KEY)));
    }

    /// Stops the arm's turn.
    pub(crate) fn stop_turn(&self) {
        self.arm
            .removeAnimationForKey(&NSString::from_str(TURN_KEY));
    }

    /// Sets the tempo. `still` holds everything: Reduce Motion.
    pub(crate) fn set_mood(&self, mood: Mood, still: bool) {
        if self.mood.replace(mood) == mood && self.still.replace(still) == still {
            return;
        }
        self.rest();
        self.restart();
    }

    pub(crate) const fn mood(&self) -> Mood {
        self.mood.get()
    }

    /// Starts the beat, as the satellite shows.
    pub(crate) fn start_beat(&self) {
        self.beating.set(true);
        self.restart();
    }

    /// Stops the beat, as the satellite hides.
    pub(crate) fn stop_beat(&self) {
        self.beating.set(false);
        self.remove_beat();
        self.stop_turn();
    }

    fn remove_beat(&self) {
        let key = NSString::from_str(BEAT_KEY);
        let layers: [&CALayer; 4] = [&self.beam, &self.ring, &self.glow, &self.tint];
        for layer in layers {
            layer.removeAnimationForKey(&key);
        }
        self.tint
            .removeAnimationForKey(&NSString::from_str(SWAY_KEY));
    }

    /// The beat's length now, if it runs.
    pub(crate) fn beat(&self) -> Option<f64> {
        // SAFETY: the key names an animation of this layer, if any.
        let runs = unsafe { self.beam.animationForKey(&NSString::from_str(BEAT_KEY)) }.is_some();
        runs.then(|| beat_seconds(self.look.borrow().loop_seconds, self.mood.get()))
    }

    /// Starts the beat again from its start, with the tempo, the colors and
    /// the aim of now. Each layer's animation is added in one transaction,
    /// so all of them stay in step.
    fn restart(&self) {
        self.remove_beat();
        if !self.beating.get() || self.still.get() {
            return;
        }
        let seconds = beat_seconds(self.look.borrow().loop_seconds, self.mood.get());
        let times = samples(STEPS, |p| p);
        let side = self.side.get();
        let curve = self.curve.get();
        let (from, to) = self.pulse_colors();
        let key = NSString::from_str(BEAT_KEY);
        let paths: Vec<_> = times
            .iter()
            .map(|&p| {
                let (tail, head) = travel(p);
                path_object(&segment(curve, tail, head))
            })
            .collect();
        let colors: Vec<_> = times
            .iter()
            .map(|&p| {
                let (tail, head) = travel(p);
                let lit = if head - tail > 0.005 { 0.95 } else { 0.0 };
                color_object(&cg(mix(from, to, hue_shift(p)), lit))
            })
            .collect();
        let rings: Vec<_> = times
            .iter()
            .map(|&p| path_object(&ring_path(side, landing(p).0 * side / 2.0)))
            .collect();
        let ring_colors: Vec<_> = times
            .iter()
            .map(|&p| color_object(&cg(ring_color(to), landing(p).1)))
            .collect();
        let glows: Vec<_> = times
            .iter()
            .map(|&p| color_object(&cg(to, landing(p).2)))
            .collect();
        let tints: Vec<_> = times
            .iter()
            .map(|&p| object(self.tint_colors(breath(p))))
            .collect();
        let beats: [(&CALayer, Vec<Retained<CAAnimation>>); 4] = [
            (
                &self.beam,
                vec![
                    keyframes(ns_string!("path"), &paths, seconds),
                    keyframes(ns_string!("strokeColor"), &colors, seconds),
                ],
            ),
            (
                &self.ring,
                vec![
                    keyframes(ns_string!("path"), &rings, seconds),
                    keyframes(ns_string!("strokeColor"), &ring_colors, seconds),
                ],
            ),
            (
                &self.glow,
                vec![keyframes(ns_string!("backgroundColor"), &glows, seconds)],
            ),
            (
                &self.tint,
                vec![keyframes(ns_string!("colors"), &tints, seconds)],
            ),
        ];
        CATransaction::begin();
        for (layer, parts) in beats {
            let group = CAAnimationGroup::animation();
            group.setAnimations(Some(&NSArray::from_retained_slice(&parts)));
            group.setDuration(seconds);
            forever(&group);
            layer.addAnimation_forKey(&group, Some(&key));
        }
        self.tint
            .addAnimation_forKey(&self.sway(seconds), Some(&NSString::from_str(SWAY_KEY)));
        CATransaction::commit();
    }

    /// The slow sway of the tint's gradient: 4 beats each way.
    fn sway(&self, beat: f64) -> Retained<CAAnimationGroup> {
        let angle = self.look.borrow().angle_deg;
        let swing = [0.0, SWAY_DEG, 0.0, -SWAY_DEG, 0.0].map(|turn| gradient_points(angle + turn));
        let starts: Vec<_> = swing.iter().map(|((x, y), _)| point(*x, *y)).collect();
        let ends: Vec<_> = swing.iter().map(|(_, (x, y))| point(*x, *y)).collect();
        let sway = CAAnimationGroup::animation();
        sway.setAnimations(Some(&NSArray::from_retained_slice(&[
            keyframes(ns_string!("startPoint"), &starts, beat * 8.0),
            keyframes(ns_string!("endPoint"), &ends, beat * 8.0),
        ])));
        sway.setDuration(beat * 8.0);
        forever(&sway);
        sway
    }

    /// Shows or hides the amber dot, and dims the mark with it.
    pub(crate) fn set_trouble(&self, trouble: bool) {
        quietly(|| self.dot.setHidden(!trouble));
        self.rest();
    }

    pub(crate) fn has_trouble(&self) -> bool {
        !self.dot.isHidden()
    }

    /// Plays a one-shot motion on `layer`, a layer made for it in `host`,
    /// then removes the layer.
    fn once(&self, host: &CALayer, layer: &CALayer, parts: &[Retained<CAAnimation>], seconds: f64) {
        host.addSublayer(layer);
        let gone = layer.retain();
        let motions = Rc::clone(&self.motions);
        motions.set(motions.get() + 1);
        let done = RcBlock::new(move || {
            gone.removeFromSuperlayer();
            motions.set(motions.get().saturating_sub(1));
        });
        CATransaction::begin();
        // SAFETY: the block owns what it uses, and Core Animation calls it once
        // on the main thread when this transaction's animations end.
        unsafe { CATransaction::setCompletionBlock(Some(&done)) };
        group(layer, ns_string!("once"), parts, seconds);
        CATransaction::commit();
    }

    /// New words: a faint pulse leaves the button and fades on the way.
    pub(crate) fn ripple(&self) {
        if self.still.get() {
            return;
        }
        let curve = self.curve.get();
        let (from, _) = self.pulse_colors();
        let line = line_layer(MURMUR_WIDTH);
        quietly(|| line.setFrame(self.arm.bounds()));
        let poses = samples(STEPS, murmur);
        let paths: Vec<_> = poses
            .iter()
            .map(|&(tail, head, _)| path_object(&segment(curve, tail, head)))
            .collect();
        let colors: Vec<_> = poses
            .iter()
            .map(|&(_, _, alpha)| color_object(&cg(from, alpha)))
            .collect();
        self.once(
            &self.arm,
            &line,
            &[
                keyframes(ns_string!("path"), &paths, HEARD_SECONDS),
                keyframes(ns_string!("strokeColor"), &colors, HEARD_SECONDS),
            ],
            HEARD_SECONDS,
        );
    }

    /// A turn: a bright pulse flies into the satellite and lands. Under
    /// Reduce Motion the mark takes the tint's color for a moment.
    pub(crate) fn spark(&self) {
        let (from, to) = self.pulse_colors();
        if self.still.get() {
            self.flash(to, &samples(STEPS, |p| landing(p).2 / 0.7), PULSE_SECONDS);
            return;
        }
        let curve = self.curve.get();
        let side = self.side.get();
        let times = samples(STEPS, |p| p);
        let line = line_layer(PULSE_WIDTH + 0.4);
        quietly(|| line.setFrame(self.arm.bounds()));
        let paths: Vec<_> = times
            .iter()
            .map(|&p| {
                let (tail, head) = travel(p);
                path_object(&segment(curve, tail, head))
            })
            .collect();
        let colors: Vec<_> = times
            .iter()
            .map(|&p| {
                let (tail, head) = travel(p);
                let lit = if head - tail > 0.005 { 1.0 } else { 0.0 };
                color_object(&cg(mix(from, to, hue_shift(p)), lit))
            })
            .collect();
        self.once(
            &self.arm,
            &line,
            &[
                keyframes(ns_string!("path"), &paths, PULSE_SECONDS),
                keyframes(ns_string!("strokeColor"), &colors, PULSE_SECONDS),
            ],
            PULSE_SECONDS,
        );
        self.land(
            to,
            &times.iter().map(|&p| landing(p)).collect::<Vec<_>>(),
            side,
            PULSE_SECONDS,
        );
    }

    /// A ring and a glow of `color` in the orb, through `poses`.
    fn land(&self, color: Rgb, poses: &[(f64, f64, f64)], side: f64, seconds: f64) {
        let Some(host) = self.art.layer() else {
            return;
        };
        let ring = line_layer(RING_WIDTH + 0.3);
        let glow = CALayer::new();
        let bounds = NSRect::new(NSPoint::ZERO, NSSize::new(side, side));
        quietly(|| {
            ring.setFrame(bounds);
            glow.setFrame(bounds);
            glow.setCornerRadius(side / 2.0);
        });
        let rings: Vec<_> = poses
            .iter()
            .map(|&(radius, _, _)| path_object(&ring_path(side, radius * side / 2.0)))
            .collect();
        let ring_colors: Vec<_> = poses
            .iter()
            .map(|&(_, alpha, _)| color_object(&cg(ring_color(color), alpha)))
            .collect();
        let glows: Vec<_> = poses
            .iter()
            .map(|&(_, _, alpha)| color_object(&cg(color, alpha)))
            .collect();
        self.once(
            &host,
            &glow,
            &[keyframes(ns_string!("backgroundColor"), &glows, seconds)],
            seconds,
        );
        self.once(
            &host,
            &ring,
            &[
                keyframes(ns_string!("path"), &rings, seconds),
                keyframes(ns_string!("strokeColor"), &ring_colors, seconds),
            ],
            seconds,
        );
        // The mark stays above the glow.
        host.addSublayer(&self.mark);
        host.addSublayer(&self.dot);
    }

    /// Notes landed: a ring and a glow of `color` open behind the white
    /// mark. Under Reduce Motion the mark takes the color for a moment.
    pub(crate) fn bloom(&self, color: &NSColor) {
        let color = parts(color);
        let poses = samples(STEPS, bloom);
        if self.still.get() {
            let alphas: Vec<f64> = poses.iter().map(|&(_, _, alpha)| alpha).collect();
            self.flash(color, &alphas, BLOOM_SECONDS);
        } else {
            self.land(color, &poses, self.side.get(), BLOOM_SECONDS);
        }
    }

    /// A short gray tint of the mark: checked, nothing to keep.
    pub(crate) fn settle(&self) {
        let gray = parts(&NSColor::systemGrayColor());
        self.flash(gray, &samples(STEPS, settle), SETTLE_SECONDS);
    }

    /// The mark takes `color` through the shares `alphas`, and back.
    fn flash(&self, color: Rgb, alphas: &[f64], seconds: f64) {
        let line = self.look.borrow().line;
        let colors: Vec<_> = alphas
            .iter()
            .map(|&share| color_object(&cg(mix(line, color, share), 1.0)))
            .collect();
        let parts = [keyframes(ns_string!("strokeColor"), &colors, seconds)];
        let flash = CAAnimationGroup::animation();
        flash.setAnimations(Some(&NSArray::from_retained_slice(&parts)));
        flash.setDuration(seconds);
        self.mark
            .addAnimation_forKey(&flash, Some(ns_string!("flash")));
    }

    /// The count of one-shot motions that still play.
    pub(crate) fn motions(&self) -> usize {
        self.motions.get()
    }

    /// Draws one frame of a motion as still values, for snapshots: no
    /// animation runs offscreen. An offscreen draw skips the opacity of a
    /// layer, so the colors hold it.
    pub(crate) fn pose(&self, frame: &Pose) {
        let side = self.side.get();
        let curve = self.curve.get();
        let (from, to) = self.pulse_colors();
        let line = self.look.borrow().line;
        let land = |color: Rgb, (radius, ring_alpha, glow): (f64, f64, f64)| {
            quietly(|| {
                self.ring
                    .setPath(Some(&ring_path(side, radius * side / 2.0)));
                self.ring
                    .setStrokeColor(Some(&cg(ring_color(color), ring_alpha)));
                self.glow.setBackgroundColor(Some(&cg(color, glow)));
            });
        };
        match frame {
            Pose::Beat(p) => {
                let (tail, head) = travel(*p);
                let lit = if head - tail > 0.005 { 0.95 } else { 0.0 };
                let colors = self.tint_colors(breath(*p));
                quietly(|| {
                    self.beam.setPath(Some(&segment(curve, tail, head)));
                    self.beam
                        .setStrokeColor(Some(&cg(mix(from, to, hue_shift(*p)), lit)));
                    // SAFETY: a gradient takes an array of CGColor values.
                    unsafe { self.tint.setColors(Some(&colors)) };
                });
                land(to, landing(*p));
            }
            Pose::Heard(p) => {
                let (tail, head, alpha) = murmur(*p);
                quietly(|| {
                    self.beam.setLineWidth(MURMUR_WIDTH);
                    self.beam.setPath(Some(&segment(curve, tail, head)));
                    self.beam.setStrokeColor(Some(&cg(from, alpha)));
                });
            }
            Pose::Bloom(p, color) => land(parts(color), bloom(*p)),
            Pose::Settle(p) => {
                let gray = parts(&NSColor::systemGrayColor());
                quietly(|| {
                    self.mark
                        .setStrokeColor(Some(&cg(mix(line, gray, settle(*p)), 1.0)));
                });
            }
        }
    }

    /// Ends every pose: the art goes back to rest.
    pub(crate) fn clear_poses(&self) {
        quietly(|| self.beam.setLineWidth(PULSE_WIDTH));
        self.rest();
        self.restart();
    }
}
