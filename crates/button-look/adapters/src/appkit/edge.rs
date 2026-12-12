//! The living edge of the glass: a mask whose path wobbles slowly, from the
//! frames of `button_look::edge_frames`. One keyframe animation at a capped
//! frame rate moves it, so the app's thread stays idle. Under Reduce Motion
//! the edge holds its first frame: still, and slightly irregular.
#![expect(
    unsafe_code,
    reason = "Core Animation takes untyped values in an animation"
)]

use button_look::{EDGE_SECONDS, edge_frames};
use objc2::rc::Retained;
use objc2_core_foundation::{CFRetained, CFType, CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::{NSArray, ns_string};
use objc2_quartz_core::{
    CACurrentMediaTime, CAFrameRateRange, CAKeyframeAnimation, CALayer, CAMediaTiming,
    CAShapeLayer, CATransaction,
};

/// The key of the wobble on the mask.
const EDGE_KEY: &str = "edge";
/// The highest frame rate of the wobble: it is slow, so 15 frames a second
/// look smooth.
const EDGE_FRAME_RATE: f32 = 15.0;

/// Builds a smooth closed path through `points`, in the unit circle, for a
/// circle of `side`: a curve through the middle of each pair of points.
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
    unsafe { CGMutablePath::move_to_point(Some(&path), core::ptr::null(), sx, sy) };
    let curves = at
        .iter()
        .cycle()
        .skip(1)
        .zip(middles.iter().cycle().skip(1));
    for (&(cx, cy), &(ex, ey)) in curves.take(points.len()) {
        // SAFETY: as above.
        unsafe {
            CGMutablePath::add_quad_curve_to_point(Some(&path), core::ptr::null(), cx, cy, ex, ey);
        };
    }
    CGMutablePath::close_subpath(Some(&path));
    path
}

/// The mask of a living edge.
#[derive(Debug)]
pub(crate) struct LiveEdge {
    mask: Retained<CAShapeLayer>,
}

impl LiveEdge {
    /// Builds the mask for a circle of `side`, still.
    pub(crate) fn new(side: f64) -> Self {
        let mask = CAShapeLayer::new();
        mask.setFrame(CGRect::new(CGPoint::ZERO, CGSize::new(side, side)));
        let edge = Self { mask };
        edge.show(true);
        edge
    }

    /// Clips `host` to the edge.
    pub(crate) fn clip(&self, host: &CALayer) {
        // SAFETY: the mask is a layer of its own, in no other tree.
        unsafe { host.setMask(Some(&self.mask)) };
    }

    /// Lets the edge wobble, or holds it still with `still`.
    pub(crate) fn show(&self, still: bool) {
        let side = self.mask.bounds().size.width;
        let paths: Vec<_> = edge_frames()
            .iter()
            .map(|points| edge_path(points, side))
            .collect();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.mask.setPath(paths.first().map(|path| &***path));
        self.mask
            .removeAnimationForKey(&objc2_foundation::NSString::from_str(EDGE_KEY));
        if !still {
            let values: Vec<&objc2::runtime::AnyObject> = paths
                .iter()
                .map(|path| {
                    let cf: &CFType = path;
                    cf.as_ref()
                })
                .collect();
            let wobble = CAKeyframeAnimation::animationWithKeyPath(Some(ns_string!("path")));
            // SAFETY: a shape layer path takes CGPath values.
            unsafe { wobble.setValues(Some(&NSArray::from_slice(&values))) };
            wobble.setDuration(EDGE_SECONDS);
            wobble.setRepeatCount(f32::INFINITY);
            wobble.setRemovedOnCompletion(false);
            // Every edge starts its loop on the same beat of the clock, so
            // the button and its satellites wobble in step.
            let now = CACurrentMediaTime();
            let start = (now / EDGE_SECONDS).floor() * EDGE_SECONDS;
            wobble.setBeginTime(self.mask.convertTime_fromLayer(start, None));
            wobble.setPreferredFrameRateRange(CAFrameRateRange {
                minimum: EDGE_FRAME_RATE / 2.0,
                maximum: EDGE_FRAME_RATE,
                preferred: EDGE_FRAME_RATE,
            });
            self.mask.addAnimation_forKey(
                &wobble,
                Some(&objc2_foundation::NSString::from_str(EDGE_KEY)),
            );
        }
        CATransaction::commit();
    }
}
