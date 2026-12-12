//! The small drawing tools of the satellite's art: paths, colors and
//! Core Animation values.
#![expect(
    unsafe_code,
    reason = "CGPath building and CA values are bound as unsafe"
)]

use core::f64::consts::TAU;
use core::ptr::null;

use objc2::Message as _;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSColor;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGColor, CGLineCap, CGLineJoin, CGMutablePath, CGPath};
use objc2_foundation::{NSArray, NSNumber, NSPoint, NSRect, NSString};
use objc2_quartz_core::{
    CAAnimation, CAAnimationGroup, CAFrameRateRange, CAKeyframeAnimation, CALayer, CAMediaTiming,
    CAShapeLayer, CATransaction, kCAFillModeForwards, kCALineCapRound, kCALineJoinRound,
};

use notes_feed::{FEED_MARK, MARK_SHARE};

/// The frame rate of the satellite's motions: enough for a smooth flight,
/// and little work for the render server.
const RATE: f32 = 30.0;

pub(crate) fn object<T: objc2::Message>(value: Retained<T>) -> Retained<AnyObject> {
    // SAFETY: every Objective-C object is an AnyObject.
    unsafe { Retained::cast_unchecked(value) }
}

pub(crate) fn path_object(path: &CGPath) -> Retained<AnyObject> {
    let object: &AnyObject = path.as_ref();
    object.retain()
}

pub(crate) fn number(value: f64) -> Retained<AnyObject> {
    object(NSNumber::new_f64(value))
}

pub(crate) fn point(x: f64, y: f64) -> Retained<AnyObject> {
    // SAFETY: the value boxes a plain point.
    object(unsafe { objc2_foundation::NSValue::valueWithPoint(NSPoint::new(x, y)) })
}

pub(crate) fn color_object(color: &CGColor) -> Retained<AnyObject> {
    let object: &AnyObject = color.as_ref();
    object.retain()
}

/// An sRGB color.
pub(crate) type Rgb = (f64, f64, f64);

/// The mix of `from` and `to`: `share` 0 is `from`, 1 is `to`.
pub(crate) fn mix(from: Rgb, to: Rgb, share: f64) -> Rgb {
    let share = share.clamp(0.0, 1.0);
    let part = |a: f64, b: f64| (b - a).mul_add(share, a);
    (part(from.0, to.0), part(from.1, to.1), part(from.2, to.2))
}

/// A `CGColor` of `rgb` with `alpha`.
pub(crate) fn cg((r, g, b): Rgb, alpha: f64) -> CFRetained<CGColor> {
    // Straight from Core Graphics: an AppKit color asks ColorSync each time.
    CGColor::new_srgb(r, g, b, alpha.clamp(0.0, 1.0))
}

/// The sRGB parts of `color`, or white.
pub(crate) fn parts(color: &NSColor) -> Rgb {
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
pub(crate) fn light(color: Rgb) -> Rgb {
    mix(color, (1.0, 1.0, 1.0), 0.4)
}

/// The ring of a landing: lighter than its glow, so it shows on it.
pub(crate) fn ring_color(color: Rgb) -> Rgb {
    mix(color, (1.0, 1.0, 1.0), 0.6)
}

/// A circle of `radius` around the middle of a square of `side`.
pub(crate) fn ring_path(side: f64, radius: f64) -> CFRetained<CGMutablePath> {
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

/// A closed path through `points` of the unit circle, in a square of
/// `side`, with the unit circle at `share` of the square's half.
pub(crate) fn figure_path(
    points: &[(f64, f64)],
    side: f64,
    share: f64,
) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    let (center, radius) = (side / 2.0, share * side / 2.0);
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
pub(crate) fn mark_path(side: f64) -> CFRetained<CGMutablePath> {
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

pub(crate) fn middle(rect: NSRect) -> (f64, f64) {
    (
        rect.origin.x + rect.size.width / 2.0,
        rect.origin.y + rect.size.height / 2.0,
    )
}

/// The start and end points of a gradient at `degrees`, 0 up, in the unit
/// square.
pub(crate) fn gradient_points(degrees: f64) -> ((f64, f64), (f64, f64)) {
    let (dx, dy) = (
        degrees.to_radians().sin() / 2.0,
        degrees.to_radians().cos() / 2.0,
    );
    ((0.5 - dx, 0.5 - dy), (0.5 + dx, 0.5 + dy))
}

/// A keyframe animation of `key` through `values`, in `seconds`.
pub(crate) fn keyframes(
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
pub(crate) fn forever(animation: &CAAnimation) {
    animation.setRepeatCount(f32::INFINITY);
    animation.setRemovedOnCompletion(false);
    animation.setPreferredFrameRateRange(CAFrameRateRange {
        minimum: RATE / 2.0,
        maximum: RATE,
        preferred: RATE,
    });
}

/// Runs `parts` together on `layer` once, in `seconds`.
pub(crate) fn group(
    layer: &CALayer,
    key: &NSString,
    parts: &[Retained<CAAnimation>],
    seconds: f64,
) {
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
pub(crate) fn quietly(change: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    change();
    CATransaction::commit();
}

/// A line layer with round ends and no fill.
pub(crate) fn line_layer(width: f64) -> Retained<CAShapeLayer> {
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

/// A circle of `radius` around `center`. Every circle has the same parts,
/// so Core Animation blends one into the next.
pub(crate) fn disc_path((x, y): (f64, f64), radius: f64) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    // SAFETY: the path is new and valid, and a null transform means none.
    unsafe {
        CGMutablePath::add_arc(Some(&path), null(), x, y, radius.max(0.01), 0.0, TAU, false);
    };
    path
}

/// A smooth closed path through `points`, in the unit circle, for a circle
/// of `side`: a curve through the middle of each pair of points. The
/// button's edge uses the same curve.
pub(crate) fn edge_path(points: &[(f64, f64)], side: f64) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    if points.len() < 3 {
        return path;
    }
    let half = side / 2.0;
    let at: Vec<_> = points
        .iter()
        .map(|&(x, y)| (x.mul_add(half, half), y.mul_add(half, half)))
        .collect();
    let middles: Vec<_> = at
        .iter()
        .zip(at.iter().cycle().skip(1))
        .map(|(&(ax, ay), &(bx, by))| (f64::midpoint(ax, bx), f64::midpoint(ay, by)))
        .collect();
    let Some(&(sx, sy)) = middles.first() else {
        return path;
    };
    // SAFETY: the path is new and valid, and a null transform means none.
    unsafe { CGMutablePath::move_to_point(Some(&path), null(), sx, sy) };
    let curves = at
        .iter()
        .cycle()
        .skip(1)
        .zip(middles.iter().cycle().skip(1));
    for (&(cx, cy), &(ex, ey)) in curves.take(points.len()) {
        // SAFETY: as above.
        unsafe {
            CGMutablePath::add_quad_curve_to_point(Some(&path), null(), cx, cy, ex, ey);
        };
    }
    CGMutablePath::close_subpath(Some(&path));
    path
}

/// The outline of `path` drawn with a round line of `width`: the shape of
/// its shadow.
pub(crate) fn stroked(path: &CGPath, width: f64) -> Option<CFRetained<CGPath>> {
    // SAFETY: the path is valid, and a null transform means none.
    unsafe {
        CGPath::new_copy_by_stroking_path(
            Some(path),
            null(),
            width,
            CGLineCap::Round,
            CGLineJoin::Round,
            10.0,
        )
    }
}

/// A layer that fills its path, with no line.
pub(crate) fn fill_layer() -> Retained<CAShapeLayer> {
    let layer = CAShapeLayer::new();
    quietly(|| {
        layer.setFillColor(None);
        layer.setStrokeColor(None);
    });
    layer
}
