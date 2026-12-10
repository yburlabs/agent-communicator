//! The look of a serial.
//!
//! # Why no 2 serials share a look
//!
//! 1. Each block of 3 serials has one calm serial, with no second loop,
//!    and 2 busy serials. A keyed choice picks the calm one. So a serial
//!    maps to its class and to an index inside the class, and 2 serials
//!    never share both.
//! 2. `permute_below` maps the index to a code below the size of the
//!    class's code space: a bijection, so 2 indexes never share a code,
//!    and the codes spread evenly over the whole space.
//! 3. `Digits` reads the code in mixed radix. The radices multiply to
//!    exactly the size of the code space (a test checks this), so the
//!    digits are a bijection of the code, and every digit value occurs.
//! 4. Each digit sets one field through a map that the look shows and
//!    that has an inverse. A map can depend on fields that come from the
//!    serial, such as the hue or the primary loop kind, because the look
//!    shows those fields too.
//!
//! So the look gives back its class and digits, the digits give back the
//! code, and the code gives back the serial. This holds for every serial
//! below `LOOK_COUNT`, about 1.1e17.
//!
//! # Why 2 neighbours look different
//!
//! The serial alone sets the hue, the symbol and the primary loop kind.
//! The hue moves by the golden angle, about 137.5 degrees, on each look.
//! The symbol and the loop kind come from `spread`, which never gives the
//! same item to 2 neighbours.

use crate::aurora::aurora;
use crate::color::{color, contrast, max_chroma};
use crate::drift;
use crate::gradient;
use crate::permute::{high32, mix64, permute_below, spread};
use crate::symbols::SYMBOLS;
use button_look_contract::{
    Animation, Aura, ButtonLook, Color, Glyph, Harmony, LookKey, Loop, LoopKind, Material, Palette,
    Shadow, Spring, SymbolEffect, SymbolRendering, SymbolScale, SymbolWeight,
};
use core::f64::consts::TAU;

/// Regular to heavy: lighter strokes vanish on the glass.
const WEIGHTS: [SymbolWeight; 5] = [
    SymbolWeight::Regular,
    SymbolWeight::Medium,
    SymbolWeight::Semibold,
    SymbolWeight::Bold,
    SymbolWeight::Heavy,
];
/// No multicolor: most symbols draw it in black or in their own colors,
/// which ignore the palette.
const RENDERINGS: [SymbolRendering; 3] = [
    SymbolRendering::Monochrome,
    SymbolRendering::Hierarchical,
    SymbolRendering::Palette,
];
const SCALES: [SymbolScale; 3] = [SymbolScale::Small, SymbolScale::Medium, SymbolScale::Large];
const HARMONIES: [Harmony; 3] = [Harmony::Tonal, Harmony::Analogous, Harmony::Wide];
const EFFECTS: [SymbolEffect; 6] = [
    SymbolEffect::Bounce,
    SymbolEffect::Pulse,
    SymbolEffect::Wiggle,
    SymbolEffect::Breathe,
    SymbolEffect::Scale,
    SymbolEffect::VariableColor,
];
const KINDS: [LoopKind; 5] = [
    LoopKind::Wobble,
    LoopKind::Orbit,
    LoopKind::Pulse,
    LoopKind::HueDrift,
    LoopKind::GradientSway,
];

/// The levels of one continuous field.
const LEVELS: u64 = 8;
/// The levels of a lightness field.
const FINE: u64 = 16;
/// The levels of a small field.
const FEW: u64 = 4;
/// The gradient directions.
const ANGLES: u64 = 16;
const AURA_SYMMETRIES: u64 = 6;
/// One symmetry, n1, n2 and opacity. Every look has an aura.
const AURA: u64 = AURA_SYMMETRIES * FEW * FEW * 2;

/// Every radix that a calm look reads, in order. A busy look reads 3 more:
/// the second loop kind (4), amplitude and period (`LEVELS` each).
const RADICES: [u64; 19] = [
    5,      // weight
    2,      // filled
    3,      // rendering
    3,      // scale
    AURA,   // aura
    3,      // harmony
    LEVELS, // harmony spread
    ANGLES, // gradient angle
    FINE,   // rest lightness
    LEVELS, // rest chroma share
    FINE,   // hover lightness
    LEVELS, // hover chroma share
    FEW,    // rest tint alpha
    FEW,    // hover scale
    LEVELS, // hover-in response
    LEVELS, // hover-in bounce
    6,      // symbol effect
    LEVELS, // primary amplitude
    LEVELS, // primary period
];

const fn product(radices: &[u64]) -> u64 {
    let mut product = 1;
    let mut rest = radices;
    while let [first, tail @ ..] = rest {
        product *= *first;
        rest = tail;
    }
    product
}

/// The code space of a calm look. Overflow here fails the build.
const CALM_SPACE: u64 = product(&RADICES);
/// The code space of a busy look: a calm look and a second loop.
const BUSY_SPACE: u64 = CALM_SPACE * 4 * LEVELS * LEVELS;
/// How many serials have a unique look: every block of 3 needs one calm
/// code, so the calm space sets the limit.
pub(crate) const LOOK_COUNT: u64 = CALM_SPACE * 3;
// Every u64 product above is checked for overflow when it builds.
const _: () = assert!(LOOK_COUNT > 1 << 56, "at least 2^56 unique looks");

/// Reads a code as mixed-radix digits, lowest first. `used` is the
/// product of the radices read so far, for the tests.
struct Digits {
    code: u64,
    used: u128,
}

impl Digits {
    const fn new(code: u64) -> Self {
        Self { code, used: 1 }
    }

    fn take(&mut self, radix: u64) -> u64 {
        let digit = self.code % radix;
        self.code /= radix;
        self.used *= u128::from(radix);
        digit
    }

    /// A value on an even grid of `levels` points from `low` to `high`.
    fn level(&mut self, levels: u64, low: f64, high: f64) -> f64 {
        let digit = self.take(levels);
        grid(digit, levels, low, high)
    }

    fn pick<T: Copy, const N: usize>(&mut self, items: &[T; N], fallback: T) -> T {
        let digit = self.take(count(N));
        nth(items, digit, fallback)
    }
}

pub(crate) fn grid(digit: u64, levels: u64, low: f64, high: f64) -> f64 {
    let step = small(digit) / small(levels.saturating_sub(1).max(1));
    (high - low).mul_add(step, low)
}

/// A small integer as `f64`. Every caller passes a value below 2^32.
fn small(value: u64) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

/// A length as `u64`. Every length here is small.
fn count(length: usize) -> u64 {
    u64::try_from(length).unwrap_or(1)
}

/// The item at `index`. Every caller passes an index below `N`, so it
/// never gets `fallback`.
fn nth<T: Copy, const N: usize>(items: &[T; N], index: u64, fallback: T) -> T {
    usize::try_from(index)
        .ok()
        .and_then(|i| items.get(i).copied())
        .unwrap_or(fallback)
}

/// Seeds for the separate choices, made from the key.
struct Seeds {
    hue: u64,
    symbol: u64,
    kind: u64,
    calm: u64,
    calm_code: u64,
    busy_code: u64,
    aurora: u64,
}

impl Seeds {
    fn new(key: LookKey) -> Self {
        let [a, b, c, d] = key.0;
        let base =
            mix64((u64::from(a) << 32) | u64::from(b)) ^ mix64((u64::from(c) << 32) | u64::from(d));
        Self {
            hue: mix64(base ^ 0x68),
            symbol: mix64(base ^ 0x73),
            kind: mix64(base ^ 0x6b),
            calm: mix64(base ^ 0x63),
            calm_code: mix64(base ^ 0x43),
            busy_code: mix64(base ^ 0x42),
            aurora: mix64(base ^ 0x61),
        }
    }
}

/// The hue of a serial: a golden-angle step from a hue that the key sets.
fn base_hue(serial: u64, seed: u64) -> f64 {
    // 2^64 divided by the golden ratio, so each step turns 0.618 of a circle.
    let turn = serial
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .wrapping_add(seed);
    f64::from(high32(turn)) / 4_294_967_296.0 * 360.0
}

fn wrap(degrees: f64) -> f64 {
    degrees.rem_euclid(360.0)
}

/// The look of one serial. The same key and serial always give the same
/// look, and 2 serials below `LOOK_COUNT` never give the same look.
pub(crate) fn look_for(key: LookKey, serial: u64) -> ButtonLook {
    decode(key, serial).0
}

/// The class of a serial: calm (no second loop) or busy, and its index
/// inside the class. Each block of 3 serials has 1 calm and 2 busy ones.
fn class(serial: u64, seeds: &Seeds) -> (bool, u64) {
    let block = serial / 3;
    let place = serial % 3;
    let calm = mix64(seeds.calm ^ block) % 3;
    if place == calm {
        (true, block)
    } else {
        // The rank of the place among the 2 busy places: 0 or 1.
        (false, 2 * block + place - u64::from(place > calm))
    }
}

/// The look of a serial, and the product of the radices it read.
fn decode(key: LookKey, serial: u64) -> (ButtonLook, u128) {
    let seeds = Seeds::new(key);
    let (calm, index) = class(serial % LOOK_COUNT, &seeds);
    let code = if calm {
        permute_below(index, CALM_SPACE, seeds.calm_code)
    } else {
        permute_below(index, BUSY_SPACE, seeds.busy_code)
    };
    let mut digits = Digits::new(code);
    let glyph = glyph(serial, &seeds, &mut digits);
    let palette = palette(base_hue(serial, seeds.hue), &mut digits);
    let material = Material {
        rest_tint_alpha: digits.level(FEW, 0.18, 0.30),
        hover_opacity: 1.0,
        hover_scale: digits.level(FEW, 1.04, 1.10),
    };
    let animation = animation(serial, &seeds, &palette, calm, &mut digits);
    let look = ButtonLook {
        serial,
        glyph,
        palette,
        material,
        animation,
        aurora: aurora(serial, seeds.aurora, &palette),
    };
    (look, digits.used)
}

fn glyph(serial: u64, seeds: &Seeds, digits: &mut Digits) -> Glyph {
    let index = spread(serial, count(SYMBOLS.len()), seeds.symbol);
    let (outline, fill) = nth(&SYMBOLS, index, ("sparkles", "sparkles"));
    let weight = digits.pick(&WEIGHTS, SymbolWeight::Regular);
    let filled = digits.take(2) == 1;
    Glyph {
        symbol: if filled { fill } else { outline },
        filled,
        weight,
        rendering: digits.pick(&RENDERINGS, SymbolRendering::Monochrome),
        scale: digits.pick(&SCALES, SymbolScale::Medium),
        aura: Some(aura(digits.take(AURA))),
    }
}

fn aura(digit: u64) -> Aura {
    let mut parts = Digits::new(digit);
    let symmetry = 3 + u8::try_from(parts.take(AURA_SYMMETRIES)).unwrap_or(0);
    Aura {
        symmetry,
        n1: parts.level(FEW, 6.0, 12.0),
        n2: parts.level(FEW, 2.0, 4.0),
        opacity: parts.level(2, 0.08, 0.14),
    }
}

fn palette(hue: f64, digits: &mut Digits) -> Palette {
    let harmony = digits.pick(&HARMONIES, Harmony::Analogous);
    let width = digits.take(LEVELS);
    // Each list is in gradient order, with the base hue first. Every hue
    // turns the same way and the sweep stays under 100 degrees, so the
    // gradient never becomes a rainbow. Wider sweeps get less chroma.
    let (offset, rest_cap, hover_cap, rest_step, hover_step) = match harmony {
        Harmony::Tonal => (grid(width, LEVELS, 3.0, 8.0), 0.12, 0.19, 0.045, 0.05),
        Harmony::Analogous => (grid(width, LEVELS, 12.0, 26.0), 0.12, 0.19, 0.03, 0.04),
        Harmony::Wide => (grid(width, LEVELS, 32.0, 46.0), 0.10, 0.16, 0.02, 0.03),
    };
    let hues = [hue, hue + offset, 2.0f64.mul_add(offset, hue)];
    let hues = hues.map(wrap);
    let gradient_angle_deg = grid(digits.take(ANGLES), ANGLES, 0.0, 360.0 - 360.0 / 16.0);
    let rest_stops = stops(
        hues,
        &Band {
            digit: digits.take(FINE),
            levels: FINE,
            // Not too light: the white glyph keeps some contrast to the
            // tint, and its shadow does the rest.
            usual: (0.62, 0.76),
            warm: (0.76, 0.84),
            step: rest_step,
        },
        &Band {
            digit: digits.take(LEVELS),
            levels: LEVELS,
            usual: (0.40, 0.80),
            warm: (0.60, 0.90),
            step: 0.0,
        },
        rest_cap,
    );
    let ceiling = white_ceiling(hues, hover_step, hover_cap);
    let hover_stops = stops(
        hues,
        &Band {
            digit: digits.take(FINE),
            levels: FINE,
            usual: (ceiling - 0.12, ceiling),
            warm: (0.80, 0.88),
            step: hover_step,
        },
        &Band {
            digit: digits.take(LEVELS),
            levels: LEVELS,
            usual: (0.55, 0.95),
            warm: (0.75, 0.98),
            step: 0.0,
        },
        hover_cap,
    );
    Palette {
        harmony,
        rest_stops,
        hover_stops,
        gradient_angle_deg,
        glyph_rest: color(1.0, 0.0, hue),
        glyph_shadow: Shadow {
            color: ink(hue),
            alpha: 0.45,
            radius_pt: 3.0,
            offset_y_pt: -1.0,
        },
        glyph_hover: glyph_color(&gradient::colors::<GRADIENT_SAMPLES>(&hover_stops), hue),
    }
}

/// The highest base lightness, at most 0.63, at which a white glyph keeps
/// 3.4:1 to every hover stop. The margin above 3:1 covers the gradient
/// samples and a hue drift. It depends only on the hues and the harmony,
/// which the look shows, so each lightness level stays distinct.
fn white_ceiling(hues: [f64; 3], step: f64, cap: f64) -> f64 {
    let white = color(1.0, 0.0, 0.0);
    let [h0, h1, h2] = hues;
    let readable = |base: f64| {
        [(h0, 0.0), (h1, step), (h2, -step)]
            .iter()
            .all(|&(h, offset)| {
                let l = base + offset;
                let most = max_chroma(l, h).min(cap);
                [0.55, 0.95]
                    .iter()
                    .all(|&share| contrast(white, color(l, share * most, h)) >= 3.4)
            })
    };
    let (mut low, mut high) = (0.30, 0.63);
    if readable(high) {
        return high;
    }
    for _ in 0..10 {
        let middle = f64::midpoint(low, high);
        if readable(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

/// How many gradient samples the glyph contrast is checked against.
const GRADIENT_SAMPLES: usize = 7;

/// One digit of lightness or chroma share, and its range. Warm hues (about
/// 52 to 148 degrees: amber, yellow, yellow-green) turn olive or brown
/// when dark or dull, so they get the `warm` range.
struct Band {
    digit: u64,
    levels: u64,
    usual: (f64, f64),
    warm: (f64, f64),
    step: f64,
}

impl Band {
    /// The value at warmth `w`. The range depends only on the hues, which
    /// the look shows, so each digit stays distinct.
    fn at(&self, w: f64) -> f64 {
        let low = (self.warm.0 - self.usual.0).mul_add(w, self.usual.0);
        let high = (self.warm.1 - self.usual.1).mul_add(w, self.usual.1);
        grid(self.digit, self.levels, low, high)
    }
}

/// 1 at hue 100 (yellow), falling smoothly to 0 at 48 degrees away: from
/// amber to yellow-green, the hues that turn olive when dark. Only these
/// keep a light fill and a dark glyph.
fn warmth(h: f64) -> f64 {
    let d = (h - 100.0).rem_euclid(360.0);
    let d = d.min(360.0 - d);
    if d >= 48.0 {
        0.0
    } else {
        f64::midpoint(1.0, (core::f64::consts::PI * d / 48.0).cos())
    }
}

/// 3 stops at lightness `l`, `l + step` and `l - step`. Each chroma is a
/// share of the most that its gamut allows, never above `cap`. The share
/// keeps each level distinct: the look never clips a color.
fn stops(hues: [f64; 3], lightness: &Band, share: &Band, cap: f64) -> [Color; 3] {
    let [h0, h1, h2] = hues;
    let step = lightness.step;
    // The warmest hue lifts the whole palette, so the stops stay close in
    // lightness and one glyph color reads on all of them.
    let w = hues.iter().copied().map(warmth).fold(0.0, f64::max);
    [(h0, 0.0), (h1, step), (h2, -step)].map(|(h, offset)| {
        let l = lightness.at(w) + offset;
        color(l, share.at(warmth(h)) * max_chroma(l, h).min(cap), h)
    })
}

/// White if it keeps 3.15:1 to every color, as on Apple's own colored icons.
/// Otherwise the one of white and a dark ink of the base hue with the
/// higher contrast to the weakest color.
fn glyph_color<const N: usize>(stops: &[Color; N], hue: f64) -> Color {
    let white = color(0.985, 0.0, hue);
    let ink = ink(hue);
    let weakest = |glyph: Color| {
        stops
            .iter()
            .map(|&stop| contrast(glyph, stop))
            .fold(f64::INFINITY, f64::min)
    };
    let white_contrast = weakest(white);
    // A margin above 3:1 leaves room for a visible hue drift.
    if white_contrast >= 3.15 || white_contrast >= weakest(ink) {
        white
    } else {
        ink
    }
}

/// A dark ink of the hue, for a glyph or a shadow.
fn ink(hue: f64) -> Color {
    color(0.25, (0.9 * max_chroma(0.25, hue)).min(0.04), hue)
}

fn spring(response_s: f64, bounce: f64) -> Spring {
    let stiffness = (TAU / response_s).powi(2);
    Spring {
        response_s,
        bounce,
        stiffness,
        damping: 2.0 * (1.0 - bounce) * stiffness.sqrt(),
    }
}

fn animation(
    serial: u64,
    seeds: &Seeds,
    palette: &Palette,
    calm: bool,
    digits: &mut Digits,
) -> Animation {
    // Only a hue drift needs the limit, and at most one loop drifts.
    let drift_limit = || drift::limit(&palette.hover_stops, palette.glyph_hover, LEVELS);
    let hover_in = spring(
        digits.level(LEVELS, 0.30, 0.55),
        digits.level(LEVELS, 0.0, 0.25),
    );
    let symbol_effect = digits.pick(&EFFECTS, SymbolEffect::Bounce);
    let position = spread(serial, count(KINDS.len()), seeds.kind);
    let kind = nth(&KINDS, position, LoopKind::Wobble);
    let primary = motion(kind, digits.take(LEVELS), digits.take(LEVELS), drift_limit);
    let secondary = (!calm).then(|| {
        // Skip 1 to 4 places from the primary kind: never the primary kind.
        let other = (position + 1 + digits.take(4)) % count(KINDS.len());
        let other = nth(&KINDS, other, LoopKind::Orbit);
        motion(other, digits.take(LEVELS), digits.take(LEVELS), drift_limit)
    });
    Animation {
        hover_in,
        hover_out: spring(0.4, 0.0),
        symbol_effect,
        primary,
        secondary,
    }
}

/// A loop of `kind`. The ranges keep every motion calm: each cycle takes
/// at least 1.2 s, far below the 3 flashes a second of WCAG 2.3.1. A hue
/// drift goes up to `drift_limit`, so the glyph stays readable.
fn motion(kind: LoopKind, amplitude: u64, period: u64, drift_limit: impl Fn() -> f64) -> Loop {
    let (amplitude_range, period_range) = match kind {
        LoopKind::Wobble => ((4.0, 10.0), (1.8, 3.5)),
        LoopKind::Orbit => ((1.0, 3.0), (3.0, 6.0)),
        LoopKind::Pulse => ((0.02, 0.06), (1.2, 2.4)),
        LoopKind::HueDrift => {
            let high = drift_limit();
            ((high / 2.0, high), (4.0, 9.0))
        }
        LoopKind::GradientSway => ((30.0, 90.0), (6.0, 12.0)),
    };
    Loop {
        kind,
        amplitude: grid(amplitude, LEVELS, amplitude_range.0, amplitude_range.1),
        period_s: grid(period, LEVELS, period_range.0, period_range.1),
    }
}

#[cfg(test)]
mod tests {
    use super::{BUSY_SPACE, CALM_SPACE, Seeds, class, decode, look_for};
    use button_look_contract::LookKey;
    use std::collections::HashSet;

    #[test]
    fn each_look_reads_exactly_its_code_space() {
        let key = LookKey([5, 6, 7, 8]);
        for serial in 0..300 {
            let (look, used) = decode(key, serial);
            let space = if look.animation.secondary.is_some() {
                BUSY_SPACE
            } else {
                CALM_SPACE
            };
            assert_eq!(
                used,
                u128::from(space),
                "serial {serial} reads its whole space"
            );
        }
    }

    #[test]
    fn classes_split_each_block_into_1_calm_and_2_busy() {
        let seeds = Seeds::new(LookKey([1, 1, 1, 1]));
        let mut calm = HashSet::new();
        let mut busy = HashSet::new();
        for serial in 0..3_000 {
            let (is_calm, index) = class(serial, &seeds);
            let fresh = if is_calm {
                calm.insert(index)
            } else {
                busy.insert(index)
            };
            assert!(fresh, "serial {serial} repeats an index");
        }
        assert_eq!(calm.len(), 1_000, "1 calm serial in each block");
        assert_eq!(busy.len(), 2_000, "2 busy serials in each block");
        assert!(calm.iter().all(|&i| i < 1_000), "calm indexes are dense");
        assert!(busy.iter().all(|&i| i < 2_000), "busy indexes are dense");
    }

    #[test]
    fn a_look_is_deterministic() {
        let key = LookKey([1, 2, 3, 4]);
        assert_eq!(
            look_for(key, 42),
            look_for(key, 42),
            "same key and serial, same look"
        );
        assert_ne!(
            look_for(key, 42).palette,
            look_for(LookKey([1, 2, 3, 5]), 42).palette,
            "another key gives another look"
        );
    }
}
