//! Helpers for the tests: a seeded number stream and a look fingerprint.

use button_look_contract::{ButtonLook, Color, Loop};
use std::hash::{DefaultHasher, Hash, Hasher};

/// A seeded `SplitMix64` stream, so every run tests the same cases.
pub(crate) struct Stream(pub(crate) u64);

impl Stream {
    pub(crate) const fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }

    pub(crate) fn key(&mut self) -> button_look_contract::LookKey {
        let [a, b] = split(self.next());
        let [c, d] = split(self.next());
        button_look_contract::LookKey([a, b, c, d])
    }
}

fn split(value: u64) -> [u32; 2] {
    [
        u32::try_from(value >> 32).unwrap(),
        u32::try_from(value & 0xffff_ffff).unwrap(),
    ]
}

fn color(state: &mut impl Hasher, color: Color) {
    for v in [color.oklch.l, color.oklch.c, color.oklch.h] {
        v.to_bits().hash(state);
    }
}

fn motion(state: &mut impl Hasher, motion: Option<Loop>) {
    motion.map(|m| m.kind).hash(state);
    if let Some(m) = motion {
        m.amplitude.to_bits().hash(state);
        m.period_s.to_bits().hash(state);
    }
}

fn hash_with(salt: u8, look: &ButtonLook) -> u64 {
    let mut state = DefaultHasher::new();
    salt.hash(&mut state);
    let glyph = look.glyph;
    (
        glyph.symbol,
        glyph.filled,
        glyph.weight,
        glyph.rendering,
        glyph.scale,
    )
        .hash(&mut state);
    glyph.aura.map(|a| a.symmetry).hash(&mut state);
    if let Some(aura) = glyph.aura {
        [aura.n1, aura.n2, aura.opacity]
            .map(f64::to_bits)
            .hash(&mut state);
    }
    let palette = look.palette;
    palette.harmony.hash(&mut state);
    palette.gradient_angle_deg.to_bits().hash(&mut state);
    for stop in palette.rest_stops.into_iter().chain(palette.hover_stops) {
        color(&mut state, stop);
    }
    color(&mut state, palette.glyph_rest);
    color(&mut state, palette.glyph_shadow.color);
    color(&mut state, palette.glyph_hover);
    let material = look.material;
    [
        material.rest_tint_alpha,
        material.hover_opacity,
        material.hover_scale,
    ]
    .map(f64::to_bits)
    .hash(&mut state);
    let animation = look.animation;
    for spring in [animation.hover_in, animation.hover_out] {
        [spring.response_s, spring.bounce]
            .map(f64::to_bits)
            .hash(&mut state);
    }
    animation.symbol_effect.hash(&mut state);
    motion(&mut state, Some(animation.primary));
    motion(&mut state, animation.secondary);
    state.finish()
}

/// A 128-bit hash of every visible field of a look, without the serial.
/// Equal looks give equal fingerprints, so a set of fingerprints finds
/// every repeat.
pub(crate) fn fingerprint(look: &ButtonLook) -> u128 {
    (u128::from(hash_with(1, look)) << 64) | u128::from(hash_with(2, look))
}
