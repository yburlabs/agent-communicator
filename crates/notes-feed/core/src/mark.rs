//! The marks of the satellites. Each satellite of the button is the same
//! glass orb with the button's tint and pulses, and its own still mark:
//! a few straight strokes of the button's white line, in a circle of
//! [`crate::MARK_SHARE`] of the orb's radius. The feed is the first.

/// A still mark: straight strokes in the unit circle, with y up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    /// What the mark stands for, for a screen reader.
    pub name: &'static str,
    /// Each stroke from its start to its end.
    pub strokes: &'static [[(f64, f64); 2]],
}

/// The mark of the notes feed: 3 lines of a list, each shorter than the
/// one above, from one left edge.
pub const FEED_MARK: Mark = Mark {
    name: "Лента заметок",
    strokes: &[
        [(-0.6, 0.45), (0.6, 0.45)],
        [(-0.6, 0.0), (0.3, 0.0)],
        [(-0.6, -0.45), (0.0, -0.45)],
    ],
};

#[cfg(test)]
mod tests {
    use super::FEED_MARK;

    #[test]
    fn the_feed_mark_fits_its_circle_and_reads_as_a_list() {
        for [start, end] in FEED_MARK.strokes {
            for (x, y) in [start, end] {
                assert!(x.hypot(*y) <= 1.0, "inside the circle");
            }
            assert!((start.1 - end.1).abs() < 1e-9, "a straight line across");
            assert!((start.0 + 0.6).abs() < 1e-9, "one left edge");
        }
        let lengths: Vec<f64> = FEED_MARK.strokes.iter().map(|[a, b]| b.0 - a.0).collect();
        assert!(
            lengths.windows(2).all(|pair| pair[0] > pair[1]),
            "shorter and shorter"
        );
    }
}
