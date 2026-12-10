//! Every look stays in the ranges that the contract states.

use crate::support::Stream;
use button_look::{gradient_colors, hue_drift_frames, look_for};
use button_look_contract::{ButtonLook, Color, Loop, LoopKind, SymbolWeight};

fn within(value: f64, low: f64, high: f64, what: &str) {
    assert!(
        (low - 1e-9..=high + 1e-9).contains(&value),
        "{what} is {value}, not in {low}..={high}"
    );
}

fn luminance(color: Color) -> f64 {
    let linear = |v: f64| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.0722_f64.mul_add(
        linear(color.srgb.b),
        0.2126_f64.mul_add(linear(color.srgb.r), 0.7152 * linear(color.srgb.g)),
    )
}

fn contrast(first: Color, second: Color) -> f64 {
    let (a, b) = (luminance(first), luminance(second));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn color_ok(color: Color) {
    for channel in [color.srgb.r, color.srgb.g, color.srgb.b] {
        within(channel, 0.0, 1.0, "an sRGB channel");
    }
    within(color.oklch.h, 0.0, 360.0, "a hue");
}

fn loop_ok(motion: Loop) {
    let (amplitude, period) = match motion.kind {
        LoopKind::Wobble => ((4.0, 10.0), (1.8, 3.5)),
        LoopKind::Orbit => ((1.0, 3.0), (3.0, 6.0)),
        LoopKind::Pulse => ((0.02, 0.06), (1.2, 2.4)),
        LoopKind::HueDrift => ((0.25, 40.0), (4.0, 9.0)),
        LoopKind::GradientSway => ((30.0, 90.0), (6.0, 12.0)),
    };
    within(
        motion.amplitude,
        amplitude.0,
        amplitude.1,
        "a loop amplitude",
    );
    within(motion.period_s, period.0, period.1, "a loop period");
    assert!(motion.period_s >= 1.2, "no loop is faster than 1.2 s");
}

fn look_ok(look: &ButtonLook) {
    let palette = look.palette;
    for stop in palette.rest_stops.into_iter().chain(palette.hover_stops) {
        color_ok(stop);
    }
    for stop in palette.rest_stops {
        within(stop.oklch.l, 0.57, 0.89, "a rest lightness");
        within(stop.oklch.c, 0.0, 0.12, "a rest chroma");
        // The stops sit under clear glass at low alpha, and the shadow
        // carries most of the contrast; the tint must not wash white out.
        assert!(
            contrast(palette.glyph_rest, stop) >= 1.3,
            "the rest tint is too light for the white glyph: {look:?}"
        );
    }
    assert!(
        palette.glyph_rest.srgb.r > 0.999 && palette.glyph_rest.srgb.b > 0.999,
        "the rest glyph is white"
    );
    let shadow = palette.glyph_shadow;
    color_ok(shadow.color);
    assert!(
        contrast(palette.glyph_rest, shadow.color) >= 7.0,
        "the shadow sets the white glyph apart"
    );
    within(shadow.alpha, 0.2, 0.6, "the shadow alpha");
    for stop in palette.hover_stops {
        within(stop.oklch.l, 0.2, 0.95, "a hover lightness");
        within(stop.oklch.c, 0.0, 0.19, "a hover chroma");
        assert!(
            contrast(palette.glyph_hover, stop) >= 3.0,
            "hover glyph contrast: {look:?}"
        );
    }
    for sample in gradient_colors::<7>(&palette.hover_stops) {
        color_ok(sample);
        assert!(
            contrast(palette.glyph_hover, sample) >= 3.0,
            "hover gradient contrast: {look:?}"
        );
    }
    color_ok(palette.glyph_rest);
    color_ok(palette.glyph_hover);
    within(look.material.rest_tint_alpha, 0.18, 0.30, "the tint alpha");
    within(look.material.hover_scale, 1.04, 1.10, "the hover scale");
    motion_ok(look);
    glyph_ok(look);
    aurora_ok(look);
}

fn aurora_ok(look: &ButtonLook) {
    let aurora = look.aurora;
    within(aurora.turn_period_s, 24.0, 48.0, "the turn period");
    within(aurora.gather, 0.3, 0.55, "the gather share");
    within(aurora.listen_turn_period_s, 5.0, 9.0, "the listening turn");
    for blob in aurora.blobs {
        color_ok(blob.rest);
        color_ok(blob.hover);
        assert!(
            contrast(look.palette.glyph_hover, blob.hover) >= 3.0,
            "a blob hides the hover glyph: {look:?}"
        );
        within(blob.opacity, 0.6, 0.95, "a blob opacity");
        within(blob.radius, 0.6, 1.0, "a blob radius");
        within(
            blob.center.0.hypot(blob.center.1),
            0.0,
            0.7,
            "a blob distance",
        );
        let drift = blob.drift;
        within(drift.amplitude, 0.15, 0.4, "a drift amplitude");
        assert!((1..=3).contains(&drift.x_turns) && (1..=3).contains(&drift.y_turns));
        within(drift.period_s, 7.0, 14.0, "a drift period");
        within(drift.breath, 0.05, 0.15, "a breath");
        within(drift.breath_period_s, 4.0, 9.0, "a breath period");
    }
}

fn motion_ok(look: &ButtonLook) {
    let palette = look.palette;
    let animation = look.animation;
    within(
        animation.hover_in.response_s,
        0.30,
        0.55,
        "the hover-in response",
    );
    within(animation.hover_in.bounce, 0.0, 0.25, "the hover-in bounce");
    loop_ok(animation.primary);
    let drifts = [Some(animation.primary), animation.secondary]
        .into_iter()
        .flatten()
        .filter(|m| m.kind == LoopKind::HueDrift);
    for drift in drifts {
        for frame in hue_drift_frames(&palette.hover_stops, drift.amplitude) {
            for stop in gradient_colors::<7>(&frame) {
                color_ok(stop);
                assert!(
                    contrast(palette.glyph_hover, stop) >= 3.0,
                    "a hue drift frame loses the glyph: {look:?}"
                );
            }
        }
    }
    if let Some(second) = animation.secondary {
        loop_ok(second);
        assert_ne!(
            second.kind, animation.primary.kind,
            "the 2 loops differ in kind"
        );
    }
}

fn glyph_ok(look: &ButtonLook) {
    if let Some(aura) = look.glyph.aura {
        assert!(
            (3..=8).contains(&aura.symmetry),
            "aura symmetry {}",
            aura.symmetry
        );
        within(aura.n1, 6.0, 12.0, "aura n1");
        within(aura.n2, 2.0, 4.0, "aura n2");
    }
    assert!(
        [".circle", ".square", ".rectangle", ".app"]
            .iter()
            .all(|shape| !look.glyph.symbol.contains(shape)),
        "{} is an enclosed symbol",
        look.glyph.symbol
    );
    assert_eq!(
        look.glyph.filled,
        look.glyph.symbol.strip_suffix(".fill").is_some(),
        "the name follows the filled flag"
    );
}

#[test]
fn random_looks_stay_in_range() {
    let mut stream = Stream(5);
    for _ in 0..20_000 {
        let key = stream.key();
        let look = look_for(key, stream.next());
        look_ok(&look);
        assert_eq!(look, look_for(key, look.serial), "a look is deterministic");
    }
}

#[test]
fn spring_values_match_core_animation() {
    let look = look_for(Stream(6).key(), 7);
    let spring = look.animation.hover_in;
    let omega = core::f64::consts::TAU / spring.response_s;
    assert!(
        omega.mul_add(-omega, spring.stiffness).abs() < 1e-9,
        "stiffness is (2π/response)²"
    );
    assert!(
        (2.0 * (1.0 - spring.bounce))
            .mul_add(-omega, spring.damping)
            .abs()
            < 1e-9,
        "damping is 2ζ√stiffness"
    );
}

#[test]
fn fields_spread_evenly() {
    let key = Stream(7).key();
    let total = 30_000_u64;
    let looks: Vec<_> = (0..total).map(|serial| look_for(key, serial)).collect();
    let calm = looks
        .iter()
        .filter(|look| look.animation.secondary.is_none())
        .count();
    assert_eq!(calm, 10_000, "exactly 1 calm look in each block of 3");
    let near = |count: usize, expected: f64, what: &str| {
        let count = f64::from(u32::try_from(count).unwrap());
        assert!(
            (count - expected).abs() < expected * 0.15,
            "{what}: {count}, expected about {expected}"
        );
    };
    let wobbles: Vec<f64> = looks
        .iter()
        .map(|look| look.animation.primary)
        .filter(|motion| motion.kind == LoopKind::Wobble)
        .map(|motion| motion.period_s)
        .collect();
    let mut periods: Vec<f64> = wobbles.clone();
    periods.sort_by(f64::total_cmp);
    periods.dedup();
    assert_eq!(periods.len(), 8, "every wobble period level occurs");
    let per_level = f64::from(u32::try_from(wobbles.len()).unwrap()) / 8.0;
    for level in periods {
        let hits = wobbles
            .iter()
            .filter(|&&p| p.total_cmp(&level).is_eq())
            .count();
        near(hits, per_level, "a wobble period level");
    }
    for weight in [SymbolWeight::Regular, SymbolWeight::Heavy] {
        let hits = looks
            .iter()
            .filter(|look| look.glyph.weight == weight)
            .count();
        near(hits, 6_000.0, "a weight");
    }
    let seconds: Vec<Loop> = looks
        .iter()
        .filter_map(|look| look.animation.secondary)
        .collect();
    let mut second_periods: Vec<f64> = seconds
        .iter()
        .filter(|motion| motion.kind == LoopKind::Orbit)
        .map(|motion| motion.period_s)
        .collect();
    second_periods.sort_by(f64::total_cmp);
    second_periods.dedup();
    assert_eq!(
        second_periods.len(),
        8,
        "every second-loop period level occurs"
    );
}
