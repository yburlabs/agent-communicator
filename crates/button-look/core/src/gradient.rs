//! Gradients in `OKLCH`: Core Animation blends stops in sRGB, and 2 far
//! hues meet in a muddy gray there. Many `OKLCH` samples avoid that.

use crate::color::{color, fits, max_chroma};
use button_look_contract::Color;

/// The hue turn from `from` to `to` on the shorter arc, -180 to 180.
fn arc(from: f64, to: f64) -> f64 {
    let turn = (to - from).rem_euclid(360.0);
    if turn > 180.0 { turn - 360.0 } else { turn }
}

/// The color at `share` (0 to 1) from `first` to `second`: lightness and
/// chroma run in a line, and the hue on the shorter arc. A chroma that
/// leaves the gamut drops to the edge.
fn mix(first: Color, second: Color, share: f64) -> Color {
    let (from, to) = (first.oklch, second.oklch);
    let lightness = (to.l - from.l).mul_add(share, from.l);
    let chroma = (to.c - from.c).mul_add(share, from.c);
    let hue = arc(from.h, to.h).mul_add(share, from.h).rem_euclid(360.0);
    let chroma = if fits(lightness, chroma, hue) {
        chroma
    } else {
        max_chroma(lightness, hue)
    };
    color(lightness, chroma, hue)
}

/// `N` colors evenly along the path stop 0, stop 1, stop 2. The first is
/// stop 0 and the last is stop 2.
pub(crate) fn colors<const N: usize>(stops: &[Color; 3]) -> [Color; N] {
    let [first, middle, last] = *stops;
    let span = f64::from(u32::try_from(N.saturating_sub(1).max(1)).unwrap_or(1));
    let mut index = 0_u32;
    [(); N].map(|()| {
        let at = f64::from(index) / span;
        index += 1;
        if at <= 0.5 {
            mix(first, middle, at * 2.0)
        } else {
            mix(middle, last, at.mul_add(2.0, -1.0))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{arc, colors};
    use crate::color::color;

    #[test]
    fn the_arc_is_the_shorter_one() {
        assert!((arc(350.0, 10.0) - 20.0).abs() < 1e-9, "forward across 0");
        assert!((arc(10.0, 350.0) + 20.0).abs() < 1e-9, "backward across 0");
    }

    #[test]
    fn the_samples_start_pass_and_end_on_the_stops() {
        let stops = [
            color(0.7, 0.1, 300.0),
            color(0.7, 0.1, 340.0),
            color(0.7, 0.1, 20.0),
        ];
        let samples = colors::<7>(&stops);
        assert_eq!(samples[0], stops[0], "the first sample is stop 0");
        assert_eq!(samples[3], stops[1], "the middle sample is stop 1");
        assert_eq!(samples[6], stops[2], "the last sample is stop 2");
        assert!(
            (samples[5].oklch.h - 6.666_666_666_666_667).abs() < 1e-6,
            "the hue crosses 0"
        );
        assert_eq!(colors::<1>(&stops)[0], stops[0], "1 sample is stop 0");
    }
}
