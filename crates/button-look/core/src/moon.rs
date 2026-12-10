//! The moon of a look: a small figure of the same family as the button's
//! figure, for the satellite that circles the button.
//!
//! The moon keeps the family, the petals or loops and the morph of its
//! planet. While the agent thinks it gains petals or loops, and it blooms
//! into its far shape.

use button_look_contract::{ButtonLook, Curve, Srgb};

use crate::figure;

/// The petals or loops that the busy moon adds to the planet's. The calm
/// moon is the planet itself: the satellite draws it in a band around the
/// count, which flattens a figure with fewer loops into a plain ring.
const BUSY_MORE: i16 = 3;

/// The points of each moon shape.
pub const MOON_POINTS: usize = 120;
/// How much bolder the moon's line is than the planet's, as a share of the
/// radius: a third of the size needs a bolder line to read as the same line.
const LINE_BOLDER: f64 = 1.6;
/// The radius of the button's glass circle, in points, which the planet's
/// shadow blur is made for.
const PLANET_RADIUS_PT: f64 = 30.0;
/// How far the drift moves along the morph of the curve.
const DRIFT: f64 = 0.3;

/// The shapes of a moon, as closed curves in the unit circle with y up.
/// They all have [`MOON_POINTS`] points, so any one morphs into any other.
#[derive(Debug, Clone, PartialEq)]
pub struct Moon {
    /// The calm figure.
    pub calm: Vec<(f64, f64)>,
    /// The calm figure a little further along its morph.
    pub calm_drift: Vec<(f64, f64)>,
    /// The figure with more petals or loops.
    pub busy: Vec<(f64, f64)>,
    /// The busy figure a little further along its morph.
    pub busy_drift: Vec<(f64, f64)>,
    /// The far shape of the calm curve: the bloom.
    pub bloom: Vec<(f64, f64)>,
    /// The planet's own figure at rest, as the button draws it.
    pub planet: Vec<(f64, f64)>,
    /// The line color at rest: the planet's white line.
    pub line: Srgb,
    /// The line width as a share of the moon's radius.
    pub line_width: f64,
    /// The planet's own line width, as a share of its radius.
    pub planet_line_width: f64,
    /// The planet's soft shadow under the line: color, opacity, and blur as
    /// a share of the radius.
    pub shadow: (Srgb, f64, f64),
    /// The tint over the glass at rest, the middle stop of the planet's
    /// rest gradient, with its alpha.
    pub tint: (Srgb, f64),
}

const fn gcd(a: u8, b: u8) -> u8 {
    let (mut a, mut b) = (a, b);
    while b != 0 {
        let rest = a % b;
        a = b;
        b = rest;
    }
    a
}

/// The first number from `start` up that shares no factor with `other`.
fn coprime_from(start: u8, other: u8) -> u8 {
    (start..=u8::MAX)
        .find(|&n| gcd(n, other) == 1)
        .unwrap_or(start)
}

/// The curve of `curve`'s family with `more` more petals or loops: a
/// negative `more` gives a simpler curve. Each family keeps its own limits.
fn with_detail(curve: &Curve, more: i16) -> Curve {
    let shift = |value: u8, low: u8, high: u8| {
        u8::try_from((i16::from(value) + more).clamp(i16::from(low), i16::from(high)))
            .unwrap_or(low)
    };
    match *curve {
        Curve::Superformula { lobes, n } => Curve::Superformula {
            lobes: shift(lobes, 3, 12),
            n,
        },
        Curve::Rose {
            petals,
            loops,
            depth,
        } => {
            let petals = shift(petals, 3, 11);
            Curve::Rose {
                petals,
                loops: if gcd(petals, loops) == 1 { loops } else { 1 },
                depth,
            }
        }
        Curve::Spirograph { ring, wheel, pen } => {
            let wheel = wheel.min(3);
            Curve::Spirograph {
                ring: coprime_from(shift(ring, 4, 11), wheel),
                wheel,
                pen,
            }
        }
        Curve::Lissajous {
            x_turns,
            y_turns,
            phase_deg,
        } => {
            let x_turns = shift(x_turns, 1, 5);
            Curve::Lissajous {
                x_turns,
                y_turns: coprime_from(shift(y_turns, 2, 7).max(x_turns + 1), x_turns),
                phase_deg,
            }
        }
    }
}

/// The moon of `look`.
#[must_use]
pub fn moon(look: &ButtonLook) -> Moon {
    let planet = look.figure.curve;
    let (calm, busy) = moon_curves(&planet);
    // The moon rests where its planet rests, at the start of the morph.
    let start = 0.0;
    let one = |curve: &Curve, morph: f64| {
        figure::frames(curve, &[morph], MOON_POINTS)
            .pop()
            .unwrap_or_default()
    };
    Moon {
        calm: one(&calm, start),
        calm_drift: one(&calm, start + DRIFT),
        busy: one(&busy, start + DRIFT),
        busy_drift: one(&busy, 2.0f64.mul_add(DRIFT, start).min(1.0)),
        bloom: one(&calm, 1.0),
        planet: one(&planet, start),
        line: look.palette.line_rest.srgb,
        line_width: look.figure.line_width * LINE_BOLDER,
        planet_line_width: look.figure.line_width,
        shadow: (
            look.palette.line_shadow.color.srgb,
            look.palette.line_shadow.alpha,
            // The planet's blur, in points, over the button's radius.
            look.palette.line_shadow.radius_pt / PLANET_RADIUS_PT,
        ),
        tint: (
            look.palette.rest_stops[1].srgb,
            look.material.rest_tint_alpha,
        ),
    }
}

/// The number of petals, lobes or loops that `curve` shows: the moon
/// gains them while the agent thinks.
#[must_use]
pub const fn detail(curve: &Curve) -> u8 {
    match *curve {
        Curve::Superformula { lobes, .. } => lobes,
        Curve::Rose { petals, .. } => petals,
        Curve::Spirograph { ring, .. } => ring,
        Curve::Lissajous { y_turns, .. } => y_turns,
    }
}

/// The calm and busy curves of the moon of `planet`.
#[must_use]
pub fn moon_curves(planet: &Curve) -> (Curve, Curve) {
    (*planet, with_detail(planet, BUSY_MORE))
}

#[cfg(test)]
mod tests {
    use button_look_contract::LookKey;

    use super::*;
    use crate::look_for;

    #[test]
    fn every_moon_shape_can_morph_into_every_other() {
        for serial in 0..200 {
            let look = look_for(LookKey([7, 1, 2, 3]), serial);
            let moon = moon(&look);
            for shape in [
                &moon.calm,
                &moon.calm_drift,
                &moon.busy,
                &moon.busy_drift,
                &moon.bloom,
            ] {
                assert_eq!(shape.len(), MOON_POINTS, "serial {serial}");
                assert!(
                    shape.iter().all(|&(x, y)| x.hypot(y) <= 1.0 + 1e-9),
                    "inside the circle, serial {serial}"
                );
            }
        }
    }

    #[test]
    fn the_moon_is_its_planet_and_thinks_with_more_detail() {
        for serial in 0..200 {
            let planet = look_for(LookKey([3, 1, 4, 1]), serial).figure.curve;
            let (calm, busy) = moon_curves(&planet);
            assert_eq!(
                core::mem::discriminant(&calm),
                core::mem::discriminant(&planet),
                "same family, serial {serial}"
            );
            assert_eq!(calm, planet, "calm is the planet, serial {serial}");
            assert!(
                detail(&busy) > detail(&calm),
                "busy has more, serial {serial}"
            );
        }
    }

    #[test]
    fn the_same_look_gives_the_same_moon() {
        let look = look_for(LookKey([11, 5, 8, 13]), 42);
        assert_eq!(moon(&look), moon(&look));
        assert_ne!(
            moon(&look).calm,
            moon(&look_for(LookKey([11, 5, 8, 13]), 43)).calm
        );
    }
}
