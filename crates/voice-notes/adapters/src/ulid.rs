//! ULIDs: 48 bits of time and 80 bits of randomness in 26 Crockford base32 characters.

use std::sync::{Mutex, PoisonError};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const MASK_80: u128 = (1 << 80) - 1;

/// The ULID of a time and 80 bits.
pub(crate) fn encode(ms: i64, random: u128) -> String {
    let time = u128::try_from(ms).unwrap_or(0) & ((1 << 48) - 1);
    let value = (time << 80) | (random & MASK_80);
    (0..26)
        .rev()
        .map(|i| {
            let index = usize::try_from((value >> (5 * i)) & 31).unwrap_or(0);
            char::from(ALPHABET[index])
        })
        .collect()
}

/// Makes ids that sort in the order of creation, also inside one millisecond.
#[derive(Debug, Default)]
pub(crate) struct Generator {
    last: Mutex<(i64, u128)>,
}

impl Generator {
    pub(crate) fn next(&self, now_ms: i64) -> String {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let random = if last.0 >= now_ms && last.1 < MASK_80 {
            // The same millisecond, or a clock that went back: count up from the last id.
            last.1 + 1
        } else {
            let mut bytes = [0_u8; 10];
            if getrandom::fill(&mut bytes).is_err() {
                bytes = [0; 10];
            }
            bytes
                .iter()
                .fold(0_u128, |acc, byte| (acc << 8) | u128::from(*byte))
        };
        let ms = now_ms.max(last.0);
        *last = (ms, random);
        encode(ms, random)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_has_26_characters_and_sorts_by_time() {
        let early = encode(1_000, 5);
        let late = encode(2_000, 0);
        assert_eq!((early.len(), late.len()), (26, 26), "length");
        assert!(early < late, "time first");
        assert_eq!(encode(0, 0), "0".repeat(26), "zero");
    }

    #[test]
    fn ids_of_one_millisecond_still_grow() {
        let ids = Generator::default();
        let a = ids.next(5_000);
        let b = ids.next(5_000);
        let c = ids.next(4_000);
        assert!(a < b && b < c, "{a} {b} {c}");
    }
}
