//! Pure math that turns `ButtonLook` values into drawing values, with no
//! `AppKit` calls.

use core::f64::consts::TAU;

use button_look_contract::{Aura, Srgb};

/// The point size of the symbol. The contract scales it with `SymbolScale`.
pub(crate) const SYMBOL_POINT_SIZE: f64 = 24.0;

/// Turns the hue of `color` by `degrees` and keeps its luminance, as the
/// CSS `hue-rotate` filter does. Each channel stays in 0..=1.
pub(crate) fn hue_rotated(color: Srgb, degrees: f64) -> Srgb {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let mix = |r: [f64; 3], g: [f64; 3], b: [f64; 3]| {
        let weight = |k: [f64; 3]| k[2].mul_add(sin, k[1].mul_add(cos, k[0]));
        weight(b)
            .mul_add(color.b, weight(r).mul_add(color.r, weight(g) * color.g))
            .clamp(0.0, 1.0)
    };
    Srgb {
        r: mix(
            [0.213, 0.787, -0.213],
            [0.715, -0.715, -0.715],
            [0.072, -0.072, 0.928],
        ),
        g: mix(
            [0.213, -0.213, 0.143],
            [0.715, 0.285, 0.140],
            [0.072, -0.072, -0.283],
        ),
        b: mix(
            [0.213, -0.213, -0.787],
            [0.715, -0.715, 0.715],
            [0.072, 0.928, 0.072],
        ),
    }
}

/// Gives the superformula radius of `aura` at `angle`, with `a = b = 1` and
/// `n3 = n2`.
pub(crate) fn aura_radius(aura: Aura, angle: f64) -> f64 {
    let quarter = f64::from(aura.symmetry) * angle / 4.0;
    let sum = quarter.cos().abs().powf(aura.n2) + quarter.sin().abs().powf(aura.n2);
    if sum <= f64::EPSILON {
        1.0
    } else {
        sum.powf(-1.0 / aura.n1)
    }
}

/// Gives `steps + 1` points of the aura outline around `center`, scaled so
/// that the widest point is at `reach`.
pub(crate) fn aura_outline(
    aura: Aura,
    center: (f64, f64),
    reach: f64,
    steps: u32,
) -> Vec<(f64, f64)> {
    let angles = (0..=steps).map(|step| TAU * f64::from(step) / f64::from(steps.max(1)));
    let radii: Vec<f64> = angles
        .clone()
        .map(|angle| aura_radius(aura, angle))
        .collect();
    let widest = radii.iter().copied().fold(f64::EPSILON, f64::max);
    angles
        .zip(radii)
        .map(|(angle, radius)| {
            let length = reach * radius / widest;
            (
                length.mul_add(angle.cos(), center.0),
                length.mul_add(angle.sin(), center.1),
            )
        })
        .collect()
}

/// Gives the gradient start and end points, in unit coordinates, for a
/// direction of `degrees`.
pub(crate) fn gradient_points(degrees: f64) -> ((f64, f64), (f64, f64)) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    (
        (0.5f64.mul_add(-cos, 0.5), 0.5f64.mul_add(-sin, 0.5)),
        (0.5f64.mul_add(cos, 0.5), 0.5f64.mul_add(sin, 0.5)),
    )
}

/// The particle burst of one click: a count, a life in seconds and a reach
/// in points. The serial varies it, so bursts differ from click to click.
pub(crate) fn burst_shape(serial: u64) -> (u32, f64, f64) {
    let step = u32::try_from(serial % 21).unwrap_or_default();
    let life = 0.1_f64.mul_add(f64::from(step % 3), 0.4);
    (20 + step, life, 34.0)
}

#[cfg(test)]
mod tests {
    use button_look_contract::{Aura, Srgb};

    use super::{aura_outline, aura_radius, burst_shape, gradient_points, hue_rotated};

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn hue_rotation_keeps_gray_and_turns_color() {
        let gray = hue_rotated(
            Srgb {
                r: 0.5,
                g: 0.5,
                b: 0.5,
            },
            90.0,
        );
        assert!(
            close(gray.r, 0.5) && close(gray.g, 0.5) && close(gray.b, 0.5),
            "gray has no hue to turn"
        );
        let red = hue_rotated(
            Srgb {
                r: 1.0,
                g: 0.0,
                b: 0.0,
            },
            120.0,
        );
        assert!(red.g > red.r, "red turns toward green");
    }

    #[test]
    fn a_round_aura_is_a_circle() {
        let aura = Aura {
            symmetry: 4,
            n1: 2.0,
            n2: 2.0,
            opacity: 0.2,
        };
        assert!(
            close(aura_radius(aura, 0.0), 1.0),
            "n1 = n2 = 2 gives a circle"
        );
        assert!(
            close(aura_radius(aura, 1.0), 1.0),
            "n1 = n2 = 2 gives a circle"
        );
        let outline = aura_outline(aura, (30.0, 30.0), 10.0, 4);
        assert_eq!(outline.len(), 5, "steps + 1 points close the shape");
        assert!(
            outline
                .iter()
                .all(|(x, y)| close((x - 30.0).hypot(y - 30.0), 10.0)),
            "every point is at the reach"
        );
    }

    #[test]
    fn gradient_points_follow_the_angle() {
        let ((sx, sy), (ex, ey)) = gradient_points(0.0);
        assert!(
            close(sx, 0.0) && close(sy, 0.5) && close(ex, 1.0) && close(ey, 0.5),
            "0 degrees runs left to right"
        );
    }

    #[test]
    fn bursts_stay_in_range() {
        for serial in 0..100 {
            let (count, life, reach) = burst_shape(serial);
            assert!((20..=40).contains(&count), "20 to 40 particles");
            assert!((0.4..=0.6 + 1e-9).contains(&life), "0.4 to 0.6 seconds");
            assert!(reach > 0.0, "the particles fly out");
        }
    }
}
