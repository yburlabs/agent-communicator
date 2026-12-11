//! The figure: one curve, drawn by 3 shape layers, in 3 modes.
//!
//! The line draws the curve. The echo draws it again, faint and a little
//! later. The comet is a short bright piece of the line that runs along
//! it. The spin layer turns the figure, the throb layer inside it swells
//! it for a moment as it sheds a pulse, and the swell layer inside that
//! scales it with the sound level.
//!
//! The modes:
//!
//! - Idle: the figure morphs a little around its curve, slowly.
//! - Hover: it melts from one figure into the next, of another family,
//!   one morph per call to [`FigureLayers::wander`].
//! - Listening: the shape on screen at the click freezes. The comet runs
//!   on it, the figure turns, and the sound level swells it.
//!
//! Core Animation morphs the paths: each mode or step builds its paths
//! once, and the render server blends them on every frame. Every path has
//! the same number of points, so any figure can melt into any other.
#![expect(
    unsafe_code,
    reason = "Core Animation takes untyped values and reads the presentation layer"
)]

use core::cell::Cell;
use core::f64::consts::TAU;

use button_look::{FIGURE_SHARE, figure_frames, next_figure};
use button_look_contract::{Curve, Figure, Srgb, Throb};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFRetained, CFType, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGMutablePath, CGPath};
use objc2_foundation::{NSArray, NSNumber, NSString, ns_string};
use objc2_quartz_core::{
    CAAnimation, CABasicAnimation, CACurrentMediaTime, CAFrameRateRange, CAKeyframeAnimation,
    CALayer, CAMediaTiming, CAMediaTimingFunction, CAShapeLayer, CATransaction, CATransform3D,
    CATransition, NSValueCATransform3DAdditions, kCAFillModeBackwards, kCALineCapRound,
    kCALineJoinRound, kCAMediaTimingFunctionEaseInEaseOut, kCAMediaTimingFunctionEaseOut,
    kCAMediaTimingFunctionLinear, kCATransitionFade,
};

use super::aurora::Mode;
use super::render::ns_color;
use super::style::{FigureMotion, morph_steps, swell_scale};

/// The points on each path. Every path of a figure has this many, so Core
/// Animation can blend any 2 of them.
const POINTS: usize = 600;
/// The keyframes of one morph cycle, out and back.
const MORPH_STEPS: u32 = 16;
/// The comet width, relative to the line width.
const COMET_WIDTH: f64 = 1.9;
/// The time in which a new shape or mode blends in, in seconds.
const BLEND_SECONDS: f64 = 0.45;
/// The time in which the swell follows a new sound level, in seconds.
const SWELL_SECONDS: f64 = 0.12;
/// The highest frame rate of the idle morph, as for the aurora.
const IDLE_FRAME_RATE: f32 = 15.0;
/// The time of one hover step, as a share of the morph period: a melt
/// into the next figure, then a short hold.
const HOP_SHARE: f64 = 0.75;
/// The share of a hover step that the melt takes.
const MELT_SHARE: f64 = 0.8;

/// The key of the morph of the line and the echo.
const MORPH_KEY: &str = "figure-morph";
/// The key of the comet head.
const COMET_END_KEY: &str = "figure-comet-end";
/// The key of the comet tail.
const COMET_START_KEY: &str = "figure-comet-start";
/// The key of the turn of the figure.
const SPIN_KEY: &str = "figure-spin";
/// The key of one melt into the next figure on hover. It ends on its own.
const WANDER_KEY: &str = "figure-wander";
/// The key of the throbs at each beat, and of one throb.
const THROB_BEAT_KEY: &str = "figure-throb-beat";
const THROB_ONCE_KEY: &str = "figure-throb-once";
/// How much a throb of strength 1 swells the figure.
const THROB_SCALE: f64 = 0.1;
/// How much bolder a throb of strength 1 makes the line, as a share of
/// its width.
const THROB_WIDTH: f64 = 0.7;
/// The keys of the animations that loop while a mode lasts.
const FLOW_KEYS: [&str; 4] = [MORPH_KEY, COMET_END_KEY, COMET_START_KEY, SPIN_KEY];

/// The spin, swell and shape layers of the figure.
#[derive(Debug)]
pub(crate) struct FigureLayers {
    spin: Retained<CALayer>,
    throb: Retained<CALayer>,
    swell: Retained<CALayer>,
    echo: Retained<CAShapeLayer>,
    line: Retained<CAShapeLayer>,
    comet: Retained<CAShapeLayer>,
    /// The curve that the figure is on, or `None` before the first show.
    /// A melt on hover moves it to the next curve.
    current: Cell<Option<Curve>>,
    /// The number of melts so far.
    steps: Cell<u64>,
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
        let throb = CALayer::new();
        throb.setFrame(frame);
        spin.addSublayer(&throb);
        let swell = CALayer::new();
        swell.setFrame(frame);
        throb.addSublayer(&swell);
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
            throb,
            swell,
            echo,
            line,
            comet,
            current: Cell::new(None),
            steps: Cell::new(0),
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

    /// The curve that the figure is on: the last one that it melted into,
    /// or the curve of `figure`.
    pub(crate) fn curve(&self, figure: &Figure) -> Curve {
        self.current.get().unwrap_or(figure.curve)
    }

    /// The time of one hover step, in seconds.
    pub(crate) fn hop_seconds(figure: &Figure) -> f64 {
        figure.morph_period_s * HOP_SHARE
    }

    /// Shows `figure` in `mode`. It stops the loops of the last mode and
    /// starts from what is on screen, so nothing jumps.
    ///
    /// - Idle morphs a little around the current curve.
    /// - Hover holds the shape on screen; [`Self::wander`] moves it on.
    /// - Listening freezes the shape on screen.
    ///
    /// With `reduce`, the figure holds still and changes with a crossfade
    /// of `fade` seconds.
    pub(crate) fn show(&self, figure: &Figure, mode: Mode, reduce: bool, fade: f64) {
        let motion = FigureMotion::of(mode == Mode::Idle, mode == Mode::Listening);
        let size = self.spin.bounds().size;
        let curve = self.curve(figure);
        self.current.set(Some(curve));
        let on_screen = [&self.echo, &self.line].map(|layer| shown_path(layer));
        let comet_shown = {
            // SAFETY: the presentation layer is a read-only copy of what is on screen.
            let shown = unsafe { self.comet.presentationLayer() };
            shown.map_or_else(|| self.comet.opacity(), |shown| shown.opacity())
        };
        let [echo_shown, line_shown] = on_screen;
        quietly(|| {
            self.remove_flow();
            if reduce {
                let built = figure_frames(&curve, &[0.0], POINTS)
                    .first()
                    .map(|points| build_path(points, size));
                let frozen = line_shown.as_deref().filter(|_| mode == Mode::Listening);
                let path: Option<&CGPath> = frozen.or_else(|| built.as_deref().map(|p| &**p));
                let crossfade = CATransition::animation();
                // SAFETY: kCATransitionFade is a constant that Core Animation sets at load time.
                crossfade.setType(unsafe { kCATransitionFade });
                crossfade.setDuration(fade);
                self.swell
                    .addAnimation_forKey(&crossfade, Some(ns_string!("figure-crossfade")));
                for layer in [&self.echo, &self.line, &self.comet] {
                    layer.setPath(path);
                }
                self.echo.setOpacity(0.0);
                self.comet.setOpacity(0.0);
                self.spin
                    .setTransform(CATransform3D::new_scale(1.0, 1.0, 1.0));
                return;
            }
            let period = figure.morph_period_s * motion.pace;
            let now = self.spin.convertTime_fromLayer(CACurrentMediaTime(), None);
            if mode == Mode::Idle {
                self.morph_around(&curve, figure, period, now, &[echo_shown, line_shown]);
            } else {
                self.hold(echo_shown.as_deref(), line_shown.as_deref());
            }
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

    /// Loops a small morph around `curve` on the line and the echo, after a
    /// blend from what is on screen.
    fn morph_around(
        &self,
        curve: &Curve,
        figure: &Figure,
        period: f64,
        now: f64,
        on_screen: &[Option<Retained<CGPath>>; 2],
    ) {
        let motion = FigureMotion::of(true, false);
        let size = self.spin.bounds().size;
        let steps = morph_steps(motion.reach, MORPH_STEPS);
        let paths: Vec<_> = figure_frames(curve, &steps, POINTS)
            .iter()
            .map(|points| build_path(points, size))
            .collect();
        let first = paths.first().cloned();
        for ((layer, lag), from) in [(&self.echo, figure.echo_lag), (&self.line, 0.0)]
            .into_iter()
            .zip(on_screen)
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
            cap_rate(&morph, Mode::Idle);
            layer.addAnimation_forKey(&morph, Some(&NSString::from_str(MORPH_KEY)));
        }
        self.comet.setPath(first.as_deref().map(|path| &**path));
    }

    /// Holds the shape on screen, as hover and listening start: the line
    /// keeps `line_shown`, and the echo blends into it from `echo_shown`.
    fn hold(&self, echo_shown: Option<&CGPath>, line_shown: Option<&CGPath>) {
        let model = self.line.path();
        let held = line_shown.or(model.as_deref());
        for layer in [&self.echo, &self.line, &self.comet] {
            layer.setPath(held);
        }
        if let Some(from) = echo_shown {
            blend_from(&self.echo, from, BLEND_SECONDS);
        }
    }

    /// Melts the figure from the shape on screen into the next figure, of
    /// another family, at the next step of the look `serial`. It builds
    /// one path, and Core Animation does the rest. The echo follows a
    /// little later, and the comet runs on the line.
    pub(crate) fn wander(&self, figure: &Figure, serial: u64) {
        let step = self.steps.get() + 1;
        self.steps.set(step);
        let (curve, morph) = next_figure(&self.curve(figure), serial, step);
        self.current.set(Some(curve));
        let size = self.spin.bounds().size;
        let Some(built) = figure_frames(&curve, &[morph], POINTS)
            .first()
            .map(|points| build_path(points, size))
        else {
            return;
        };
        let target: &CGPath = &built;
        let melt = Self::hop_seconds(figure) * MELT_SHARE;
        let on_screen = [&self.echo, &self.line, &self.comet].map(|layer| shown_path(layer));
        let now = self.spin.convertTime_fromLayer(CACurrentMediaTime(), None);
        quietly(|| {
            for ((layer, lag), from) in [
                (&self.echo, figure.echo_lag),
                (&self.line, 0.0),
                (&self.comet, 0.0),
            ]
            .into_iter()
            .zip(on_screen)
            {
                layer.removeAnimationForKey(&NSString::from_str(MORPH_KEY));
                layer.setPath(Some(target));
                let Some(from) = from else {
                    continue;
                };
                let animation = CABasicAnimation::animationWithKeyPath(Some(ns_string!("path")));
                animation.setDuration(melt);
                animation.setTimingFunction(Some(&ease()));
                // SAFETY: a shape layer path takes a CGPath.
                unsafe { animation.setFromValue(Some(path_object(&from))) };
                // The echo shows its start shape until its delay ends.
                animation.setBeginTime(lag.mul_add(melt, now));
                // SAFETY: the fill mode is a constant that Core Animation sets at load time.
                animation.setFillMode(unsafe { kCAFillModeBackwards });
                layer.addAnimation_forKey(&animation, Some(&NSString::from_str(WANDER_KEY)));
            }
        });
    }

    /// Gives the number of melts into a next figure so far.
    pub(crate) const fn steps(&self) -> u64 {
        self.steps.get()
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
            for key in [MORPH_KEY, COMET_END_KEY, COMET_START_KEY, WANDER_KEY] {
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

    /// Plays `throb`: the figure swells and its line grows bolder, then
    /// settles. A repeating throb replaces the last one; one throb plays
    /// over it.
    pub(crate) fn throb(&self, throb: Throb) {
        let (key, begin, every, rise, fall, strength, repeat) = match throb {
            Throb::Stop => {
                for layer in [&*self.throb, &self.line] {
                    layer.removeAnimationForKey(&NSString::from_str(THROB_BEAT_KEY));
                }
                return;
            }
            Throb::Repeat {
                begin,
                every,
                rise,
                fall,
                strength,
            } => (THROB_BEAT_KEY, begin, every, rise, fall, strength, true),
            Throb::Once {
                begin,
                rise,
                fall,
                strength,
            } => (
                THROB_ONCE_KEY,
                begin,
                rise + fall,
                rise,
                fall,
                strength,
                false,
            ),
        };
        let (rise, fall) = (rise.max(0.01), fall.max(0.01));
        let every = every.max(rise + fall);
        let times = [0.0, rise / every, (rise + fall) / every, 1.0];
        let strength = strength.clamp(0.0, 1.0);
        let scale = THROB_SCALE.mul_add(strength, 1.0);
        let bolder = self.line.lineWidth() * THROB_WIDTH * strength;
        let begin = self.throb.convertTime_fromLayer(begin, None);
        let swell = throb_keyframes(ns_string!("transform.scale"), [1.0, scale, 1.0, 1.0], times);
        let line = throb_keyframes(ns_string!("lineWidth"), [0.0, bolder, 0.0, 0.0], times);
        line.setAdditive(true);
        for (layer, animation) in [(&*self.throb, swell), (&*self.line, line)] {
            animation.setDuration(every);
            animation.setBeginTime(begin);
            if repeat {
                forever(&animation);
            }
            layer.addAnimation_forKey(&animation, Some(&NSString::from_str(key)));
        }
    }

    /// Counts the throbs that play or repeat now.
    pub(crate) fn throbs(&self) -> usize {
        [THROB_BEAT_KEY, THROB_ONCE_KEY]
            .into_iter()
            .filter(|key| {
                // SAFETY: animationForKey: gives a read-only copy of the animation.
                unsafe { self.throb.animationForKey(&NSString::from_str(key)) }.is_some()
            })
            .count()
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

/// A throb's keyframes of `key`: up fast to the peak, back with ease, then
/// at rest to the next beat.
fn throb_keyframes(
    key: &NSString,
    values: [f64; 4],
    times: [f64; 4],
) -> Retained<CAKeyframeAnimation> {
    let animation = CAKeyframeAnimation::animationWithKeyPath(Some(key));
    let values = values.map(NSNumber::new_f64);
    let times = times.map(NSNumber::new_f64);
    // SAFETY: the names are constants that Core Animation sets at load time.
    let curves = unsafe {
        [
            kCAMediaTimingFunctionEaseOut,
            kCAMediaTimingFunctionEaseInEaseOut,
            kCAMediaTimingFunctionLinear,
        ]
    }
    .map(CAMediaTimingFunction::functionWithName);
    // SAFETY: a scale and a line width take numbers.
    unsafe { animation.setValues(Some(&*NSArray::from_retained_slice(&values.map(object)))) };
    animation.setKeyTimes(Some(&NSArray::from_retained_slice(&times)));
    animation.setTimingFunctions(Some(&NSArray::from_retained_slice(&curves)));
    animation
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
