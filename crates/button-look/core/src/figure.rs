//! The abstract figure: a closed curve from a small formula, and the points
//! that draw it.
//!
//! Each family maps the digits `shape`, `rest` and `depth` to its curve
//! with a map that has an inverse: `shape` picks the whole numbers,
//! `rest` sets `Span::from` and `depth` sets `Span::to`. So 2 different
//! digit sets in one family never give the same curve.

use core::f64::consts::TAU;

use button_look_contract::{Curve, Span};

use crate::look::grid;
use crate::permute::mix64;

/// The levels of the `shape` digit: the whole numbers of a curve.
pub(crate) const SHAPES: u64 = 8;
/// The levels of the `rest` digit: where each morph starts.
pub(crate) const RESTS: u64 = 8;
/// The levels of the `depth` digit: where each morph ends.
pub(crate) const DEPTHS: u64 = 4;
/// The curve families. Neighbour serials never share one.
pub(crate) const FAMILIES: u64 = 4;

/// Rose ratios as (petals, loops), with no shared factor.
const ROSES: [(u8, u8); 8] = [
    (3, 1),
    (4, 1),
    (5, 1),
    (6, 1),
    (5, 2),
    (7, 2),
    (7, 3),
    (8, 3),
];
/// Spirograph sizes as (ring, wheel), with no shared factor. The wheel
/// radius is also the number of laps, so it stays at 5 or less.
const SPIROGRAPHS: [(u8, u8); 8] = [
    (5, 2),
    (5, 3),
    (7, 2),
    (7, 3),
    (8, 3),
    (7, 4),
    (9, 4),
    (8, 5),
];
/// Lissajous ratios as (x turns, y turns), with no shared factor.
const LISSAJOUS: [(u8, u8); 8] = [
    (1, 2),
    (2, 3),
    (3, 4),
    (3, 5),
    (4, 5),
    (1, 3),
    (2, 5),
    (5, 6),
];

/// The share of the unit circle that the widest point of a frame fills.
const FILL: f64 = 0.97;

/// The pair at `index`. Every caller passes an index below 8.
fn pair(items: &[(u8, u8); 8], index: u64) -> (u8, u8) {
    usize::try_from(index)
        .ok()
        .and_then(|i| items.get(i).copied())
        .unwrap_or((3, 1))
}

/// The curve of `family` for the digits `shape`, `rest` and `depth`.
pub(crate) fn curve(family: u64, shape: u64, rest: u64, depth: u64) -> Curve {
    match family % FAMILIES {
        0 => Curve::Superformula {
            lobes: 3 + u8::try_from(shape % SHAPES).unwrap_or(0),
            n: Span {
                from: grid(rest, RESTS, 2.5, 6.0),
                to: grid(depth, DEPTHS, 0.35, 0.9),
            },
        },
        1 => {
            let (petals, loops) = pair(&ROSES, shape);
            Curve::Rose {
                petals,
                loops,
                depth: Span {
                    from: grid(rest, RESTS, 0.15, 0.5),
                    to: grid(depth, DEPTHS, 0.7, 1.0),
                },
            }
        }
        2 => {
            let (ring, wheel) = pair(&SPIROGRAPHS, shape);
            Curve::Spirograph {
                ring,
                wheel,
                pen: Span {
                    from: grid(rest, RESTS, 0.3, 0.9),
                    to: grid(depth, DEPTHS, 1.0, 1.6),
                },
            }
        }
        _ => {
            let (x_turns, y_turns) = pair(&LISSAJOUS, shape);
            let from = grid(rest, RESTS, 0.0, 78.75);
            Curve::Lissajous {
                x_turns,
                y_turns,
                phase_deg: Span {
                    from,
                    to: from + grid(depth, DEPTHS, 45.0, 180.0),
                },
            }
        }
    }
}

/// The family number of `curve`, as `curve` takes it.
const fn family(curve: &Curve) -> u64 {
    match curve {
        Curve::Superformula { .. } => 0,
        Curve::Rose { .. } => 1,
        Curve::Spirograph { .. } => 2,
        Curve::Lissajous { .. } => 3,
    }
}

/// The figure after `previous` on hover, at `step` of the look `serial`,
/// and the morph to show it at, 0 to 1. Its family always differs from
/// the one of `previous`, and its digits come from a hash, so each step
/// shows another shape.
pub(crate) fn next(previous: &Curve, serial: u64, step: u64) -> (Curve, f64) {
    let hash = mix64(mix64(serial ^ 0x7761_6e64) ^ step);
    let family = (family(previous) + 1 + hash % (FAMILIES - 1)) % FAMILIES;
    let shape = (hash >> 8) % SHAPES;
    let rest = (hash >> 16) % RESTS;
    let depth = (hash >> 24) % DEPTHS;
    let morph = grid((hash >> 32) % 5, 5, 0.0, 1.0);
    (curve(family, shape, rest, depth), morph)
}

/// The value of `span` at `morph`, 0 at `from` and 1 at `to`.
fn at(span: Span, morph: f64) -> f64 {
    (span.to - span.from).mul_add(morph, span.from)
}

/// The point of `curve` at `morph` and at `t`, 0 up to 1 along the whole
/// closed curve, before any scaling.
fn raw(curve: &Curve, morph: f64, t: f64) -> (f64, f64) {
    match *curve {
        Curve::Superformula { lobes, n } => {
            let n = at(n, morph);
            let angle = TAU * t;
            let quarter = f64::from(lobes) * angle / 2.0;
            let sum = quarter.cos().abs().powf(n) + quarter.sin().abs().powf(n);
            let r = if sum > 0.0 { sum.powf(-1.0 / n) } else { 0.0 };
            // A quarter turn puts the first lobe on top.
            let up = angle + TAU / 4.0;
            (r * up.cos(), r * up.sin())
        }
        Curve::Rose {
            petals,
            loops,
            depth,
        } => {
            let depth = at(depth, morph);
            let angle = TAU * f64::from(loops) * t;
            let ratio = f64::from(petals) / f64::from(loops);
            let r = depth.mul_add((ratio * angle).cos(), 1.0 - depth);
            (r * angle.cos(), r * angle.sin())
        }
        Curve::Spirograph { ring, wheel, pen } => {
            let (ring, wheel) = (f64::from(ring), f64::from(wheel));
            let pen = at(pen, morph) * wheel;
            let angle = TAU * wheel * t;
            let gap = ring - wheel;
            let spin = gap / wheel * angle;
            (
                gap.mul_add(angle.cos(), pen * spin.cos()),
                gap.mul_add(angle.sin(), -pen * spin.sin()),
            )
        }
        Curve::Lissajous {
            x_turns,
            y_turns,
            phase_deg,
        } => {
            let phase = at(phase_deg, morph).to_radians();
            let angle = TAU * t;
            (
                f64::from(x_turns).mul_add(angle, phase).sin(),
                (f64::from(y_turns) * angle).sin(),
            )
        }
    }
}

/// `count` points of `curve` at each of `morphs`, from 0 (`Span::from`)
/// to 1 (`Span::to`). The curve is closed: the point after the last one is
/// the first one. Each frame is scaled on its own, so its widest point is
/// at 0.97 of the unit circle: a spirograph whose pen moves in keeps its
/// size.
pub(crate) fn frames(curve: &Curve, morphs: &[f64], count: usize) -> Vec<Vec<(f64, f64)>> {
    let total = u32::try_from(count).unwrap_or(u32::MAX);
    morphs
        .iter()
        .map(|&morph| {
            let morph = if morph.is_finite() {
                morph.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let points: Vec<(f64, f64)> = (0..total)
                .map(|index| raw(curve, morph, f64::from(index) / f64::from(total)))
                .collect();
            let widest = points.iter().map(|&(x, y)| x.hypot(y)).fold(0.0, f64::max);
            let scale = if widest > 0.0 { FILL / widest } else { 1.0 };
            points
                .into_iter()
                .map(|(x, y)| (x * scale, y * scale))
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{DEPTHS, FAMILIES, RESTS, SHAPES, curve, family, frames, next};

    fn points(figure: &button_look_contract::Curve, morph: f64, count: usize) -> Vec<(f64, f64)> {
        frames(figure, &[morph], count).remove(0)
    }
    use std::collections::HashSet;

    #[test]
    fn each_digit_set_gives_its_own_curve() {
        let total = FAMILIES * SHAPES * RESTS * DEPTHS;
        let seen: HashSet<String> = (0..total)
            .map(|code| {
                let (family, code) = (code % FAMILIES, code / FAMILIES);
                let (shape, code) = (code % SHAPES, code / SHAPES);
                let (rest, depth) = (code % RESTS, code / RESTS);
                format!("{:?}", curve(family, shape, rest, depth))
            })
            .collect();
        assert_eq!(
            seen.len(),
            usize::try_from(total).unwrap(),
            "no 2 digit sets share a curve"
        );
    }

    #[test]
    fn the_morph_changes_the_shape() {
        for family in 0..FAMILIES {
            let figure = curve(family, 3, 2, 1);
            let start = points(&figure, 0.0, 64);
            let end = points(&figure, 1.0, 64);
            let moved = start
                .iter()
                .zip(&end)
                .map(|(a, b)| (a.0 - b.0).hypot(a.1 - b.1))
                .fold(0.0, f64::max);
            assert!(moved > 0.1, "family {family} hardly morphs: {moved}");
        }
    }

    #[test]
    fn each_next_figure_changes_the_family() {
        let mut current = curve(0, 0, 0, 0);
        let mut seen = HashSet::new();
        for step in 0..400 {
            let (following, morph) = next(&current, 17, step);
            assert_ne!(family(&following), family(&current), "step {step}");
            assert!((0.0..=1.0).contains(&morph), "morph {morph}");
            seen.insert(format!("{following:?}"));
            current = following;
        }
        assert!(seen.len() > 300, "the steps repeat: {}", seen.len());
        assert_eq!(
            next(&current, 17, 3),
            next(&current, 17, 3),
            "deterministic"
        );
    }

    #[test]
    fn a_bad_morph_stays_at_rest() {
        let figure = curve(0, 0, 0, 0);
        assert_eq!(points(&figure, f64::NAN, 8), points(&figure, 0.0, 8));
        assert_eq!(points(&figure, 7.0, 8), points(&figure, 1.0, 8));
    }
}
