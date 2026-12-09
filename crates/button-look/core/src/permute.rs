//! Keyed permutations: the source of every random choice.
//!
//! A Feistel network is a bijection for any round function, so different
//! inputs always give different outputs.

/// A 32-bit integer hash with low bias (Chris Wellons, `lowbias32`).
const fn mix32(value: u32) -> u32 {
    let mut x = value;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// The `SplitMix64` finalizer: a 64-bit integer hash.
pub(crate) const fn mix64(value: u64) -> u64 {
    let mut x = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

const fn split(value: u64) -> (u32, u32) {
    let bytes = value.to_be_bytes();
    (
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
    )
}

fn join(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

/// A keyed bijection on `u64`: 4 balanced Feistel rounds of 32 bits.
pub(crate) fn permute64(value: u64, keys: [u32; 4]) -> u64 {
    let (mut left, mut right) = split(value);
    for key in keys {
        let next = left ^ mix32(right ^ key);
        left = right;
        right = next;
    }
    join(left, right)
}

/// The top 32 bits of a `u64`.
pub(crate) const fn high32(value: u64) -> u32 {
    split(value).0
}

/// A keyed bijection on `[0, size)`.
///
/// It runs a balanced Feistel network on the smallest even bit width that
/// holds `size - 1`, and walks the cycle until the value is below `size`.
/// The walk ends because the network is a permutation of that width.
pub(crate) fn permute_below(value: u64, size: u64, seed: u64) -> u64 {
    if size <= 1 {
        return 0;
    }
    let bits = (size - 1).bit_width();
    let half = bits.div_ceil(2);
    let mask = (1_u64 << half) - 1;
    let keys = [
        mix64(seed),
        mix64(seed ^ 1),
        mix64(seed ^ 2),
        mix64(seed ^ 3),
    ];
    let mut x = value % size;
    loop {
        let mut left = (x >> half) & mask;
        let mut right = x & mask;
        for key in keys {
            let next = left ^ (mix64(right ^ key) & mask);
            left = right;
            right = next;
        }
        x = (left << half) | right;
        if x < size {
            return x;
        }
    }
}

/// The item at `serial` in an endless sequence over `[0, size)`.
///
/// Each run of `size` serials (an epoch) is a new shuffle of every item, so
/// two neighbours inside an epoch never match. If an epoch would start with
/// the last item of the epoch before it, its first 2 items swap. A swap
/// never moves the last item when `size` is 3 or more, so the rule needs no
/// look further back. Sizes below 3 alternate.
pub(crate) fn spread(serial: u64, size: u64, seed: u64) -> u64 {
    if size <= 2 {
        return serial % size.max(1);
    }
    let shuffle =
        |epoch: u64, position: u64| permute_below(position, size, mix64(seed ^ mix64(epoch)));
    let epoch = serial / size;
    let position = serial % size;
    let swap = epoch > 0 && shuffle(epoch, 0) == shuffle(epoch - 1, size - 1);
    let position = if swap && position < 2 {
        1 - position
    } else {
        position
    };
    shuffle(epoch, position)
}

#[cfg(test)]
mod tests {
    use super::{join, permute_below, permute64, split, spread};
    use std::collections::HashSet;

    fn unpermute64(value: u64, keys: [u32; 4]) -> u64 {
        let (mut left, mut right) = split(value);
        for key in keys.into_iter().rev() {
            let previous = right ^ super::mix32(left ^ key);
            right = left;
            left = previous;
        }
        join(left, right)
    }

    #[test]
    fn permute64_round_trips() {
        let keys = [7, 99, 0xdead_beef, 12];
        let mut x = 0x0123_4567_89ab_cdef_u64;
        for _ in 0..10_000 {
            x = super::mix64(x);
            assert_eq!(
                unpermute64(permute64(x, keys), keys),
                x,
                "the network must invert"
            );
        }
    }

    #[test]
    fn permute_below_is_a_permutation() {
        for size in [2_u64, 3, 5, 151, 256, 1000] {
            let seen: HashSet<u64> = (0..size)
                .map(|i| permute_below(i, size, size * 31))
                .collect();
            assert_eq!(
                seen.len(),
                usize::try_from(size).unwrap(),
                "size {size} must map onto itself"
            );
            assert!(
                seen.iter().all(|&v| v < size),
                "every value must stay below {size}"
            );
        }
        assert_eq!(permute_below(5, 1, 3), 0, "a domain of 1 has only 0");
    }

    #[test]
    fn spread_never_repeats_a_neighbour() {
        for size in [2_u64, 3, 5, 151] {
            for seed in 0..20 {
                let mut previous = spread(0, size, seed);
                for serial in 1..(size * 40) {
                    let item = spread(serial, size, seed);
                    assert_ne!(item, previous, "size {size}, seed {seed}, serial {serial}");
                    previous = item;
                }
            }
        }
        assert_eq!(spread(9, 1, 3), 0, "a domain of 1 has only 0");
    }

    #[test]
    fn spread_shows_each_item_once_per_epoch() {
        let seen: HashSet<u64> = (151..302).map(|s| spread(s, 151, 4)).collect();
        assert_eq!(seen.len(), 151, "an epoch must hold every item");
    }
}
