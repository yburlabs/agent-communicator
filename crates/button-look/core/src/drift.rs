//! The hue drift loop: hue turns in `OKLCH` that keep the glyph readable.

use crate::color::{color, contrast, fits, max_chroma};
use button_look_contract::Color;
use core::f64::consts::FRAC_1_SQRT_2;

/// The number of frames in one drift cycle, the first and last included.
pub(crate) const FRAMES: usize = 9;
/// The hue offset of each frame as a share of the amplitude: one sine
/// cycle in 8 steps.
const SHARES: [f64; FRAMES] = [
    0.0,
    FRAC_1_SQRT_2,
    1.0,
    FRAC_1_SQRT_2,
    0.0,
    -FRAC_1_SQRT_2,
    -1.0,
    -FRAC_1_SQRT_2,
    0.0,
];
/// The gradient samples of each frame that keep the contrast.
const SAMPLES: usize = 7;
/// The largest drift, in degrees.
const MAX_AMPLITUDE: f64 = 40.0;
/// The lowest glyph contrast that a frame may have.
const MIN_CONTRAST: f64 = 3.0;

/// `color` with its `OKLCH` hue turned by `degrees`. The lightness stays.
/// The chroma stays too, unless the new hue has less gamut: then it is the
/// most that the new hue allows.
pub(crate) fn rotated(original: Color, degrees: f64) -> Color {
    let Color { oklch, .. } = original;
    let h = (oklch.h + degrees).rem_euclid(360.0);
    let c = if fits(oklch.l, oklch.c, h) {
        oklch.c
    } else {
        max_chroma(oklch.l, h)
    };
    color(oklch.l, c, h)
}

/// The stops of each frame of one drift cycle with this amplitude.
pub(crate) fn frames(stops: &[Color; 3], amplitude: f64) -> [[Color; 3]; FRAMES] {
    SHARES.map(|share| stops.map(|stop| rotated(stop, share * amplitude)))
}

/// The grid of drift amplitudes under `high`: 8 levels from `high / 2`.
pub(crate) fn amplitude(digit: u64, levels: u64, high: f64) -> f64 {
    crate::look::grid(digit, levels, high / 2.0, high)
}

/// The largest top amplitude, at most 40 degrees, for which every frame
/// of every level keeps the contrast of `glyph` to each gradient sample at 3:1 or
/// more. It depends only on the stops and the glyph, which the look shows,
/// so each amplitude level stays distinct.
pub(crate) fn limit(stops: &[Color; 3], glyph: Color, levels: u64) -> f64 {
    let readable = |degrees: f64| {
        let turned = stops.map(|stop| rotated(stop, degrees));
        crate::gradient::colors::<SAMPLES>(&turned)
            .iter()
            .all(|&sample| contrast(glyph, sample) >= MIN_CONTRAST)
    };
    let mut high = MAX_AMPLITUDE;
    // 20 tries shrink the top from 40 to about 0.13 degrees.
    for _ in 0..20 {
        let safe = (0..levels).all(|digit| {
            let top = amplitude(digit, levels, high);
            [top, -top, FRAC_1_SQRT_2 * top, -FRAC_1_SQRT_2 * top]
                .into_iter()
                .all(readable)
        });
        if safe {
            return high;
        }
        high *= 0.75;
    }
    // The property tests prove that no look gets this far.
    high
}

#[cfg(test)]
mod tests {
    use super::{frames, rotated};
    use crate::color::color;

    #[test]
    fn rotation_keeps_lightness_and_turns_the_hue() {
        let stop = color(0.7, 0.1, 350.0);
        let turned = rotated(stop, 20.0);
        assert!((turned.oklch.l - 0.7).abs() < 1e-12, "the lightness stays");
        assert!(
            (turned.oklch.h - 10.0).abs() < 1e-9,
            "the hue wraps past 360"
        );
        assert!(turned.oklch.c <= 0.1 + 1e-12, "the chroma never grows");
    }

    #[test]
    fn a_cycle_starts_and_ends_on_the_stops() {
        let stops = [
            color(0.6, 0.1, 30.0),
            color(0.65, 0.1, 60.0),
            color(0.55, 0.1, 0.0),
        ];
        let cycle = frames(&stops, 30.0);
        assert_eq!(cycle[0], stops, "the first frame is the stops");
        assert_eq!(cycle[8], stops, "the last frame is the stops");
        assert!(
            (cycle[2][0].oklch.h - 60.0).abs() < 1e-9,
            "frame 2 is the full turn"
        );
    }
}
