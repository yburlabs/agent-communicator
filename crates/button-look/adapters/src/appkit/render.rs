//! Core Animation pieces of the button: springs, fades, the gradient, the
//! aura, the loops and the particle burst. Each function takes its values
//! from a `ButtonLook` part, not from constants.
#![expect(
    unsafe_code,
    reason = "Core Animation takes untyped values, and symbol effects have no safe binding"
)]

use core::f64::consts::{PI, TAU};

use block2::RcBlock;
use button_look::hue_drift_frames;
use button_look_contract::{Aura, Color, Loop, LoopKind, Shadow, Spring, Srgb, SymbolEffect};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSColor, NSImage, NSImageView};
use objc2_core_foundation::{CFType, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColor, CGMutablePath, CGPath};
use objc2_foundation::{NSArray, NSNumber, NSString, NSValue, ns_string};
use objc2_quartz_core::{
    CAAnimation, CAAnimationGroup, CABasicAnimation, CAGradientLayer, CAKeyframeAnimation, CALayer,
    CAMediaTiming, CAMediaTimingFunction, CAShapeLayer, CASpringAnimation, CATransaction,
    CATransform3D, CATransition, NSValueCATransform3DAdditions,
    kCAMediaTimingFunctionEaseInEaseOut, kCAMediaTimingFunctionEaseOut, kCATransitionFade,
};
use objc2_symbols::{
    NSSymbolBounceEffect, NSSymbolBreatheEffect, NSSymbolEffect, NSSymbolEffectOptions,
    NSSymbolPulseEffect, NSSymbolReplaceContentTransition, NSSymbolScaleEffect,
    NSSymbolVariableColorEffect, NSSymbolWiggleEffect,
};

use super::style::{aura_outline, gradient_points};

/// The animation key of the hover spring.
const HOVER_KEY: &str = "hover";
/// The animation key prefix of the loops.
const LOOP_KEY: &str = "loop";

/// Makes an `NSColor` from a gamma-encoded sRGB color.
pub(crate) fn ns_color(color: Srgb, alpha: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(color.r, color.g, color.b, alpha)
}

fn cg_color(color: Srgb, alpha: f64) -> Retained<CGColor> {
    ns_color(color, alpha).CGColor()
}

/// Gives a `CGColor` as an object for an `NSArray`.
fn as_object(color: &CGColor) -> &AnyObject {
    let cf: &CFType = color;
    cf.as_ref()
}

fn boxed(transform: CATransform3D) -> Retained<NSValue> {
    // SAFETY: valueWithCATransform3D: boxes a plain struct.
    unsafe { NSValue::valueWithCATransform3D(transform) }
}

fn point(x: f64, y: f64) -> Retained<NSValue> {
    NSValue::new(CGPoint::new(x, y))
}

fn ease(name: &str) -> Retained<CAMediaTimingFunction> {
    // SAFETY: the timing function names are constants that Core Animation sets at load time.
    let name = unsafe {
        if name == "out" {
            kCAMediaTimingFunctionEaseOut
        } else {
            kCAMediaTimingFunctionEaseInEaseOut
        }
    };
    CAMediaTimingFunction::functionWithName(name)
}

/// Sets the from and to values of a basic animation.
fn set_range(animation: &CABasicAnimation, from: &AnyObject, to: &AnyObject) {
    // SAFETY: each caller gives values of the type that its key path takes.
    unsafe { animation.setFromValue(Some(from)) };
    // SAFETY: as above, for the end value.
    unsafe { animation.setToValue(Some(to)) };
}

/// Gives the scale about the center of a view layer, which has its anchor
/// at the bottom-left corner.
pub(crate) fn scale_about_center(size: CGSize, scale: f64) -> CATransform3D {
    let (x, y) = (size.width / 2.0, size.height / 2.0);
    CATransform3D::new_translation(-x, -y, 0.0)
        .concat(CATransform3D::new_scale(scale, scale, 1.0))
        .concat(CATransform3D::new_translation(x, y, 0.0))
}

/// Gives the transform on screen now.
pub(crate) fn shown_transform(layer: &CALayer) -> CATransform3D {
    // SAFETY: the presentation layer is a read-only copy of what is on screen.
    let shown = unsafe { layer.presentationLayer() };
    shown.map_or_else(|| layer.transform(), |shown| shown.transform())
}

/// Springs the layer transform from what is on screen to `to`.
pub(crate) fn spring_to(layer: &CALayer, to: CATransform3D, spring: Spring) {
    let from = shown_transform(layer);
    let animation = CASpringAnimation::animationWithKeyPath(Some(ns_string!("transform")));
    animation.setMass(1.0);
    animation.setStiffness(spring.stiffness);
    animation.setDamping(spring.damping);
    animation.setDuration(animation.settlingDuration());
    set_range(&animation, &boxed(from), &boxed(to));
    layer.setTransform(to);
    layer.addAnimation_forKey(&animation, Some(&NSString::from_str(HOVER_KEY)));
}

/// Sets the transform at once, with no animation.
pub(crate) fn jump_to(layer: &CALayer, to: CATransform3D) {
    layer.removeAnimationForKey(&NSString::from_str(HOVER_KEY));
    layer.setTransform(to);
}

/// Fades the layer opacity from what is on screen to `to` in `seconds`.
pub(crate) fn fade_opacity(layer: &CALayer, to: f32, seconds: f64) {
    // SAFETY: the presentation layer is a read-only copy of what is on screen.
    let shown = unsafe { layer.presentationLayer() };
    let from = shown.map_or_else(|| layer.opacity(), |shown| shown.opacity());
    layer.setOpacity(to);
    fade_number(layer, ns_string!("opacity"), from, to, seconds);
}

/// Adds a fade of the number at `key_path` from `from` to `to`. The caller
/// has set the model value to `to`.
fn fade_number(layer: &CALayer, key_path: &NSString, from: f32, to: f32, seconds: f64) {
    if seconds <= 0.0 {
        return;
    }
    let animation = CABasicAnimation::animationWithKeyPath(Some(key_path));
    animation.setDuration(seconds);
    set_range(&animation, &NSNumber::new_f32(from), &NSNumber::new_f32(to));
    layer.addAnimation_forKey(&animation, Some(key_path));
}

/// Draws the glyph shadow of `shadow`, faded in `seconds` to its full
/// opacity if `visible`, or to none.
pub(crate) fn paint_shadow(layer: &CALayer, shadow: Shadow, visible: bool, seconds: f64) {
    layer.setShadowColor(Some(&cg_color(shadow.color.srgb, 1.0)));
    layer.setShadowRadius(shadow.radius_pt);
    layer.setShadowOffset(CGSize::new(0.0, shadow.offset_y_pt));
    // SAFETY: the presentation layer is a read-only copy of what is on screen.
    let shown = unsafe { layer.presentationLayer() };
    let from = shown.map_or_else(|| layer.shadowOpacity(), |shown| shown.shadowOpacity());
    let to = if visible {
        NSNumber::new_f64(shadow.alpha.clamp(0.0, 1.0)).as_f32()
    } else {
        0.0
    };
    layer.setShadowOpacity(to);
    fade_number(layer, ns_string!("shadowOpacity"), from, to, seconds);
}

/// Builds the gradient layer that tints the circle.
pub(crate) fn gradient_layer(size: CGSize) -> Retained<CAGradientLayer> {
    let gradient = CAGradientLayer::new();
    gradient.setFrame(CGRect::new(CGPoint::ZERO, size));
    gradient.setCornerRadius(size.width / 2.0);
    gradient.setMasksToBounds(true);
    gradient
}

/// The colors of `stops` as an array of `CGColor` objects.
fn gradient_colors(stops: &[Color; 3]) -> Retained<NSArray> {
    let colors: Vec<Retained<CGColor>> = button_look::gradient_colors::<7>(stops)
        .iter()
        .map(|stop| cg_color(stop.srgb, 1.0))
        .collect();
    let objects: Vec<&AnyObject> = colors.iter().map(|color| as_object(color)).collect();
    NSArray::from_slice(&objects)
}

/// Fades the gradient to `stops` at `angle` degrees in `seconds`. With 0
/// seconds it changes at once.
pub(crate) fn paint_gradient(
    gradient: &CAGradientLayer,
    stops: &[Color; 3],
    angle: f64,
    seconds: f64,
) {
    let colors = gradient_colors(stops);
    if seconds > 0.0 {
        // SAFETY: the presentation layer is a read-only copy of what is on screen.
        let shown = unsafe { gradient.presentationLayer() };
        let shown = shown.and_then(|shown| shown.downcast::<CAGradientLayer>().ok());
        let from = shown.and_then(|shown| shown.colors());
        let animation = CABasicAnimation::animationWithKeyPath(Some(ns_string!("colors")));
        animation.setDuration(seconds);
        if let Some(from) = from {
            set_range(&animation, &from, &colors);
            gradient.addAnimation_forKey(&animation, Some(ns_string!("tint")));
        }
    }
    // SAFETY: a gradient takes an array of CGColor objects.
    unsafe { gradient.setColors(Some(&colors)) };
    let ((sx, sy), (ex, ey)) = gradient_points(angle);
    gradient.setStartPoint(CGPoint::new(sx, sy));
    gradient.setEndPoint(CGPoint::new(ex, ey));
}

/// Builds the aura shape layer for a circle of `size`.
pub(crate) fn aura_layer(size: CGSize) -> Retained<CAShapeLayer> {
    let aura = CAShapeLayer::new();
    aura.setFrame(CGRect::new(CGPoint::ZERO, size));
    aura.setHidden(true);
    aura
}

/// Draws `aura` behind the glyph in `color`, or hides the layer.
pub(crate) fn paint_aura(layer: &CAShapeLayer, aura: Option<Aura>, color: Srgb, size: CGSize) {
    let Some(aura) = aura else {
        layer.setHidden(true);
        return;
    };
    let path = CGMutablePath::new();
    let outline = aura_outline(
        aura,
        (size.width / 2.0, size.height / 2.0),
        size.width * 0.42,
        120,
    );
    for (index, (x, y)) in outline.into_iter().enumerate() {
        if index == 0 {
            // SAFETY: the transform is null, so the point is used as it is.
            unsafe { CGMutablePath::move_to_point(Some(&path), core::ptr::null(), x, y) };
        } else {
            // SAFETY: as above, after the first point.
            unsafe { CGMutablePath::add_line_to_point(Some(&path), core::ptr::null(), x, y) };
        }
    }
    CGMutablePath::close_subpath(Some(&path));
    let shape: &CGPath = &path;
    layer.setPath(Some(shape));
    layer.setFillColor(Some(&cg_color(color, aura.opacity)));
    layer.setHidden(false);
}

/// The layers that the loops move.
#[derive(Debug)]
pub(crate) struct LoopTargets<'a> {
    /// The glyph layer, with its anchor at the center.
    pub(crate) glyph: &'a CALayer,
    /// The glass layer, which the hover spring also scales.
    pub(crate) glass: &'a CALayer,
    /// The gradient behind the glyph.
    pub(crate) gradient: &'a CAGradientLayer,
    /// The hover stops, for a hue drift.
    pub(crate) stops: &'a [Color; 3],
    /// The gradient direction, for a sway.
    pub(crate) angle: f64,
}

fn loop_key(index: usize) -> Retained<NSString> {
    NSString::from_str(&format!("{LOOP_KEY}-{index}"))
}

/// A back-and-forth animation of `key_path` from `low` to `high` that
/// starts in the middle, so it does not jump. One period is one cycle.
fn sway(
    key_path: &NSString,
    low: &AnyObject,
    high: &AnyObject,
    period_s: f64,
    additive: bool,
) -> Retained<CABasicAnimation> {
    let animation = CABasicAnimation::animationWithKeyPath(Some(key_path));
    set_range(&animation, low, high);
    let half = period_s.max(1.0) / 2.0;
    animation.setDuration(half);
    animation.setAutoreverses(true);
    animation.setRepeatCount(f32::INFINITY);
    keep_until_stopped(&animation);
    animation.setTimeOffset(half / 2.0);
    animation.setTimingFunction(Some(&ease("in-out")));
    animation.setAdditive(additive);
    animation
}

/// A keyframe loop of `values` over one period, with ease-in-out between
/// each pair.
fn keyframes(
    key_path: &NSString,
    values: &[Retained<AnyObject>],
    period_s: f64,
) -> Retained<CAKeyframeAnimation> {
    let animation = CAKeyframeAnimation::animationWithKeyPath(Some(key_path));
    // SAFETY: each caller gives values of the type that its key path takes.
    unsafe { animation.setValues(Some(&NSArray::from_retained_slice(values))) };
    let eases: Vec<Retained<CAMediaTimingFunction>> =
        values.iter().skip(1).map(|_| ease("in-out")).collect();
    animation.setTimingFunctions(Some(&NSArray::from_retained_slice(&eases)));
    animation.setDuration(period_s.max(1.0));
    animation.setRepeatCount(f32::INFINITY);
    keep_until_stopped(&animation);
    animation
}

/// Keeps a loop on its layer until [`stop_loops`] removes it. A session
/// with no display, such as a background login, completes every animation
/// at once, and a removed loop would leave the hover with no loops.
fn keep_until_stopped(animation: &CAAnimation) {
    animation.setRemovedOnCompletion(false);
}

fn object<T: objc2::Message>(value: Retained<T>) -> Retained<AnyObject> {
    // SAFETY: every Objective-C object is an AnyObject.
    unsafe { Retained::cast_unchecked(value) }
}

/// Starts `kind` as loop number `index`.
pub(crate) fn start_loop(targets: &LoopTargets<'_>, index: usize, motion: Loop) {
    let key = loop_key(index);
    let amp = motion.amplitude;
    match motion.kind {
        LoopKind::Wobble => {
            let (low, high) = (
                NSNumber::new_f64(-amp.to_radians()),
                NSNumber::new_f64(amp.to_radians()),
            );
            let animation = sway(
                ns_string!("transform.rotation.z"),
                &low,
                &high,
                motion.period_s,
                false,
            );
            targets.glyph.addAnimation_forKey(&animation, Some(&key));
        }
        LoopKind::Pulse => {
            // Scale about the center: the layer anchor is its corner. An
            // additive transform concatenates with the hover spring, and two
            // scalings about one center commute.
            let size = targets.glass.bounds().size;
            let values: Vec<Retained<AnyObject>> = (0..=24)
                .map(|step| {
                    let turn = TAU * f64::from(step) / 24.0;
                    object(boxed(scale_about_center(
                        size,
                        amp.mul_add(turn.sin(), 1.0),
                    )))
                })
                .collect();
            let animation = keyframes(ns_string!("transform"), &values, motion.period_s);
            animation.setAdditive(true);
            animation.setTimingFunctions(None);
            targets.glass.addAnimation_forKey(&animation, Some(&key));
        }
        LoopKind::Orbit => {
            // A circle through the start point, so the glyph leaves from where it is.
            let values: Vec<Retained<AnyObject>> = (0..=24)
                .map(|step| {
                    let turn = TAU * f64::from(step) / 24.0;
                    object(point(amp * turn.sin(), amp.mul_add(turn.cos(), -amp)))
                })
                .collect();
            let animation = keyframes(ns_string!("position"), &values, motion.period_s);
            animation.setAdditive(true);
            animation.setTimingFunctions(None);
            targets.glyph.addAnimation_forKey(&animation, Some(&key));
        }
        LoopKind::HueDrift => {
            let values: Vec<Retained<AnyObject>> = hue_drift_frames(targets.stops, amp)
                .iter()
                .map(|frame| object(gradient_colors(frame)))
                .collect();
            let animation = keyframes(ns_string!("colors"), &values, motion.period_s);
            targets.gradient.addAnimation_forKey(&animation, Some(&key));
        }
        LoopKind::GradientSway => {
            let swing =
                [0.0, amp, 0.0, -amp, 0.0].map(|turn| gradient_points(targets.angle + turn));
            let starts: Vec<Retained<AnyObject>> = swing
                .iter()
                .map(|((x, y), _)| object(point(*x, *y)))
                .collect();
            let ends: Vec<Retained<AnyObject>> = swing
                .iter()
                .map(|(_, (x, y))| object(point(*x, *y)))
                .collect();
            let start = keyframes(ns_string!("startPoint"), &starts, motion.period_s);
            let end = keyframes(ns_string!("endPoint"), &ends, motion.period_s);
            targets.gradient.addAnimation_forKey(&start, Some(&key));
            targets
                .gradient
                .addAnimation_forKey(&end, Some(&NSString::from_str(&format!("{key}-end"))));
        }
    }
}

/// Stops every loop with no jump: each layer goes back from where it is on
/// screen. The glyph turn and the glass scale stay at their shown values
/// for the caller to spring back; the glyph position and the gradient
/// direction ease back in `seconds`, or jump back with 0.
pub(crate) fn stop_loops_from_shown(targets: &LoopTargets<'_>, seconds: f64) {
    let glyph_transform = shown_transform(targets.glyph);
    let glass_transform = shown_transform(targets.glass);
    // SAFETY: the presentation layer is a read-only copy of what is on screen.
    let glyph_position = unsafe { targets.glyph.presentationLayer() }
        .map_or_else(|| targets.glyph.position(), |shown| shown.position());
    // SAFETY: as above, for the gradient.
    let gradient = unsafe { targets.gradient.presentationLayer() }
        .and_then(|shown| shown.downcast::<CAGradientLayer>().ok());
    let (start, end) = gradient.map_or_else(
        || (targets.gradient.startPoint(), targets.gradient.endPoint()),
        |shown| (shown.startPoint(), shown.endPoint()),
    );
    stop_loops(targets);
    targets.glyph.setTransform(glyph_transform);
    targets.glass.setTransform(glass_transform);
    ease_point(
        targets.glyph,
        ns_string!("position"),
        glyph_position,
        targets.glyph.position(),
        seconds,
    );
    ease_point(
        targets.gradient,
        ns_string!("startPoint"),
        start,
        targets.gradient.startPoint(),
        seconds,
    );
    ease_point(
        targets.gradient,
        ns_string!("endPoint"),
        end,
        targets.gradient.endPoint(),
        seconds,
    );
}

/// Eases the point at `key_path` from `from` to its model value `to`.
fn ease_point(layer: &CALayer, key_path: &NSString, from: CGPoint, to: CGPoint, seconds: f64) {
    if seconds <= 0.0 || (from.x - to.x).hypot(from.y - to.y) < 1e-6 {
        return;
    }
    let animation = CABasicAnimation::animationWithKeyPath(Some(key_path));
    animation.setDuration(seconds);
    animation.setTimingFunction(Some(&ease("out")));
    set_range(&animation, &NSValue::new(from), &NSValue::new(to));
    layer.addAnimation_forKey(&animation, Some(key_path));
}

/// Stops every loop at once.
fn stop_loops(targets: &LoopTargets<'_>) {
    for index in 0..2 {
        let key = loop_key(index);
        targets.glyph.removeAnimationForKey(&key);
        targets.glass.removeAnimationForKey(&key);
        targets.gradient.removeAnimationForKey(&key);
        targets
            .gradient
            .removeAnimationForKey(&NSString::from_str(&format!("{key}-end")));
    }
}

/// Makes the Symbols framework object for `effect`.
fn symbol_effect(effect: SymbolEffect) -> Retained<NSSymbolEffect> {
    // SAFETY: each constructor is a class method with no arguments.
    unsafe {
        match effect {
            SymbolEffect::Bounce => Retained::into_super(NSSymbolBounceEffect::bounceUpEffect()),
            SymbolEffect::Pulse => Retained::into_super(NSSymbolPulseEffect::effect()),
            SymbolEffect::Wiggle => Retained::into_super(NSSymbolWiggleEffect::effect()),
            SymbolEffect::Breathe => Retained::into_super(NSSymbolBreatheEffect::effect()),
            SymbolEffect::Scale => Retained::into_super(NSSymbolScaleEffect::effect()),
            SymbolEffect::VariableColor => {
                Retained::into_super(NSSymbolVariableColorEffect::effect())
            }
        }
    }
}

/// Plays a symbol effect once.
pub(crate) fn play_symbol_effect(view: &NSImageView, effect: SymbolEffect) {
    let effect = symbol_effect(effect);
    // SAFETY: optionsWithNonRepeating is a class method with no arguments.
    let options = unsafe { NSSymbolEffectOptions::optionsWithNonRepeating_class() };
    // SAFETY: addSymbolEffect:options:animated: takes an effect, options and a BOOL;
    // objc2-app-kit 0.3.2 does not bind it.
    let () =
        unsafe { msg_send![view, addSymbolEffect: &*effect, options: &*options, animated: true] };
}

/// Ends every symbol effect, such as a scale that holds while hovered.
pub(crate) fn end_symbol_effects(view: &NSImageView) {
    // SAFETY: removeAllSymbolEffects is an NSImageView method with no arguments.
    let () = unsafe { msg_send![view, removeAllSymbolEffects] };
}

/// Shows `image` with the symbol replace transition, or with a 0.2 s
/// crossfade if `reduce_motion`.
pub(crate) fn replace_symbol(view: &NSImageView, image: &NSImage, reduce_motion: bool) {
    if reduce_motion {
        if let Some(layer) = view.layer() {
            let fade = CATransition::animation();
            // SAFETY: kCATransitionFade is a constant that Core Animation sets at load time.
            fade.setType(unsafe { kCATransitionFade });
            fade.setDuration(0.2);
            layer.addAnimation_forKey(&fade, Some(ns_string!("crossfade")));
        }
        view.setImage(Some(image));
        return;
    }
    // SAFETY: transition is a class method with no arguments.
    let transition = unsafe { NSSymbolReplaceContentTransition::transition() };
    // SAFETY: setSymbolImage:withContentTransition: takes an image and a content
    // transition; objc2-app-kit 0.3.2 does not bind it.
    let () = unsafe { msg_send![view, setSymbolImage: image, withContentTransition: &*transition] };
}

/// One particle burst: how many, how long and how far.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Burst {
    pub(crate) particles: u32,
    pub(crate) seconds: f64,
    pub(crate) reach: f64,
}

/// Builds one particle that flies from `center` to `end` and fades out.
fn particle(
    center: CGPoint,
    end: CGPoint,
    side: CGFloat,
    color: Srgb,
    seconds: f64,
) -> Retained<CALayer> {
    let dot = CALayer::new();
    dot.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(side, side)));
    dot.setCornerRadius(side / 2.0);
    dot.setBackgroundColor(Some(&cg_color(color, 1.0)));
    dot.setPosition(end);
    dot.setOpacity(0.0);
    let travel = CABasicAnimation::animationWithKeyPath(Some(ns_string!("position")));
    set_range(&travel, &NSValue::new(center), &NSValue::new(end));
    let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
    set_range(&fade, &NSNumber::new_f32(1.0), &NSNumber::new_f32(0.0));
    let parts: [Retained<CAAnimation>; 2] = [
        Retained::into_super(Retained::into_super(travel)),
        Retained::into_super(Retained::into_super(fade)),
    ];
    let group = CAAnimationGroup::animation();
    group.setAnimations(Some(&NSArray::from_retained_slice(&parts)));
    group.setDuration(seconds);
    group.setTimingFunction(Some(&ease("out")));
    dot.addAnimation_forKey(&group, Some(ns_string!("burst")));
    dot
}

/// Fires a particle burst from `center` in the colors of `stops`. The
/// particles are made for this burst only, and leave the layer tree when
/// their animation ends, so nothing stays in memory after the burst.
pub(crate) fn burst(container: &CALayer, center: CGPoint, shape: Burst, stops: &[Color; 3]) {
    // SAFETY: no sublayers is a valid value; it removes a burst that still runs.
    unsafe { container.setSublayers(None) };
    let count = shape.particles.clamp(1, 60);
    let seconds = shape.seconds.clamp(0.2, 1.0);
    let particles: Vec<Retained<CALayer>> = (0..count)
        .map(|index| {
            let angle = TAU * f64::from(index) / f64::from(count) + PI / f64::from(count);
            // Mix the reach and size, so the burst looks loose, not like a ring.
            let reach = shape.reach * if index % 2 == 0 { 1.0 } else { 0.68 };
            let side: CGFloat = if index % 3 == 0 { 5.0 } else { 3.5 };
            let end = CGPoint::new(
                reach.mul_add(angle.cos(), center.x),
                reach.mul_add(angle.sin(), center.y),
            );
            let color = stops
                .get(usize::try_from(index % 3).unwrap_or_default())
                .map_or(
                    Srgb {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                    },
                    |stop| stop.srgb,
                );
            particle(center, end, side, color, seconds)
        })
        .collect();
    CATransaction::begin();
    // Remove only this burst's particles: a newer burst may run by then.
    let done = particles.clone();
    let release = RcBlock::new(move || done.iter().for_each(|dot| dot.removeFromSuperlayer()));
    // SAFETY: the block owns what it uses, and Core Animation calls it once on
    // the main thread when this transaction's animations end.
    unsafe { CATransaction::setCompletionBlock(Some(&release)) };
    for dot in &particles {
        container.addSublayer(dot);
    }
    CATransaction::commit();
}

/// Gives how many particles the last burst made.
pub(crate) fn burst_size(container: &CALayer) -> usize {
    // SAFETY: sublayers gives a copy of the layer list.
    unsafe { container.sublayers() }.map_or(0, |layers| layers.count())
}

/// Gives the keys of the animations on `layer`.
pub(crate) fn animation_keys(layer: &CALayer) -> Vec<String> {
    layer
        .animationKeys()
        .map_or_default(|keys| keys.iter().map(|key| key.to_string()).collect())
}

#[cfg(test)]
mod tests {
    use objc2_foundation::{NSNumber, ns_string};

    use super::{keyframes, object, sway};

    /// A session with no display, such as the CI login in the background,
    /// completes every animation at its first commit. A loop must stay.
    #[test]
    fn loops_stay_when_core_animation_completes_them() {
        let (low, high) = (NSNumber::new_f64(-1.0), NSNumber::new_f64(1.0));
        let swaying = sway(ns_string!("opacity"), &low, &high, 2.0, false);
        let values = [object(low), object(high)];
        let looping = keyframes(ns_string!("opacity"), &values, 2.0);
        assert!(!swaying.isRemovedOnCompletion());
        assert!(!looping.isRemovedOnCompletion());
    }
}
