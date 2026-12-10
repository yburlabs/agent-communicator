//! Linear resampling of speech to the rate of the sound device.

/// Turns mono sound at one rate into sound at another, a chunk at a time.
/// The state carries over between chunks, so no click shows at a seam.
#[derive(Debug)]
pub(crate) struct Resampler {
    rate_in: u64,
    rate_out: u64,
    /// The number of the next output sample.
    next_out: u64,
    /// The number of the input sample that `buffer` starts with.
    offset: u64,
    buffer: Vec<f32>,
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a fraction of two small integers, and f32 has no From<u64>"
)]
fn fraction(numerator: u64, denominator: u64) -> f32 {
    numerator as f32 / denominator as f32
}

impl Resampler {
    /// A resampler from `rate_in` to `rate_out` samples for each second.
    pub(crate) fn new(rate_in: u32, rate_out: u32) -> Self {
        Self {
            rate_in: u64::from(rate_in.max(1)),
            rate_out: u64::from(rate_out.max(1)),
            next_out: 0,
            offset: 0,
            buffer: Vec::new(),
        }
    }

    /// The rate that this resampler reads.
    pub(crate) const fn rate_in(&self) -> u64 {
        self.rate_in
    }

    /// Add input sound and give the output sound that is ready.
    pub(crate) fn push(&mut self, input: &[f32]) -> Vec<f32> {
        self.buffer.extend_from_slice(input);
        let mut out = Vec::new();
        loop {
            let position = self.next_out.saturating_mul(self.rate_in);
            let index = position / self.rate_out;
            let local = usize::try_from(index.saturating_sub(self.offset)).unwrap_or(usize::MAX);
            let (Some(a), Some(b)) = (
                self.buffer.get(local).copied(),
                self.buffer.get(local.saturating_add(1)).copied(),
            ) else {
                break;
            };
            let t = fraction(position % self.rate_out, self.rate_out);
            out.push((b - a).mul_add(t, a));
            self.next_out = self.next_out.saturating_add(1);
        }
        // Keep from the sample that the next output sample needs.
        let keep_from = self.next_out.saturating_mul(self.rate_in) / self.rate_out;
        let drop = usize::try_from(keep_from.saturating_sub(self.offset))
            .unwrap_or(usize::MAX)
            .min(self.buffer.len());
        self.buffer.drain(..drop);
        self.offset = self.offset.saturating_add(u64::try_from(drop).unwrap_or(0));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_rate_gives_the_same_sound() {
        let mut resampler = Resampler::new(8_000, 8_000);
        let out = resampler.push(&[0.0, 0.5, 1.0, 0.5]);
        assert_eq!(
            out,
            vec![0.0, 0.5, 1.0],
            "the last sample waits for its neighbour"
        );
    }

    #[test]
    fn doubling_the_rate_puts_a_middle_sample_between() {
        let mut resampler = Resampler::new(100, 200);
        let out = resampler.push(&[0.0, 1.0, 0.0]);
        assert_eq!(out, vec![0.0, 0.5, 1.0, 0.5], "{out:?}");
    }

    #[test]
    fn chunks_give_the_same_sound_as_one_piece() {
        let sound: Vec<f32> = (0..50_u8).map(|n| f32::from(n) / 50.0).collect();
        let whole = Resampler::new(22_050, 48_000).push(&sound);
        let mut parts = Resampler::new(22_050, 48_000);
        let mut joined = Vec::new();
        for chunk in sound.chunks(7) {
            joined.extend(parts.push(chunk));
        }
        assert_eq!(joined, whole, "the same samples");
        assert!(whole.len() > 100, "about 2.2 times as many");
    }
}
