//! The aurora of a serial: a soft field of color blobs.
//!
//! The aurora does not take part in the uniqueness of a look: the other
//! fields already make each look unique. So it comes from a plain keyed
//! hash of the serial, and each look gets a fresh composition.
//!
//! Each blob takes a sample of the gradient and turns its hue and
//! lightness a little, so the field shows more depth than the gradient.

use crate::color::{color, contrast, max_chroma};
use crate::drift::rotated;
use crate::gradient;
use crate::permute::{high32, mix64};
use button_look_contract::{AURORA_BLOBS, Aurora, Blob, Color, Drift, Palette};

/// The lowest contrast of the hover glyph to a blob. The margin above 3:1
/// covers the blend of a blob with the gradient under it.
pub(crate) const BLOB_CONTRAST: f64 = 3.2;
/// The shares of the hue turn and lightness change that a blob tries, from
/// the full change down to none, until its glyph contrast holds.
const SHRINKS: [f64; 5] = [1.0, 0.7, 0.45, 0.2, 0.0];

/// The turns of a drift path on x and y. Ratios such as 1:2 and 2:3 give
/// figure eights and knots that read as calm, organic motion.
const TURNS: [(u8, u8); 6] = [(1, 1), (1, 2), (2, 1), (2, 3), (3, 2), (1, 3)];

/// The gradient samples that the blobs start from: they spread over the
/// whole gradient, so the field shows every color of the palette.
const SAMPLES: [usize; AURORA_BLOBS] = [0, 2, 4, 6];
/// The gradient samples that the blobs read.
const GRADIENT_SAMPLES: usize = 7;

/// A keyed stream of numbers for one serial.
struct Draws(u64);

impl Draws {
    const fn next(&mut self) -> u64 {
        self.0 = mix64(self.0);
        self.0
    }

    /// A number from `low` up to `high`.
    fn between(&mut self, low: f64, high: f64) -> f64 {
        let unit = f64::from(high32(self.next())) / 4_294_967_296.0;
        (high - low).mul_add(unit, low)
    }

    /// An index below `count`.
    fn below(&mut self, count: usize) -> usize {
        let count = u64::try_from(count).unwrap_or(1).max(1);
        usize::try_from(self.next() % count).unwrap_or_default()
    }
}

/// The rest and hover colors of a blob from gradient sample `sample`: the
/// hue turns by `turn` degrees and the hover lightness moves by `lift`.
/// Both shrink until the hover glyph keeps `BLOB_CONTRAST` to the blob.
fn blob_colors(palette: &Palette, sample: usize, turn: f64, lift: f64) -> (Color, Color) {
    let pick = |stops: &[Color; 3]| {
        gradient::colors::<GRADIENT_SAMPLES>(stops)
            .get(sample)
            .copied()
            .unwrap_or(stops[0])
    };
    let rest = pick(&palette.rest_stops);
    let hover = pick(&palette.hover_stops);
    let shifted = |share: f64| {
        let turned = rotated(hover, turn * share);
        let l = lift.mul_add(share, turned.oklch.l).clamp(0.2, 0.95);
        let h = turned.oklch.h;
        color(l, turned.oklch.c.min(max_chroma(l, h)), h)
    };
    let share = SHRINKS
        .into_iter()
        .find(|&share| contrast(palette.glyph_hover, shifted(share)) >= BLOB_CONTRAST)
        .unwrap_or(0.0);
    let hover = if share > 0.0 { shifted(share) } else { hover };
    (rotated(rest, turn * share), hover)
}

/// The aurora of `serial` for the key seed `seed`, in the colors of
/// `palette`.
pub(crate) fn aurora(serial: u64, seed: u64, palette: &Palette) -> Aurora {
    let mut draws = Draws(mix64(seed ^ serial.wrapping_mul(0x9e37_79b9_7f4a_7c15)));
    let mut samples = SAMPLES;
    // A Fisher-Yates shuffle: each composition puts the colors elsewhere.
    for top in (1..AURORA_BLOBS).rev() {
        samples.swap(top, draws.below(top + 1));
    }
    let start = draws.between(0.0, 360.0);
    let blobs = core::array::from_fn(|index| {
        let place = f64::from(u8::try_from(index).unwrap_or_default());
        // A quarter turn apart, with some play, so the blobs cover the disc.
        let angle = (90.0f64.mul_add(place, start) + draws.between(-25.0, 25.0)).to_radians();
        let distance = draws.between(0.3, 0.7);
        let (x_turns, y_turns) = TURNS
            .get(draws.below(TURNS.len()))
            .copied()
            .unwrap_or((1, 2));
        // Neighbour blobs turn opposite ways, so the field spreads around
        // the gradient instead of moving it all one way.
        let side = if index % 2 == 0 { 1.0 } else { -1.0 };
        let (rest, hover) = blob_colors(
            palette,
            samples.get(index).copied().unwrap_or_default(),
            side * draws.between(18.0, 40.0),
            draws.between(-0.1, 0.1),
        );
        Blob {
            rest,
            hover,
            opacity: draws.between(0.6, 0.95),
            // The bottom blobs are larger, so they make the ground.
            radius: draws.between(0.6, 0.08f64.mul_add(-place, 1.0)),
            center: (distance * angle.cos(), distance * angle.sin()),
            drift: Drift {
                amplitude: draws.between(0.15, 0.4),
                x_turns,
                y_turns,
                phase_deg: draws.between(0.0, 360.0),
                period_s: draws.between(7.0, 14.0),
                breath: draws.between(0.05, 0.15),
                breath_period_s: draws.between(4.0, 9.0),
            },
        }
    });
    Aurora {
        blobs,
        turn_period_s: draws.between(24.0, 48.0),
        clockwise: draws.next().is_multiple_of(2),
        gather: draws.between(0.3, 0.55),
        listen_turn_period_s: draws.between(5.0, 9.0),
    }
}

#[cfg(test)]
mod tests {
    use super::aurora;
    use crate::color::contrast;
    use crate::look::look_for;
    use button_look_contract::LookKey;

    #[test]
    fn blobs_keep_the_hover_glyph_readable() {
        let key = LookKey([3, 1, 4, 1]);
        for serial in 0..2_000 {
            let look = look_for(key, serial);
            for blob in look.aurora.blobs {
                // A blob that cannot turn keeps its gradient sample, which
                // has 3:1.
                assert!(
                    contrast(look.palette.glyph_hover, blob.hover) >= 3.0,
                    "serial {serial}: {blob:?}"
                );
            }
        }
    }

    #[test]
    fn neighbours_get_other_compositions() {
        let palette = look_for(LookKey([1, 2, 3, 4]), 0).palette;
        for serial in 0..200 {
            assert_ne!(
                aurora(serial, 3, &palette),
                aurora(serial + 1, 3, &palette),
                "serial {serial} and the next one"
            );
        }
    }
}
