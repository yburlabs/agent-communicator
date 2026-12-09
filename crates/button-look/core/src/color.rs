//! `OKLCH` to sRGB, the sRGB gamut and WCAG contrast.
//!
//! The matrices come from Björn Ottosson, "A perceptual color space for
//! image processing" (2020).

use button_look_contract::{Color, Oklch, Srgb};

/// A channel may pass the gamut edge by this much from rounding.
const EPSILON: f64 = 1e-9;

/// Linear-light sRGB.
#[derive(Debug, Clone, Copy)]
struct Linear {
    r: f64,
    g: f64,
    b: f64,
}

impl Linear {
    fn in_gamut(self) -> bool {
        [self.r, self.g, self.b]
            .iter()
            .all(|&v| (-EPSILON..=1.0 + EPSILON).contains(&v))
    }

    /// The WCAG relative luminance.
    fn luminance(self) -> f64 {
        0.0722_f64.mul_add(self.b, 0.2126_f64.mul_add(self.r, 0.7152 * self.g))
    }
}

fn to_linear(color: Oklch) -> Linear {
    let (sin, cos) = color.h.to_radians().sin_cos();
    let green_red = color.c * cos;
    let blue_yellow = color.c * sin;
    // The cone responses: long, medium and short wavelengths.
    let long = 0.215_803_757_3_f64
        .mul_add(blue_yellow, 0.396_337_777_4_f64.mul_add(green_red, color.l))
        .powi(3);
    let medium = (-0.063_854_172_8_f64)
        .mul_add(
            blue_yellow,
            (-0.105_561_345_8_f64).mul_add(green_red, color.l),
        )
        .powi(3);
    let short = (-1.291_485_548_f64)
        .mul_add(
            blue_yellow,
            (-0.089_484_177_5_f64).mul_add(green_red, color.l),
        )
        .powi(3);
    Linear {
        r: 0.230_969_929_2_f64.mul_add(
            short,
            4.076_741_662_1_f64.mul_add(long, -3.307_711_591_3 * medium),
        ),
        g: (-0.341_319_396_5_f64).mul_add(
            short,
            (-1.268_438_004_6_f64).mul_add(long, 2.609_757_401_1 * medium),
        ),
        b: 1.707_614_701_f64.mul_add(
            short,
            (-0.004_196_086_3_f64).mul_add(long, -0.703_418_614_7 * medium),
        ),
    }
}

fn encode(channel: f64) -> f64 {
    let v = channel.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055_f64.mul_add(v.powf(1.0 / 2.4), -0.055)
    }
}

/// The largest chroma at lightness `l` and hue `h` that stays in sRGB.
pub(crate) fn max_chroma(l: f64, h: f64) -> f64 {
    let (mut low, mut high) = (0.0, 0.4);
    for _ in 0..24 {
        let mid = f64::midpoint(low, high);
        if to_linear(Oklch { l, c: mid, h }).in_gamut() {
            low = mid;
        } else {
            high = mid;
        }
    }
    low
}

/// The color at these coordinates. Give only an in-gamut chroma, such as
/// one below `max_chroma`.
pub(crate) fn color(l: f64, c: f64, h: f64) -> Color {
    let oklch = Oklch { l, c, h };
    let linear = to_linear(oklch);
    Color {
        oklch,
        srgb: Srgb {
            r: encode(linear.r),
            g: encode(linear.g),
            b: encode(linear.b),
        },
    }
}

/// The WCAG contrast ratio of 2 colors, 1 to 21.
pub(crate) fn contrast(first: Color, second: Color) -> f64 {
    let a = to_linear(first.oklch).luminance();
    let b = to_linear(second.oklch).luminance();
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{color, contrast, max_chroma, to_linear};
    use button_look_contract::Color;

    pub(crate) fn in_gamut(color: Color) -> bool {
        to_linear(color.oklch).in_gamut()
    }

    #[test]
    fn white_and_black_match_srgb() {
        let white = color(1.0, 0.0, 0.0);
        let black = color(0.0, 0.0, 0.0);
        assert!((white.srgb.r - 1.0).abs() < 1e-6, "white is 1: {white:?}");
        assert!(black.srgb.g.abs() < 1e-9, "black is 0: {black:?}");
        assert!(
            (contrast(white, black) - 21.0).abs() < 1e-3,
            "white on black is 21:1"
        );
    }

    #[test]
    fn max_chroma_is_on_the_gamut_edge() {
        for step in 0..36 {
            let h = f64::from(step) * 10.0;
            let c = max_chroma(0.7, h);
            assert!(c > 0.05, "hue {h} must have some chroma at L 0.7");
            assert!(
                in_gamut(color(0.7, c, h)),
                "hue {h} at the edge is in gamut"
            );
            assert!(
                !in_gamut(color(0.7, c + 0.01, h)),
                "hue {h} past the edge is out"
            );
        }
    }
}
