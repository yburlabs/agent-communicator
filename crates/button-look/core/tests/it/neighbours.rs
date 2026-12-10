//! 2 neighbouring serials look clearly different.

use crate::support::Stream;
use button_look::look_for;

fn hue_step(first: f64, second: f64) -> f64 {
    let d = (second - first).rem_euclid(360.0);
    d.min(360.0 - d)
}

#[test]
fn neighbours_differ_in_hue_symbol_and_loop_kind() {
    let mut stream = Stream(3);
    for _ in 0..50 {
        let key = stream.key();
        let start = stream.next() >> 1;
        let mut previous = look_for(key, start);
        for serial in start + 1..start + 2_000 {
            let look = look_for(key, serial);
            let step = hue_step(
                previous.palette.rest_stops[0].oklch.h,
                look.palette.rest_stops[0].oklch.h,
            );
            assert!(
                (step - 137.5).abs() < 0.1,
                "serial {serial}: the hue moved {step}"
            );
            assert_ne!(
                previous.glyph.symbol.trim_end_matches(".fill"),
                look.glyph.symbol.trim_end_matches(".fill"),
                "serial {serial} repeats the symbol"
            );
            assert_ne!(
                previous.animation.primary.kind, look.animation.primary.kind,
                "serial {serial} repeats the loop kind"
            );
            previous = look;
        }
    }
}

#[test]
fn the_last_serial_follows_its_neighbour() {
    let key = Stream(4).key();
    let last = look_for(key, u64::MAX);
    let before = look_for(key, u64::MAX - 1);
    assert_ne!(
        last.glyph.symbol, before.glyph.symbol,
        "the last serial still differs"
    );
}
