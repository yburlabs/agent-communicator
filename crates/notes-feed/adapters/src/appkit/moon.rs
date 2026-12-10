//! The moon of the satellite: the button's own figure, small, drawn as the
//! button draws it: one white line with a soft shadow, on the glass with
//! the button's tint. Light motions tell what the app does.
//!
//! - The figure is one `CAShapeLayer`. Its path changes only when the mood
//!   changes. A path animation there and back makes it drift, and a slow
//!   turn against the clock keeps it alive. The render server runs both at
//!   a low frame rate, so the app's thread stays idle.
//! - Color shows only for a moment: the line takes a color and fades back.
//! - Ripples and sparks are layers made for one motion. They leave the
//!   layer tree when their animation ends.
//! - Under Reduce Motion the figure holds still, and each motion becomes a
//!   short change of color or opacity in place.
#![expect(
    unsafe_code,
    reason = "CGPath building, CA values and the completion block are bound as unsafe"
)]

use core::cell::{Cell, RefCell};
use core::ptr::null;

use block2::RcBlock;
use objc2::Message as _;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSColor, NSColorSpace, NSView};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGColor, CGMutablePath, CGPath};
use objc2_foundation::{
    NSArray, NSNumber, NSObjectNSKeyValueCoding, NSPoint, NSRect, NSSize, NSString, ns_string,
};
use objc2_quartz_core::{
    CAAnimation, CAAnimationGroup, CABasicAnimation, CAFrameRateRange, CAKeyframeAnimation,
    CALayer, CAMediaTiming, CAMediaTimingFunction, CAShapeLayer, CATransaction,
    kCAFillModeForwards, kCALineCapRound, kCALineJoinRound, kCAMediaTimingFunctionEaseInEaseOut,
};

use notes_feed::{
    BLOOM_SECONDS, BUSY_DRIFT_SECONDS, CALM_DRIFT_SECONDS, Mood, RIPPLE_SECONDS, SETTLE_SECONDS,
    SPARK_SECONDS, bloom, ripple, samples, settle, spark,
};
use notes_feed_contract::MoonFigure;

/// The key of the drift animation on the figure.
const DRIFT_KEY: &str = "drift";
/// The key of the slow turn of the figure.
const SPIN_KEY: &str = "spin";
/// One turn of the calm figure, and of the busy one, in seconds.
const CALM_TURN_SECONDS: f64 = 120.0;
const BUSY_TURN_SECONDS: f64 = 45.0;
/// The thinnest line, in points: a thinner one blurs at this size.
const MIN_LINE: f64 = 1.0;
/// The frame rate of the calm drift, and of the busy one. A slow figure
/// needs few frames, and fewer frames cost the render server less.
const CALM_RATE: f32 = 12.0;
const BUSY_RATE: f32 = 24.0;
/// The figure's radius as a share of the orb's radius.
const FIGURE_SHARE: f64 = 0.9;
/// The keyframes of each one-shot motion.
const STEPS: usize = 16;
/// The side of a spark, in points.
const SPARK_SIDE: f64 = 4.5;
/// The side of the amber dot, in points.
const DOT_SIDE: f64 = 5.0;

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

fn cg(color: &NSColor) -> Retained<CGColor> {
    color.CGColor()
}

fn color_object(color: &CGColor) -> Retained<AnyObject> {
    let object: &AnyObject = color.as_ref();
    object.retain()
}

/// An sRGB color from its parts, from 0 to 1.
fn srgb((r, g, b): (f64, f64, f64), alpha: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, alpha)
}

/// The mix of `line` and `accent`: `share` 0 is the line, 1 the accent.
fn mix(line: (f64, f64, f64), accent: &NSColor, share: f64) -> Retained<CGColor> {
    let accent = accent
        .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
        .map_or(line, |color| {
            (
                color.redComponent(),
                color.greenComponent(),
                color.blueComponent(),
            )
        });
    let share = share.clamp(0.0, 1.0);
    let part = |from: f64, to: f64| (to - from).mul_add(share, from);
    cg(&srgb(
        (
            part(line.0, accent.0),
            part(line.1, accent.1),
            part(line.2, accent.2),
        ),
        1.0,
    ))
}

/// A closed path through `points` of the unit circle, in a square of `side`.
fn figure_path(points: &[(f64, f64)], side: f64) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    let (center, radius) = (side / 2.0, FIGURE_SHARE * side / 2.0);
    for (index, &(x, y)) in points.iter().enumerate() {
        let (px, py) = (x.mul_add(radius, center), y.mul_add(radius, center));
        if index == 0 {
            // SAFETY: the transform is null, so the point is used as it is.
            unsafe { CGMutablePath::move_to_point(Some(&path), null(), px, py) };
        } else {
            // SAFETY: as above, after the first point.
            unsafe { CGMutablePath::add_line_to_point(Some(&path), null(), px, py) };
        }
    }
    if !points.is_empty() {
        CGMutablePath::close_subpath(Some(&path));
    }
    path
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
            radius,
            0.0,
            core::f64::consts::TAU,
            false,
        );
    };
    path
}

/// A keyframe animation of `key` through `values`, once, in `seconds`.
fn once(key: &NSString, values: &[Retained<AnyObject>], seconds: f64) -> Retained<CAAnimation> {
    let animation = CAKeyframeAnimation::animationWithKeyPath(Some(key));
    // SAFETY: each caller gives values of the type that its key path takes.
    unsafe { animation.setValues(Some(&NSArray::from_retained_slice(values))) };
    animation.setDuration(seconds);
    Retained::into_super(Retained::into_super(animation))
}

/// Runs `parts` together on `layer` in `seconds`, then calls `done`.
fn play(
    layer: &CALayer,
    key: &NSString,
    parts: &[Retained<CAAnimation>],
    seconds: f64,
    done: Option<&RcBlock<dyn Fn()>>,
) {
    let group = CAAnimationGroup::animation();
    group.setAnimations(Some(&NSArray::from_retained_slice(parts)));
    group.setDuration(seconds);
    group.setFillMode(
        // SAFETY: the fill mode is a constant that Core Animation defines.
        unsafe { kCAFillModeForwards },
    );
    CATransaction::begin();
    if let Some(done) = done {
        // SAFETY: the block owns what it uses, and Core Animation calls it once
        // on the main thread when this transaction's animations end.
        unsafe { CATransaction::setCompletionBlock(Some(done)) };
    }
    layer.addAnimation_forKey(&group, Some(key));
    CATransaction::commit();
}

/// Scales `layer` about its middle by `scale`, as a model value.
fn set_scale(layer: &CALayer, scale: f64) {
    // SAFETY: the key path takes a number.
    unsafe { layer.setValue_forKeyPath(Some(&number(scale)), ns_string!("transform.scale")) };
}

/// Sets model values with no implicit animation.
fn quietly(change: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    change();
    CATransaction::commit();
}

/// The art of the orb, and the layer of the motions around the button.
#[derive(Debug)]
pub(crate) struct MoonArt {
    /// In the orb, above the glass.
    art: Retained<NSView>,
    /// The fill that stands in for the glass in snapshots, under the tint.
    backing: Retained<CALayer>,
    /// The button's tint over the glass.
    tint: Retained<CALayer>,
    figure: Retained<CAShapeLayer>,
    dot: Retained<CALayer>,
    /// The whole window, below the orb: ripples and sparks.
    effects: Retained<NSView>,
    /// The button's own figure, in the stand-in of the button: snapshots only.
    planet: Retained<CAShapeLayer>,
    shapes: RefCell<MoonFigure>,
    mood: Cell<Mood>,
    still: Cell<bool>,
    side: Cell<f64>,
}

impl MoonArt {
    pub(crate) fn new(mtm: MainThreadMarker, orb: &NSView, host: &NSView) -> Self {
        let art = NSView::initWithFrame(NSView::alloc(mtm), orb.bounds());
        art.setWantsLayer(true);
        art.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let effects = NSView::initWithFrame(NSView::alloc(mtm), host.bounds());
        effects.setWantsLayer(true);
        effects.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let backing = CALayer::new();
        backing.setHidden(true);
        let tint = CALayer::new();
        let planet = CAShapeLayer::new();
        planet.setFillColor(None);
        planet.setHidden(true);
        let figure = CAShapeLayer::new();
        figure.setFillColor(None);
        // SAFETY: the join and the cap are constants that Core Animation defines.
        unsafe {
            figure.setLineJoin(kCALineJoinRound);
            figure.setLineCap(kCALineCapRound);
        };
        let dot = CALayer::new();
        dot.setBackgroundColor(Some(&cg(
            &NSColor::systemOrangeColor().colorWithAlphaComponent(0.6)
        )));
        dot.setHidden(true);
        if let Some(layer) = effects.layer() {
            layer.addSublayer(&planet);
        }
        if let Some(layer) = art.layer() {
            layer.addSublayer(&backing);
            layer.addSublayer(&tint);
            layer.addSublayer(&figure);
            layer.addSublayer(&dot);
        }
        Self {
            art,
            backing,
            tint,
            figure,
            dot,
            effects,
            planet,
            shapes: RefCell::new(MoonFigure::default()),
            mood: Cell::new(Mood::Calm),
            still: Cell::new(false),
            side: Cell::new(orb.bounds().size.width),
        }
    }

    /// The view of the art, for the orb.
    pub(crate) fn art_view(&self) -> &NSView {
        &self.art
    }

    /// The view of the motions, for the window.
    pub(crate) fn effects_view(&self) -> &NSView {
        &self.effects
    }

    /// Lays the layers out for an orb of `side` points.
    pub(crate) fn lay_out(&self, side: f64) {
        self.side.set(side);
        quietly(|| {
            let bounds = NSRect::new(NSPoint::ZERO, NSSize::new(side, side));
            let middle = NSPoint::new(side / 2.0, side / 2.0);
            for layer in [&*self.backing, &self.tint, &self.figure] {
                layer.setBounds(bounds);
                layer.setPosition(middle);
            }
            self.backing.setCornerRadius(side / 2.0);
            self.tint.setCornerRadius(side / 2.0);
            self.tint.setOpacity(1.0);
            self.dot
                .setBounds(NSRect::new(NSPoint::ZERO, NSSize::new(DOT_SIDE, DOT_SIDE)));
            self.dot.setCornerRadius(DOT_SIDE / 2.0);
            self.dot
                .setPosition(NSPoint::new(side - DOT_SIDE / 2.0, side - DOT_SIDE / 2.0));
        });
        self.paint();
        self.draw();
    }

    /// Takes the figure, the line and the tint of the button's look.
    pub(crate) fn set_shapes(&self, shapes: MoonFigure) {
        self.shapes.replace(shapes);
        self.paint();
        self.draw();
    }

    /// Paints the line, its shadow and the tint, for the orb's size now.
    fn paint(&self) {
        let shapes = self.shapes.borrow();
        let moon = FIGURE_SHARE * self.side.get() / 2.0;
        let (shadow, shadow_alpha, blur) = shapes.shadow;
        let (tint, tint_alpha) = shapes.tint;
        // The planet's line width and blur follow its own size, in `show_planet`.
        quietly(|| {
            for (layer, radius) in [(&self.figure, Some(moon)), (&self.planet, None)] {
                layer.setStrokeColor(Some(&cg(&srgb(shapes.line, 1.0))));
                if let Some(radius) = radius {
                    layer.setLineWidth((shapes.line_width * radius).max(MIN_LINE));
                    layer.setShadowRadius((blur * radius).max(0.5));
                }
                layer.setShadowColor(Some(&cg(&srgb(shadow, 1.0))));
                layer.setShadowOpacity(NSNumber::new_f64(shadow_alpha.clamp(0.0, 1.0)).as_f32());
                layer.setShadowOffset(NSSize::new(0.0, -0.5));
            }
            self.tint
                .setBackgroundColor(Some(&cg(&srgb(tint, tint_alpha))));
        });
    }

    /// Fills the orb with `color` in place of the glass, for a snapshot, or
    /// takes the fill away.
    pub(crate) fn set_backing(&self, color: Option<&NSColor>) {
        quietly(|| {
            self.backing.setHidden(color.is_none());
            if let Some(color) = color {
                self.backing.setBackgroundColor(Some(&cg(color)));
            }
        });
    }

    /// Draws the button's own figure over `button`, for a snapshot.
    pub(crate) fn show_planet(&self, button: NSRect, shown: bool) {
        let shapes = self.shapes.borrow();
        let side = button.size.width;
        quietly(|| {
            self.planet.setHidden(!shown || shapes.planet.is_empty());
            self.planet.setFrame(button);
            self.planet
                .setPath(Some(&figure_path(&shapes.planet, side)));
            let radius = FIGURE_SHARE * side / 2.0;
            self.planet
                .setLineWidth((shapes.planet_line_width * radius).max(MIN_LINE));
            self.planet
                .setShadowRadius((shapes.shadow.2 * radius).max(0.5));
        });
    }

    /// Shows `mood`. `still` holds the figure: Reduce Motion.
    pub(crate) fn set_mood(&self, mood: Mood, still: bool) {
        if self.mood.replace(mood) == mood && self.still.replace(still) == still {
            return;
        }
        self.still.set(still);
        self.draw();
    }

    pub(crate) const fn mood(&self) -> Mood {
        self.mood.get()
    }

    /// The shape and the drift of the mood, from the start.
    fn draw(&self) {
        let shapes = self.shapes.borrow();
        let side = self.side.get();
        let (rest, drift, seconds, rate, turn) = match self.mood.get() {
            Mood::Calm => (
                &shapes.calm,
                &shapes.calm_drift,
                CALM_DRIFT_SECONDS,
                CALM_RATE,
                CALM_TURN_SECONDS,
            ),
            Mood::Busy => (
                &shapes.busy,
                &shapes.busy_drift,
                BUSY_DRIFT_SECONDS,
                BUSY_RATE,
                BUSY_TURN_SECONDS,
            ),
        };
        let from = figure_path(rest, side);
        quietly(|| self.figure.setPath(Some(&from)));
        for key in [DRIFT_KEY, SPIN_KEY] {
            self.figure.removeAnimationForKey(&NSString::from_str(key));
        }
        if self.still.get() || rest.is_empty() || drift.len() != rest.len() {
            return;
        }
        let range = CAFrameRateRange {
            minimum: rate / 2.0,
            maximum: rate,
            preferred: rate,
        };
        // The moon turns slowly against the clock, a counterweight to the
        // planet beside it.
        let spin = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.rotation.z")));
        // SAFETY: a rotation takes a number, in radians.
        unsafe {
            spin.setFromValue(Some(&number(0.0)));
            spin.setToValue(Some(&number(-core::f64::consts::TAU)));
        };
        spin.setDuration(turn);
        spin.setRepeatCount(f32::INFINITY);
        spin.setPreferredFrameRateRange(range);
        spin.setRemovedOnCompletion(false);
        self.figure
            .addAnimation_forKey(&spin, Some(&NSString::from_str(SPIN_KEY)));
        let to = figure_path(drift, side);
        let animation = CABasicAnimation::animationWithKeyPath(Some(ns_string!("path")));
        // SAFETY: a path animation takes CGPath values.
        unsafe {
            animation.setFromValue(Some(&path_object(&from)));
            animation.setToValue(Some(&path_object(&to)));
        };
        animation.setDuration(seconds / 2.0);
        animation.setAutoreverses(true);
        animation.setRepeatCount(f32::INFINITY);
        animation.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
            // SAFETY: the name is a constant that Core Animation defines.
            unsafe { kCAMediaTimingFunctionEaseInEaseOut },
        )));
        animation.setPreferredFrameRateRange(range);
        // A session with no screen completes animations at once; the drift
        // must stay until the mood changes.
        animation.setRemovedOnCompletion(false);
        self.figure
            .addAnimation_forKey(&animation, Some(&NSString::from_str(DRIFT_KEY)));
    }

    /// Tells if the figure drifts now.
    pub(crate) fn drifts(&self) -> bool {
        // SAFETY: the key names an animation of this layer, if any.
        unsafe { self.figure.animationForKey(&NSString::from_str(DRIFT_KEY)) }.is_some()
    }

    /// Shows or hides the amber dot, and dims the figure with it.
    pub(crate) fn set_trouble(&self, trouble: bool) {
        quietly(|| {
            self.dot.setHidden(!trouble);
            self.figure.setOpacity(if trouble { 0.55 } else { 1.0 });
        });
    }

    pub(crate) fn has_trouble(&self) -> bool {
        !self.dot.isHidden()
    }

    /// A ripple from the edge of `button`, a rectangle in the window's view.
    pub(crate) fn ripple(&self, button: NSRect) {
        if self.still.get() {
            return;
        }
        let ring = Self::ripple_layer(button);
        let radius = button.size.width / 2.0;
        let poses = samples(STEPS, ripple);
        let scales: Vec<_> = poses
            .iter()
            .map(|&(grow, _)| number((radius + grow) / radius))
            .collect();
        let fades: Vec<_> = poses.iter().map(|&(_, alpha)| number(alpha)).collect();
        quietly(|| ring.setOpacity(0.0));
        self.flight(
            &ring,
            ns_string!("ripple"),
            &scales,
            &fades,
            None,
            RIPPLE_SECONDS,
        );
    }

    fn ripple_layer(button: NSRect) -> Retained<CAShapeLayer> {
        let side = button.size.width;
        let ring = CAShapeLayer::new();
        quietly(|| {
            ring.setBounds(NSRect::new(NSPoint::ZERO, NSSize::new(side, side)));
            ring.setPosition(NSPoint::new(
                button.origin.x + side / 2.0,
                button.origin.y + side / 2.0,
            ));
            ring.setPath(Some(&ring_path(side, side / 2.0)));
            ring.setFillColor(None);
            ring.setStrokeColor(Some(&cg(&NSColor::whiteColor())));
            ring.setLineWidth(1.0);
            ring.setShadowColor(Some(&cg(&NSColor::blackColor())));
            ring.setShadowOpacity(0.35);
            ring.setShadowRadius(1.0);
            ring.setShadowOffset(NSSize::ZERO);
        });
        ring
    }

    /// A spark from the edge of `button` to the orb at `orb`, both in the
    /// window's view. Under Reduce Motion the orb glows once in place.
    pub(crate) fn spark(&self, button: NSRect, orb: NSRect) {
        if self.still.get() {
            self.flash(
                &NSColor::controlAccentColor(),
                &samples(STEPS, |p| spark(p).1 * 0.6),
                SPARK_SECONDS,
            );
            return;
        }
        let (path, dot) = Self::spark_parts(button, orb);
        let travel = CAKeyframeAnimation::animationWithKeyPath(Some(ns_string!("position")));
        travel.setPath(Some(&path));
        // The same ease in and out as `spark` gives for a still frame.
        travel.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
            // SAFETY: the name is a constant that Core Animation defines.
            unsafe { kCAMediaTimingFunctionEaseInEaseOut },
        )));
        let poses = samples(STEPS, spark);
        let fades: Vec<_> = poses.iter().map(|&(_, alpha, _)| number(alpha)).collect();
        let scales: Vec<_> = poses.iter().map(|&(_, _, scale)| number(scale)).collect();
        quietly(|| dot.setOpacity(0.0));
        let travel: Retained<CAAnimation> = Retained::into_super(Retained::into_super(travel));
        self.flight(
            &dot,
            ns_string!("spark"),
            &scales,
            &fades,
            Some(travel),
            SPARK_SECONDS,
        );
    }

    /// The path of a spark and its layer, at the end of the path.
    fn spark_parts(button: NSRect, orb: NSRect) -> (CFRetained<CGMutablePath>, Retained<CALayer>) {
        let [(sx, sy), (mx, my), (ox, oy)] = spark_curve(button, orb);
        let path = CGMutablePath::new();
        // SAFETY: the path is new and valid, and a null transform means none.
        unsafe {
            CGMutablePath::move_to_point(Some(&path), null(), sx, sy);
            CGMutablePath::add_quad_curve_to_point(Some(&path), null(), mx, my, ox, oy);
        };
        let dot = CALayer::new();
        quietly(|| {
            dot.setBounds(NSRect::new(
                NSPoint::ZERO,
                NSSize::new(SPARK_SIDE, SPARK_SIDE),
            ));
            dot.setCornerRadius(SPARK_SIDE / 2.0);
            dot.setPosition(NSPoint::new(ox, oy));
            dot.setBackgroundColor(Some(&cg(&NSColor::whiteColor())));
            dot.setShadowColor(Some(&cg(&NSColor::blackColor())));
            dot.setShadowOpacity(0.35);
            dot.setShadowRadius(1.5);
            dot.setShadowOffset(NSSize::ZERO);
        });
        (path, dot)
    }

    /// Plays one motion of a layer made for it, then removes the layer.
    fn flight(
        &self,
        layer: &CALayer,
        key: &NSString,
        scales: &[Retained<AnyObject>],
        fades: &[Retained<AnyObject>],
        travel: Option<Retained<CAAnimation>>,
        seconds: f64,
    ) {
        let Some(host) = self.effects.layer() else {
            return;
        };
        host.addSublayer(layer);
        let mut parts = vec![
            once(ns_string!("transform.scale"), scales, seconds),
            once(ns_string!("opacity"), fades, seconds),
        ];
        parts.extend(travel);
        let gone = layer.retain();
        let done = RcBlock::new(move || gone.removeFromSuperlayer());
        play(layer, key, &parts, seconds, Some(&done));
    }

    /// The count of motion layers that still play.
    pub(crate) fn motions(&self) -> usize {
        self.motion_layers().len()
    }

    /// The ripples and sparks: every layer of the motions but the planet.
    fn motion_layers(&self) -> Vec<Retained<CALayer>> {
        let planet: &CALayer = &self.planet;
        self.effects
            .layer()
            // SAFETY: sublayers gives a copy of the layer list.
            .and_then(|layer| unsafe { layer.sublayers() })
            .map_or_default(|layers| {
                layers
                    .iter()
                    .filter(|layer| !core::ptr::eq(&raw const **layer, planet))
                    .collect()
            })
    }

    /// The figure blooms, and its line takes `color` for a moment. Under
    /// Reduce Motion only the color shows.
    pub(crate) fn bloom(&self, color: &NSColor) {
        let poses = samples(STEPS, bloom);
        self.flash(
            color,
            &poses.iter().map(|&(_, _, alpha)| alpha).collect::<Vec<_>>(),
            BLOOM_SECONDS,
        );
        if self.still.get() {
            return;
        }
        let shapes = self.shapes.borrow();
        if shapes.bloom.len() != shapes.calm.len() || shapes.calm.is_empty() {
            return;
        }
        let side = self.side.get();
        let paths: Vec<_> = poses
            .iter()
            .map(|&(open, _, _)| {
                let points: Vec<(f64, f64)> = shapes
                    .calm
                    .iter()
                    .zip(&shapes.bloom)
                    .map(|(&(cx, cy), &(bx, by))| {
                        ((bx - cx).mul_add(open, cx), (by - cy).mul_add(open, cy))
                    })
                    .collect();
                path_object(&figure_path(&points, side))
            })
            .collect();
        let scales: Vec<_> = poses.iter().map(|&(_, scale, _)| number(scale)).collect();
        let parts = [
            once(ns_string!("path"), &paths, BLOOM_SECONDS),
            once(ns_string!("transform.scale"), &scales, BLOOM_SECONDS),
        ];
        play(
            &self.figure,
            ns_string!("bloom"),
            &parts,
            BLOOM_SECONDS,
            None,
        );
    }

    /// A short gray tint: checked, nothing to keep.
    pub(crate) fn settle(&self) {
        self.flash(
            &NSColor::systemGrayColor(),
            &samples(STEPS, settle),
            SETTLE_SECONDS,
        );
    }

    /// The tint of the orb takes `color` through the opacities `alphas`.
    fn flash(&self, color: &NSColor, alphas: &[f64], seconds: f64) {
        let line = self.shapes.borrow().line;
        let colors: Vec<_> = alphas
            .iter()
            .map(|&share| color_object(&mix(line, color, share)))
            .collect();
        let parts = [once(ns_string!("strokeColor"), &colors, seconds)];
        play(&self.figure, ns_string!("flash"), &parts, seconds, None);
    }

    /// Draws one frame of a motion as still values, for snapshots: no
    /// animation runs offscreen.
    pub(crate) fn pose(&self, frame: Pose, button: NSRect, orb: NSRect) {
        match frame {
            Pose::Ripple(p) => {
                let ring = Self::ripple_layer(button);
                let (grow, alpha) = ripple(p);
                let side = button.size.width;
                quietly(|| {
                    // An offscreen draw skips transforms, so the path grows.
                    ring.setPath(Some(&ring_path(side, side / 2.0 + grow)));
                    // An opacity below 1 makes offscreen drawing skip a layer, so the color holds it.
                    ring.setStrokeColor(Some(&cg(
                        &NSColor::whiteColor().colorWithAlphaComponent(alpha)
                    )));
                });
                if let Some(host) = self.effects.layer() {
                    host.addSublayer(&ring);
                }
            }
            Pose::Spark(p) => {
                let (_, dot) = Self::spark_parts(button, orb);
                let (along, alpha, scale) = spark(p);
                let at = on_quad(spark_curve(button, orb), along);
                quietly(|| {
                    dot.setPosition(at);
                    set_scale(&dot, scale);
                    dot.setBackgroundColor(Some(&cg(
                        &NSColor::whiteColor().colorWithAlphaComponent(alpha)
                    )));
                });
                if let Some(host) = self.effects.layer() {
                    host.addSublayer(&dot);
                }
            }
            Pose::Bloom(p, color) => {
                let (open, scale, alpha) = bloom(p);
                let shapes = self.shapes.borrow();
                let points: Vec<(f64, f64)> = shapes
                    .calm
                    .iter()
                    .zip(&shapes.bloom)
                    .map(|(&(cx, cy), &(bx, by))| {
                        ((bx - cx).mul_add(open, cx), (by - cy).mul_add(open, cy))
                    })
                    .collect();
                let line = shapes.line;
                quietly(|| {
                    self.figure
                        .setPath(Some(&figure_path(&points, self.side.get())));
                    set_scale(&self.figure, scale);
                    self.figure.setStrokeColor(Some(&mix(line, &color, alpha)));
                });
            }
            Pose::Settle(p) => {
                let line = self.shapes.borrow().line;
                quietly(|| {
                    self.figure.setStrokeColor(Some(&mix(
                        line,
                        &NSColor::systemGrayColor(),
                        settle(p),
                    )));
                });
            }
        }
    }

    /// Ends every pose: the layers of the motions leave, and the figure and
    /// the tint go back to rest.
    pub(crate) fn clear_poses(&self) {
        for layer in self.motion_layers() {
            layer.removeFromSuperlayer();
        }
        quietly(|| set_scale(&self.figure, 1.0));
        self.paint();
        self.draw();
    }
}

/// The start, the control point and the end of a spark's flight: from the
/// edge of `button` toward the middle of `orb`, with a small arc.
fn spark_curve(button: NSRect, orb: NSRect) -> [(f64, f64); 3] {
    let (bx, by) = (
        button.origin.x + button.size.width / 2.0,
        button.origin.y + button.size.height / 2.0,
    );
    let (ox, oy) = (
        orb.origin.x + orb.size.width / 2.0,
        orb.origin.y + orb.size.height / 2.0,
    );
    let (dx, dy) = (ox - bx, oy - by);
    let length = dx.hypot(dy).max(1.0);
    let edge = button.size.width / 2.0;
    let start = (
        (dx / length).mul_add(edge, bx),
        (dy / length).mul_add(edge, by),
    );
    // The spark arcs a little, as a thrown thing does.
    let bend = 0.25 * (length - edge).max(0.0);
    let control = (
        (dy / length).mul_add(-bend, f64::midpoint(start.0, ox)),
        (dx / length).mul_add(bend, f64::midpoint(start.1, oy)),
    );
    [start, control, (ox, oy)]
}

/// The point at `t` on the quad curve `[start, control, end]`.
fn on_quad([(ax, ay), (bx, by), (cx, cy)]: [(f64, f64); 3], t: f64) -> NSPoint {
    let u = 1.0 - t;
    NSPoint::new(
        (t * t).mul_add(cx, (2.0 * u * t).mul_add(bx, u * u * ax)),
        (t * t).mul_add(cy, (2.0 * u * t).mul_add(by, u * u * ay)),
    )
}

/// One frame of a motion, for a snapshot.
#[derive(Debug, Clone)]
pub(crate) enum Pose {
    /// A ripple at progress 0 to 1.
    Ripple(f64),
    /// A spark at progress 0 to 1.
    Spark(f64),
    /// A bloom at progress 0 to 1, in the note's color.
    Bloom(f64, Retained<NSColor>),
    /// A settle at progress 0 to 1.
    Settle(f64),
}
