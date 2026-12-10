//! No 2 serials give the same look.

use crate::support::{Stream, fingerprint};
use button_look::look_for;
use std::collections::HashSet;

#[test]
fn random_serials_far_apart_give_distinct_looks() {
    let mut stream = Stream(2);
    for _ in 0..20 {
        let key = stream.key();
        let mut seen = HashSet::new();
        for _ in 0..1_000 {
            let serial = stream.next();
            let look = look_for(key, serial);
            assert_eq!(look.serial, serial, "the look keeps its serial");
            seen.insert((serial, fingerprint(&look)));
        }
        let serials: HashSet<u64> = seen.iter().map(|&(s, _)| s).collect();
        let looks: HashSet<u128> = seen.iter().map(|&(_, f)| f).collect();
        assert_eq!(serials.len(), looks.len(), "each serial needs its own look");
    }
}
