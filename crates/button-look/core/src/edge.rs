//! The living edge of the button and its satellites: not a perfect circle,
//! but one that wobbles slightly and slowly, like a drop of water.
//!
//! A few low harmonics move the radius. The edge only ever dips inward, at
//! most [`EDGE_DEPTH`] of the radius, so the glass circle under it always
//! fills it. One loop of [`EDGE_SECONDS`] holds a whole number of turns of
//! each harmonic, so the loop has no seam. The button and each satellite
//! use the same frames, so they wobble as one family.

use core::f64::consts::TAU;

/// The seconds of one loop of the wobble: slow, so it reads as life, not
/// motion.
pub const EDGE_SECONDS: f64 = 18.0;
/// The frames of one loop.
pub const EDGE_FRAMES: usize = 72;
/// The points around one edge.
pub const EDGE_POINTS: usize = 96;
/// The deepest dip of the edge, as a share of the radius.
pub const EDGE_DEPTH: f64 = 0.045;

/// Each harmonic: the waves around the circle, its weight, the turns that
/// it makes in one loop, and its phase. Waves of 2, 3 and 5 are low enough
/// to look organic, and their turns differ, so the shape never repeats
/// within a loop.
const HARMONICS: [(f64, f64, f64, f64); 3] = [
    (2.0, 0.5, 1.0, 0.0),
    (3.0, 0.32, -2.0, 1.9),
    (5.0, 0.18, 3.0, 4.4),
];

/// The radius at `angle` and at `share` of the loop, as a share of the full
/// radius: from `1 - EDGE_DEPTH` to 1.
#[must_use]
pub fn edge_radius(angle: f64, share: f64) -> f64 {
    let total: f64 = HARMONICS.iter().map(|&(_, weight, _, _)| weight).sum();
    let wave = HARMONICS
        .iter()
        .map(|&(waves, weight, turns, phase)| {
            weight
                * waves
                    .mul_add(angle, turns.mul_add(TAU * share, phase))
                    .sin()
        })
        .sum::<f64>()
        / total;
    (EDGE_DEPTH / 2.0).mul_add(-(1.0 + wave), 1.0)
}

/// The points of the edge at `share` of the loop, around the unit circle,
/// counterclockwise from angle 0.
#[must_use]
pub fn edge(share: f64) -> Vec<(f64, f64)> {
    let count = f64::from(u32::try_from(EDGE_POINTS).unwrap_or(1));
    (0..EDGE_POINTS)
        .map(|index| {
            let angle = TAU * f64::from(u32::try_from(index).unwrap_or(0)) / count;
            let radius = edge_radius(angle, share);
            let (sin, cos) = angle.sin_cos();
            (radius * cos, radius * sin)
        })
        .collect()
}

/// Every frame of one loop, the last one equal to the first.
#[must_use]
pub fn edge_frames() -> Vec<Vec<(f64, f64)>> {
    let last = f64::from(u32::try_from(EDGE_FRAMES).unwrap_or(1));
    (0..=EDGE_FRAMES)
        .map(|index| edge(f64::from(u32::try_from(index).unwrap_or(0)) / last))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edge_dips_inward_only_and_never_past_its_depth() {
        let mut low = f64::MAX;
        let mut high = f64::MIN;
        for frame in edge_frames() {
            for (x, y) in frame {
                let radius = x.hypot(y);
                low = low.min(radius);
                high = high.max(radius);
            }
        }
        assert!(high <= 1.0 + 1e-12, "the glass circle fills it");
        assert!(low >= 1.0 - EDGE_DEPTH - 1e-12, "a slight wobble");
        assert!(high - low > EDGE_DEPTH / 2.0, "it is not a circle");
    }

    #[test]
    fn the_loop_has_no_seam_and_the_shape_moves() {
        let frames = edge_frames();
        assert_eq!(frames.len(), EDGE_FRAMES + 1);
        let first = frames.first().cloned().unwrap_or_default();
        let last = frames.last().cloned().unwrap_or_default();
        for ((ax, ay), (bx, by)) in first.iter().zip(&last) {
            assert!((ax - bx).abs() < 1e-9 && (ay - by).abs() < 1e-9);
        }
        let middle = &frames[EDGE_FRAMES / 2];
        let moved = first
            .iter()
            .zip(middle)
            .map(|((ax, ay), (bx, by))| (ax - bx).hypot(ay - by))
            .fold(0.0, f64::max);
        assert!(moved > EDGE_DEPTH / 4.0, "the edge lives");
    }
}
