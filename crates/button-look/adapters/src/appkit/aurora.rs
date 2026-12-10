//! The aurora: soft color blobs inside the glass circle, in 3 modes.
//!
//! Each blob is a radial gradient from its color to clear. The field
//! layer turns, the swell layer inside it scales with the sound level, and
//! the blobs inside that drift and breathe. A change of mode or look
//! springs every blob from where it is on screen, so nothing jumps.
#![expect(
    unsafe_code,
    reason = "Core Animation takes untyped values and reads the presentation layer"
)]

use core::f64::consts::TAU;

use button_look_contract::{AURORA_BLOBS, Aurora, Blob, Color};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFType, CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGColor;
use objc2_foundation::{NSArray, NSNumber, NSString, NSValue, ns_string};
use objc2_quartz_core::{
    CAAnimation, CABasicAnimation, CAFrameRateRange, CAGradientLayer, CAKeyframeAnimation, CALayer,
    CAMediaTiming, CAMediaTimingFunction, CASpringAnimation, CATransaction, CATransform3D,
    CATransition, NSValueCATransform3DAdditions, kCAGradientLayerRadial,
    kCAMediaTimingFunctionEaseInEaseOut, kCAMediaTimingFunctionEaseOut, kCATransitionFade,
};

use super::render::ns_color;
use super::style::{AuroraMotion, breath_scales, drift_offsets, swell_scale};

/// The key of the drift of a blob.
const DRIFT_KEY: &str = "aurora-drift";
/// The key of the breath of a blob.
const BREATH_KEY: &str = "aurora-breath";
/// The key of the turn of the field.
const TURN_KEY: &str = "aurora-turn";
/// The keys of the animations that loop while a mode lasts.
const FLOW_KEYS: [&str; 3] = [DRIFT_KEY, BREATH_KEY, TURN_KEY];
/// The points on one drift path. Blobs are soft, so straight lines between
/// these points do not show.
const DRIFT_STEPS: u32 = 64;
/// The points on one breath.
const BREATH_STEPS: u32 = 24;
/// The response of the spring that moves the blobs to a new place, in
/// seconds. It is slower than the hover spring, so the colors flow.
const PLACE_RESPONSE_S: f64 = 0.9;
/// The bounce of that spring: a small one, as a liquid has.
const PLACE_BOUNCE: f64 = 0.12;
/// The time in which the swell follows a new sound level, in seconds. The
/// level comes about 30 times a second, so this smooths the steps.
const SWELL_SECONDS: f64 = 0.12;
/// The highest frame rate of the idle drift. The idle motion is so slow
/// that 15 frames a second look smooth, and the screen does less work.
const IDLE_FRAME_RATE: f32 = 15.0;

/// The mode of the aurora: one for each state of the button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// No hover and no listening.
    Idle,
    /// The pointer is on the button.
    Hover,
    /// The button listens.
    Listening,
}

/// How a change moves the blobs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Placement {
    /// At once, as at launch.
    Jump,
    /// With a crossfade of `seconds`, for Reduce Motion.
    Fade(f64),
    /// With a soft spring from where each blob is on screen.
    Spring,
}

/// The field, swell and blob layers.
#[derive(Debug)]
pub(crate) struct AuroraLayers {
    field: Retained<CALayer>,
    swell: Retained<CALayer>,
    blobs: [Retained<CAGradientLayer>; AURORA_BLOBS],
}

fn cg_color(color: Color, alpha: f64) -> Retained<CGColor> {
    ns_color(color.srgb, alpha.clamp(0.0, 1.0)).CGColor()
}

fn object<T: objc2::Message>(value: Retained<T>) -> Retained<AnyObject> {
    // SAFETY: every Objective-C object is an AnyObject.
    unsafe { Retained::cast_unchecked(value) }
}

fn boxed(transform: CATransform3D) -> Retained<NSValue> {
    // SAFETY: valueWithCATransform3D: boxes a plain struct.
    unsafe { NSValue::valueWithCATransform3D(transform) }
}

fn ease(out: bool) -> Retained<CAMediaTimingFunction> {
    // SAFETY: the names are constants that Core Animation sets at load time.
    let name = unsafe {
        if out {
            kCAMediaTimingFunctionEaseOut
        } else {
            kCAMediaTimingFunctionEaseInEaseOut
        }
    };
    CAMediaTimingFunction::functionWithName(name)
}

/// Runs `body` with no implicit animations: only the explicit ones show.
fn quietly(body: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    body();
    CATransaction::commit();
}

/// The presentation copy of `layer`: what is on screen now.
fn shown(layer: &CALayer) -> Option<Retained<CALayer>> {
    // SAFETY: the presentation layer is a read-only copy of what is on screen.
    unsafe { layer.presentationLayer() }
}

/// Animates `key_path` from `from` to its model value, under `key`.
fn ease_from(layer: &CALayer, key_path: &NSString, from: &AnyObject, seconds: f64, key: &str) {
    let animation = CABasicAnimation::animationWithKeyPath(Some(key_path));
    animation.setDuration(seconds);
    animation.setTimingFunction(Some(&ease(true)));
    // SAFETY: each caller gives a value of the type that its key path takes.
    unsafe { animation.setFromValue(Some(from)) };
    layer.addAnimation_forKey(&animation, Some(&NSString::from_str(key)));
}

/// Springs `key_path` from `from` to its model value.
fn spring_from(layer: &CALayer, key_path: &NSString, from: &AnyObject) {
    let stiffness = (TAU / PLACE_RESPONSE_S).powi(2);
    let animation = CASpringAnimation::animationWithKeyPath(Some(key_path));
    animation.setMass(1.0);
    animation.setStiffness(stiffness);
    animation.setDamping(2.0 * (1.0 - PLACE_BOUNCE) * stiffness.sqrt());
    animation.setDuration(animation.settlingDuration());
    // SAFETY: each caller gives a value of the type that its key path takes.
    unsafe { animation.setFromValue(Some(from)) };
    let key = NSString::from_str(&format!("aurora-place-{key_path}"));
    layer.addAnimation_forKey(&animation, Some(&key));
}

/// A loop of `values` over one period. It stays on its layer until it is
/// removed: a session with no display completes every animation at once.
fn keyframes(
    key_path: &NSString,
    values: &[Retained<AnyObject>],
    period_s: f64,
) -> Retained<CAKeyframeAnimation> {
    let animation = CAKeyframeAnimation::animationWithKeyPath(Some(key_path));
    // SAFETY: each caller gives values of the type that its key path takes.
    unsafe { animation.setValues(Some(&NSArray::from_retained_slice(values))) };
    animation.setDuration(period_s.max(1.0));
    animation.setRepeatCount(f32::INFINITY);
    animation.setRemovedOnCompletion(false);
    animation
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

impl AuroraLayers {
    /// Builds the field for a circle of `size`, with blobs that are not
    /// painted or placed yet.
    pub(crate) fn new(size: CGSize) -> Self {
        let frame = CGRect::new(CGPoint::ZERO, size);
        let field = CALayer::new();
        field.setFrame(frame);
        let swell = CALayer::new();
        swell.setFrame(frame);
        field.addSublayer(&swell);
        let blobs = core::array::from_fn(|_| {
            let blob = CAGradientLayer::new();
            // SAFETY: the type is a constant that Core Animation sets at load time.
            blob.setType(unsafe { kCAGradientLayerRadial });
            blob.setStartPoint(CGPoint::new(0.5, 0.5));
            blob.setEndPoint(CGPoint::new(1.0, 1.0));
            // A slow fall-off in the middle makes the edge soft, as a blur does.
            let locations = [0.0, 0.45, 1.0].map(NSNumber::new_f64);
            blob.setLocations(Some(&NSArray::from_retained_slice(&locations)));
            swell.addSublayer(&blob);
            blob
        });
        Self {
            field,
            swell,
            blobs,
        }
    }

    /// The layer that holds the whole aurora.
    pub(crate) fn field(&self) -> &CALayer {
        &self.field
    }

    fn pairs<'a>(
        &'a self,
        aurora: &'a Aurora,
    ) -> impl Iterator<Item = (&'a CAGradientLayer, &'a Blob)> {
        self.blobs.iter().map(|layer| &**layer).zip(&aurora.blobs)
    }

    /// Paints each blob in its color for `mode`. The colors fade in
    /// `seconds`, or change at once with 0.
    pub(crate) fn paint(&self, aurora: &Aurora, mode: Mode, seconds: f64) {
        quietly(|| {
            for (layer, blob) in self.pairs(aurora) {
                let tone = if mode == Mode::Idle {
                    blob.rest
                } else {
                    blob.hover
                };
                let fall_off = [1.0, 0.5, 0.0].map(|share| cg_color(tone, blob.opacity * share));
                let objects: Vec<&AnyObject> = fall_off
                    .iter()
                    .map(|cg| {
                        let cf: &CFType = cg;
                        cf.as_ref()
                    })
                    .collect();
                let colors = NSArray::from_slice(&objects);
                let from = shown(layer)
                    .and_then(|shown| shown.downcast::<CAGradientLayer>().ok())
                    .and_then(|shown| shown.colors());
                if seconds > 0.0
                    && let Some(from) = from
                {
                    let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("colors")));
                    fade.setDuration(seconds);
                    // SAFETY: a gradient takes arrays of CGColor objects.
                    unsafe { fade.setFromValue(Some(&from)) };
                    layer.addAnimation_forKey(&fade, Some(ns_string!("aurora-colors")));
                }
                // SAFETY: a gradient takes an array of CGColor objects.
                unsafe { layer.setColors(Some(&colors)) };
            }
        });
    }

    /// Stops the flow of the last mode and moves each blob to its place
    /// for `mode`: its rest place, or near the center while listening.
    pub(crate) fn place(&self, aurora: &Aurora, mode: Mode, placement: Placement) {
        let radius = self.field.bounds().size.width / 2.0;
        let turned = shown(&self.field).map_or_else(|| self.field.transform(), |s| s.transform());
        let on_screen: Vec<(CGRect, CGPoint, CATransform3D)> = self
            .blobs
            .iter()
            .map(|layer| {
                shown(layer).map_or_else(
                    || (layer.bounds(), layer.position(), layer.transform()),
                    |s| (s.bounds(), s.position(), s.transform()),
                )
            })
            .collect();
        if let Placement::Fade(seconds) = placement {
            let fade = CATransition::animation();
            // SAFETY: kCATransitionFade is a constant that Core Animation sets at load time.
            fade.setType(unsafe { kCATransitionFade });
            fade.setDuration(seconds);
            self.field
                .addAnimation_forKey(&fade, Some(ns_string!("aurora-crossfade")));
        }
        let gather = if mode == Mode::Listening {
            aurora.gather
        } else {
            1.0
        };
        quietly(|| {
            // The field keeps the turn that it has on screen: a turned
            // field looks as good, and turning it back would be motion
            // with no meaning.
            self.remove_flow();
            self.field.setTransform(turned);
            for ((layer, blob), (bounds, position, transform)) in self.pairs(aurora).zip(on_screen)
            {
                let side = 2.0 * blob.radius * radius;
                layer.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(side, side)));
                layer.setPosition(CGPoint::new(
                    (blob.center.0 * gather).mul_add(radius, radius),
                    (blob.center.1 * gather).mul_add(radius, radius),
                ));
                layer.setTransform(CATransform3D::new_scale(1.0, 1.0, 1.0));
                if placement == Placement::Spring {
                    spring_from(layer, ns_string!("bounds"), &NSValue::new(bounds));
                    spring_from(layer, ns_string!("position"), &NSValue::new(position));
                    spring_from(layer, ns_string!("transform"), &boxed(transform));
                }
            }
        });
    }

    /// Starts the loops of `mode`. Each one starts where the field is, so
    /// nothing jumps.
    pub(crate) fn start_flow(&self, aurora: &Aurora, mode: Mode) {
        let motion = AuroraMotion::of(mode == Mode::Idle, mode == Mode::Listening);
        let radius = self.field.bounds().size.width / 2.0;
        for (layer, blob) in self.pairs(aurora) {
            let drift = blob.drift;
            let reach = motion.reach * radius;
            let points: Vec<Retained<AnyObject>> = drift_offsets(drift, DRIFT_STEPS)
                .into_iter()
                .map(|(x, y)| object(NSValue::new(CGPoint::new(x * reach, y * reach))))
                .collect();
            let path = keyframes(
                ns_string!("position"),
                &points,
                drift.period_s * motion.pace,
            );
            path.setAdditive(true);
            cap_rate(&path, mode);
            layer.addAnimation_forKey(&path, Some(&NSString::from_str(DRIFT_KEY)));
            if let Some(pace) = motion.breath_pace {
                let scales: Vec<Retained<AnyObject>> = breath_scales(drift.breath, BREATH_STEPS)
                    .into_iter()
                    .map(|scale| object(NSNumber::new_f64(scale)))
                    .collect();
                let breath = keyframes(
                    ns_string!("transform.scale"),
                    &scales,
                    drift.breath_period_s * pace,
                );
                layer.addAnimation_forKey(&breath, Some(&NSString::from_str(BREATH_KEY)));
            }
        }
        let period = if mode == Mode::Listening {
            aurora.listen_turn_period_s
        } else {
            aurora.turn_period_s * motion.pace
        };
        let turn = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.rotation.z")));
        // y points up, so a clockwise turn has a negative angle.
        let full = if aurora.clockwise { -TAU } else { TAU };
        // SAFETY: a rotation takes a number.
        unsafe { turn.setByValue(Some(&NSNumber::new_f64(full))) };
        turn.setDuration(period.max(1.0));
        turn.setRepeatCount(f32::INFINITY);
        turn.setAdditive(true);
        turn.setRemovedOnCompletion(false);
        cap_rate(&turn, mode);
        self.field
            .addAnimation_forKey(&turn, Some(&NSString::from_str(TURN_KEY)));
    }

    fn remove_flow(&self) {
        self.field
            .removeAnimationForKey(&NSString::from_str(TURN_KEY));
        for layer in &self.blobs {
            layer.removeAnimationForKey(&NSString::from_str(DRIFT_KEY));
            layer.removeAnimationForKey(&NSString::from_str(BREATH_KEY));
        }
    }

    /// Swells the field to the scale of the sound `level`, 0 to 1. It
    /// eases from the scale on screen, or jumps with `smooth` false.
    pub(crate) fn swell(&self, level: f32, smooth: bool) {
        let to = swell_scale(f64::from(level));
        let from = shown(&self.swell).map_or_else(|| self.swell.transform(), |s| s.transform());
        quietly(|| {
            self.swell
                .setTransform(CATransform3D::new_scale(to, to, 1.0));
            if smooth {
                ease_from(
                    &self.swell,
                    ns_string!("transform"),
                    &boxed(from),
                    SWELL_SECONDS,
                    "aurora-swell",
                );
            } else {
                self.swell.removeAnimationForKey(ns_string!("aurora-swell"));
            }
        });
    }

    /// Gives the scale that the swell goes to.
    pub(crate) fn swell_target(&self) -> f64 {
        self.swell.transform().m11
    }

    /// Counts the drift, breath and turn animations that run now.
    pub(crate) fn flows(&self) -> usize {
        let keys = |layer: &CALayer| {
            layer
                .animationKeys()
                .map_or_default(|keys| keys.iter().map(|key| key.to_string()).collect::<Vec<_>>())
        };
        core::iter::once(&*self.field)
            .chain(self.blobs.iter().map(|blob| &***blob))
            .flat_map(keys)
            .filter(|key| FLOW_KEYS.contains(&key.as_str()))
            .count()
    }
}
