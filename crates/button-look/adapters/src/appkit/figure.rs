//! The figure: one curve, drawn by 3 shape layers, in 3 modes.
//!
//! The line draws the curve. The echo draws it again, faint and a little
//! later. The comet is a short bright piece of the line that runs along
//! it. The spin layer turns the figure, and the swell layer inside it
//! scales it with the sound level.
//!
//! Core Animation morphs the paths: each mode builds its keyframe paths
//! once, and the render server blends them on every frame. No path is
//! built again while a mode lasts.
#![expect(
    unsafe_code,
    reason = "Core Animation takes untyped values and reads the presentation layer"
)]

use core::f64::consts::TAU;

use button_look::figure_frames;
use button_look_contract::{Figure, Srgb};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFRetained, CFType, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGMutablePath, CGPath};
use objc2_foundation::{NSArray, NSNumber, NSString, ns_string};
use objc2_quartz_core::{
    CAAnimation, CABasicAnimation, CACurrentMediaTime, CAFrameRateRange, CAKeyframeAnimation,
    CALayer, CAMediaTiming, CAMediaTimingFunction, CAShapeLayer, CATransaction, CATransform3D,
    CATransition, NSValueCATransform3DAdditions, kCALineCapRound, kCALineJoinRound,
    kCAMediaTimingFunctionEaseInEaseOut, kCATransitionFade,
};

use super::aurora::Mode;
use super::render::ns_color;
use super::style::{FigureMotion, morph_steps, swell_scale};

/// The points on each path. Every path of a figure has this many, so Core
/// Animation can blend any 2 of them.
const POINTS: usize = 600;
/// The keyframes of one morph cycle, out and back.
const MORPH_STEPS: u32 = 16;
/// The share of the circle radius that the figure fills.
const FIGURE_SHARE: f64 = 0.58;
/// The comet width, relative to the line width.
const COMET_WIDTH: f64 = 1.9;
/// The time in which a new shape or mode blends in, in seconds.
const BLEND_SECONDS: f64 = 0.45;
/// The time in which the swell follows a new sound level, in seconds.
const SWELL_SECONDS: f64 = 0.12;
/// The highest frame rate of the idle morph, as for the aurora.
const IDLE_FRAME_RATE: f32 = 15.0;

/// The key of the morph of the line and the echo.
const MORPH_KEY: &str = "figure-morph";
/// The key of the comet head.
const COMET_END_KEY: &str = "figure-comet-end";
/// The key of the comet tail.
const COMET_START_KEY: &str = "figure-comet-start";
/// The key of the turn of the figure.
const SPIN_KEY: &str = "figure-spin";
/// The keys of the animations that loop while a mode lasts.
const FLOW_KEYS: [&str; 4] = [MORPH_KEY, COMET_END_KEY, COMET_START_KEY, SPIN_KEY];

/// The spin, swell and shape layers of the figure.
#[derive(Debug)]
pub(crate) struct FigureLayers {
    spin: Retained<CALayer>,
    swell: Retained<CALayer>,
    echo: Retained<CAShapeLayer>,
    line: Retained<CAShapeLayer>,
    comet: Retained<CAShapeLayer>,
}

fn object<T: objc2::Message>(value: Retained<T>) -> Retained<AnyObject> {
    // SAFETY: every Objective-C object is an AnyObject.
    unsafe { Retained::cast_unchecked(value) }
}

/// Gives a `CGPath` as an object for an `NSArray` or an animation value.
fn path_object(path: &CGPath) -> &AnyObject {
    let cf: &CFType = path;
    cf.as_ref()
}

fn ease() -> Retained<CAMediaTimingFunction> {
    // SAFETY: the name is a constant that Core Animation sets at load time.
    CAMediaTimingFunction::functionWithName(unsafe { kCAMediaTimingFunctionEaseInEaseOut })
}

/// Runs `body` with no implicit animations: only the explicit ones show.
fn quietly(body: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    body();
    CATransaction::commit();
}

/// The path on screen now, or the model path.
fn shown_path(layer: &CAShapeLayer) -> Option<Retained<CGPath>> {
    // SAFETY: the presentation layer is a read-only copy of what is on screen.
    let shown = unsafe { layer.presentationLayer() }
        .and_then(|shown| shown.downcast::<CAShapeLayer>().ok());
    shown
        .and_then(|shown| shown.path())
        .or_else(|| layer.path())
}

/// Builds a closed path through `points`, which are in the unit circle,
/// for a layer of `size`.
fn build_path(points: &[(f64, f64)], size: CGSize) -> CFRetained<CGMutablePath> {
    let (cx, cy) = (size.width / 2.0, size.height / 2.0);
    let radius = FIGURE_SHARE * size.width / 2.0;
    let path = CGMutablePath::new();
    for (index, (x, y)) in points.iter().enumerate() {
        let (px, py) = (x.mul_add(radius, cx), y.mul_add(radius, cy));
        if index == 0 {
            // SAFETY: the transform is null, so the point is used as it is.
            unsafe { CGMutablePath::move_to_point(Some(&path), core::ptr::null(), px, py) };
        } else {
            // SAFETY: as above, after the first point.
            unsafe { CGMutablePath::add_line_to_point(Some(&path), core::ptr::null(), px, py) };
        }
    }
    CGMutablePath::close_subpath(Some(&path));
    path
}

/// Caps the frame rate of an idle loop.
fn cap_rate(animation: &CAAnimation, mode: Mode) {
    if mode == Mode::Idle {
        animation.setPreferredFrameRateRange(CAFrameRateRange {
            minimum: IDLE_FRAME_RATE / 2.0,
            maximum: IDLE_FRAME_RATE,
            preferred: IDLE_FRAME_RATE,
        });
    }
}

/// Keeps a loop on its layer until it is removed: a session with no
/// display completes every animation at once.
fn forever(animation: &CAAnimation) {
    animation.setRepeatCount(f32::INFINITY);
    animation.setRemovedOnCompletion(false);
}

/// Blends `layer` from the path on screen to its model path.
fn blend_from(layer: &CAShapeLayer, from: &CGPath, seconds: f64) {
    let blend = CABasicAnimation::animationWithKeyPath(Some(ns_string!("path")));
    blend.setDuration(seconds);
    blend.setTimingFunction(Some(&ease()));
    // SAFETY: a shape layer path takes a CGPath.
    unsafe { blend.setFromValue(Some(path_object(from))) };
    layer.addAnimation_forKey(&blend, Some(ns_string!("figure-blend")));
}

/// A linear loop of `key_path` from `from` to `to` over `seconds`.
fn run(key_path: &NSString, from: f64, to: f64, seconds: f64) -> Retained<CABasicAnimation> {
    let animation = CABasicAnimation::animationWithKeyPath(Some(key_path));
    // SAFETY: each caller gives a number for a number key path.
    unsafe {
        animation.setFromValue(Some(&NSNumber::new_f64(from)));
        animation.setToValue(Some(&NSNumber::new_f64(to)));
    };
    animation.setDuration(seconds.max(0.5));
    forever(&animation);
    animation
}

/// Converts a 0..=1 opacity to the `f32` that a layer takes.
fn opacity(value: f64) -> f32 {
    NSNumber::new_f64(value.clamp(0.0, 1.0)).as_f32()
}

impl FigureLayers {
    /// Builds the figure for a circle of `size`, with no path yet.
    pub(crate) fn new(size: CGSize) -> Self {
        let frame = CGRect::new(CGPoint::ZERO, size);
        let spin = CALayer::new();
        spin.setFrame(frame);
        let swell = CALayer::new();
        swell.setFrame(frame);
        spin.addSublayer(&swell);
        let shape = || {
            let layer = CAShapeLayer::new();
            layer.setFrame(frame);
            layer.setFillColor(None);
            // SAFETY: the cap and join names are constants that Core Animation sets at load time.
            unsafe {
                layer.setLineCap(kCALineCapRound);
                layer.setLineJoin(kCALineJoinRound);
            };
            swell.addSublayer(&layer);
            layer
        };
        let echo = shape();
        let line = shape();
        let comet = shape();
        comet.setOpacity(0.0);
        Self {
            spin,
            swell,
            echo,
            line,
            comet,
        }
    }

    /// The layer that holds the whole figure.
    pub(crate) fn root(&self) -> &CALayer {
        &self.spin
    }

    /// Paints the figure in `color`. The color fades in `seconds`, or
    /// changes at once with 0.
    pub(crate) fn paint(&self, figure: &Figure, color: Srgb, seconds: f64) {
        let radius = self.spin.bounds().size.width / 2.0;
        let width = figure.line_width * radius;
        let stroke = ns_color(color, 1.0).CGColor();
        quietly(|| {
            for (layer, scale) in [
                (&self.echo, 1.0),
                (&self.line, 1.0),
                (&self.comet, COMET_WIDTH),
            ] {
                if seconds > 0.0
                    && let Some(from) = layer.strokeColor()
                {
                    let fade =
                        CABasicAnimation::animationWithKeyPath(Some(ns_string!("strokeColor")));
                    fade.setDuration(seconds);
                    let cf: &CFType = &from;
                    // SAFETY: a stroke color takes a CGColor.
                    unsafe { fade.setFromValue(Some(cf.as_ref())) };
                    layer.addAnimation_forKey(&fade, Some(ns_string!("figure-color")));
                }
                layer.setStrokeColor(Some(&stroke));
                layer.setLineWidth(width * scale);
            }
        });
    }

    /// Shows `figure` in `mode`. It stops the loops of the last mode and
    /// blends every path from what is on screen, so nothing jumps. With
    /// `reduce`, the figure holds one still shape and changes with a
    /// crossfade of `fade` seconds.
    pub(crate) fn show(&self, figure: &Figure, mode: Mode, reduce: bool, fade: f64) {
        let motion = FigureMotion::of(mode == Mode::Idle, mode == Mode::Listening);
        let size = self.spin.bounds().size;
        let on_screen = [&self.echo, &self.line].map(|layer| shown_path(layer));
        let comet_shown = {
            // SAFETY: the presentation layer is a read-only copy of what is on screen.
            let shown = unsafe { self.comet.presentationLayer() };
            shown.map_or_else(|| self.comet.opacity(), |shown| shown.opacity())
        };
        quietly(|| {
            self.remove_flow();
            if reduce {
                let still = figure_frames(&figure.curve, &[motion.still], POINTS);
                let path = still.first().map(|points| build_path(points, size));
                let crossfade = CATransition::animation();
                // SAFETY: kCATransitionFade is a constant that Core Animation sets at load time.
                crossfade.setType(unsafe { kCATransitionFade });
                crossfade.setDuration(fade);
                self.swell
                    .addAnimation_forKey(&crossfade, Some(ns_string!("figure-crossfade")));
                for layer in [&self.echo, &self.line, &self.comet] {
                    layer.setPath(path.as_deref().map(|path| &**path));
                }
                self.echo.setOpacity(0.0);
                self.comet.setOpacity(0.0);
                self.spin
                    .setTransform(CATransform3D::new_scale(1.0, 1.0, 1.0));
                return;
            }
            let steps = morph_steps(motion.reach, MORPH_STEPS);
            let paths: Vec<_> = figure_frames(&figure.curve, &steps, POINTS)
                .iter()
                .map(|points| build_path(points, size))
                .collect();
            let first = paths.first().cloned();
            let period = figure.morph_period_s * motion.pace;
            let now = self.spin.convertTime_fromLayer(CACurrentMediaTime(), None);
            for ((layer, lag), from) in [(&self.echo, figure.echo_lag), (&self.line, 0.0)]
                .into_iter()
                .zip(&on_screen)
            {
                layer.setPath(first.as_deref().map(|path| &**path));
                let delay = lag.mul_add(period, BLEND_SECONDS);
                if let Some(from) = from {
                    blend_from(layer, from, delay);
                }
                let values: Vec<&AnyObject> = paths.iter().map(|path| path_object(path)).collect();
                let morph = CAKeyframeAnimation::animationWithKeyPath(Some(ns_string!("path")));
                // SAFETY: a shape layer path takes CGPath values.
                unsafe { morph.setValues(Some(&NSArray::from_slice(&values))) };
                morph.setDuration(period.max(1.0));
                morph.setBeginTime(now + delay);
                forever(&morph);
                cap_rate(&morph, mode);
                layer.addAnimation_forKey(&morph, Some(&NSString::from_str(MORPH_KEY)));
            }
            self.comet.setPath(first.as_deref().map(|path| &**path));
            fade_to(
                &self.echo,
                opacity(motion.echo),
                self.echo.opacity(),
                BLEND_SECONDS,
            );
            let comet_to = if motion.comet_pace.is_some() {
                1.0
            } else {
                0.0
            };
            fade_to(&self.comet, comet_to, comet_shown, BLEND_SECONDS);
            if let Some(pace) = motion.comet_pace {
                self.start_comet(figure, period, pace / motion.pace, now + BLEND_SECONDS);
            }
            if let Some(pace) = motion.spin_pace {
                let spin = run(
                    ns_string!("transform.rotation.z"),
                    0.0,
                    TAU,
                    figure.morph_period_s * pace,
                );
                spin.setAdditive(true);
                self.spin
                    .addAnimation_forKey(&spin, Some(&NSString::from_str(SPIN_KEY)));
            }
        });
    }

    /// Runs the comet along the curve: one lap takes `pace` morph periods.
    /// It morphs with the line.
    fn start_comet(&self, figure: &Figure, period: f64, pace: f64, begin: f64) {
        // SAFETY: animationForKey: gives a read-only copy of the animation.
        let morph = unsafe { self.line.animationForKey(&NSString::from_str(MORPH_KEY)) };
        if let Some(morph) = morph {
            self.comet
                .addAnimation_forKey(&morph, Some(&NSString::from_str(MORPH_KEY)));
        }
        let lap = period * pace;
        let length = figure.comet.clamp(0.01, 0.5);
        self.comet.setStrokeStart(0.0);
        self.comet.setStrokeEnd(length);
        for (key_path, from, to, key) in [
            (ns_string!("strokeEnd"), length, 1.0, COMET_END_KEY),
            (
                ns_string!("strokeStart"),
                0.0,
                1.0 - length,
                COMET_START_KEY,
            ),
        ] {
            let animation = run(key_path, from, to, lap);
            animation.setBeginTime(begin);
            self.comet
                .addAnimation_forKey(&animation, Some(&NSString::from_str(key)));
        }
    }

    fn remove_flow(&self) {
        for layer in [&self.echo, &self.line, &self.comet] {
            for key in [MORPH_KEY, COMET_END_KEY, COMET_START_KEY] {
                layer.removeAnimationForKey(&NSString::from_str(key));
            }
        }
        self.spin
            .removeAnimationForKey(&NSString::from_str(SPIN_KEY));
    }

    /// Swells the figure to the scale of the sound `level`, 0 to 1. It
    /// eases from the scale on screen, or jumps with `smooth` false.
    pub(crate) fn swell(&self, level: f32, smooth: bool) {
        let to = swell_scale(f64::from(level));
        // SAFETY: the presentation layer is a read-only copy of what is on screen.
        let shown = unsafe { self.swell.presentationLayer() };
        let from = shown.map_or_else(|| self.swell.transform(), |shown| shown.transform());
        quietly(|| {
            self.swell
                .setTransform(CATransform3D::new_scale(to, to, 1.0));
            if smooth {
                let animation =
                    CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform")));
                animation.setDuration(SWELL_SECONDS);
                // SAFETY: valueWithCATransform3D: boxes a plain struct, which a transform takes.
                unsafe {
                    animation.setFromValue(Some(&object(
                        objc2_foundation::NSValue::valueWithCATransform3D(from),
                    )));
                };
                self.swell
                    .addAnimation_forKey(&animation, Some(ns_string!("figure-swell")));
            } else {
                self.swell.removeAnimationForKey(ns_string!("figure-swell"));
            }
        });
    }

    /// Gives the scale that the swell goes to.
    pub(crate) fn swell_target(&self) -> f64 {
        self.swell.transform().m11
    }

    /// Tells if the line has a path.
    pub(crate) fn is_drawn(&self) -> bool {
        self.line.path().is_some()
    }

    /// Counts the morph, comet and spin animations that run now.
    pub(crate) fn flows(&self) -> usize {
        let keys = |layer: &CALayer| {
            layer
                .animationKeys()
                .map_or_default(|keys| keys.iter().map(|key| key.to_string()).collect::<Vec<_>>())
        };
        [&*self.spin, &self.echo, &self.line, &self.comet]
            .into_iter()
            .flat_map(keys)
            .filter(|key| FLOW_KEYS.contains(&key.as_str()))
            .count()
    }
}

/// Fades the opacity of `layer` from `from` to `to`.
fn fade_to(layer: &CALayer, to: f32, from: f32, seconds: f64) {
    layer.setOpacity(to);
    if (from - to).abs() < f32::EPSILON {
        return;
    }
    let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
    fade.setDuration(seconds);
    // SAFETY: an opacity takes a number.
    unsafe { fade.setFromValue(Some(&NSNumber::new_f32(from))) };
    layer.addAnimation_forKey(&fade, Some(ns_string!("figure-fade")));
}
