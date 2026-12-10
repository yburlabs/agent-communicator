//! Every look stays in the ranges that the contract states.

use crate::support::Stream;
use button_look::{figure_frames, gradient_colors, hue_drift_frames, look_for};
use button_look_contract::{ButtonLook, Color, Curve, Loop, LoopKind};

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
            contrast(palette.line_rest, stop) >= 1.3,
            "the rest tint is too light for the white line: {look:?}"
        );
    }
    assert!(
        palette.line_rest.srgb.r > 0.999 && palette.line_rest.srgb.b > 0.999,
        "the rest line is white"
    );
    let shadow = palette.line_shadow;
    color_ok(shadow.color);
    assert!(
        contrast(palette.line_rest, shadow.color) >= 7.0,
        "the shadow sets the white line apart"
    );
    within(shadow.alpha, 0.2, 0.6, "the shadow alpha");
    for stop in palette.hover_stops {
        within(stop.oklch.l, 0.2, 0.95, "a hover lightness");
        within(stop.oklch.c, 0.0, 0.19, "a hover chroma");
        assert!(
            contrast(palette.line_hover, stop) >= 3.0,
            "hover line contrast: {look:?}"
        );
    }
    for sample in gradient_colors::<7>(&palette.hover_stops) {
        color_ok(sample);
        assert!(
            contrast(palette.line_hover, sample) >= 3.0,
            "hover gradient contrast: {look:?}"
        );
    }
    color_ok(palette.line_rest);
    color_ok(palette.line_hover);
    within(look.material.rest_tint_alpha, 0.18, 0.30, "the tint alpha");
    within(look.material.hover_scale, 1.04, 1.10, "the hover scale");
    motion_ok(look);
    figure_ok(look);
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
            contrast(look.palette.line_hover, blob.hover) >= 3.0,
            "a blob hides the hover line: {look:?}"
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
                    contrast(palette.line_hover, stop) >= 3.0,
                    "a hue drift frame loses the line: {look:?}"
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

/// Tells if 2 small whole numbers share no factor.
const fn coprime(a: u8, b: u8) -> bool {
    let (mut a, mut b) = (a, b);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a == 1
}

fn figure_ok(look: &ButtonLook) {
    let figure = look.figure;
    within(figure.line_width, 0.05, 0.08, "the line width");
    within(figure.morph_period_s, 3.0, 7.0, "the morph period");
    within(figure.comet, 0.06, 0.15, "the comet");
    within(figure.echo_lag, 0.04, 0.12, "the echo lag");
    match figure.curve {
        Curve::Superformula { lobes, n } => {
            assert!((3..=10).contains(&lobes), "{lobes} lobes");
            within(n.from, 2.5, 6.0, "the rest n");
            within(n.to, 0.35, 0.9, "the far n");
        }
        Curve::Rose {
            petals,
            loops,
            depth,
        } => {
            assert!((3..=8).contains(&petals) && (1..=3).contains(&loops));
            assert!(coprime(petals, loops), "{petals}/{loops} is not reduced");
            within(depth.from, 0.15, 0.5, "the rest depth");
            within(depth.to, 0.7, 1.0, "the far depth");
        }
        Curve::Spirograph { ring, wheel, pen } => {
            assert!((5..=9).contains(&ring) && (2..=5).contains(&wheel));
            assert!(coprime(ring, wheel), "{ring}/{wheel} is not reduced");
            within(pen.from, 0.3, 0.9, "the rest pen");
            within(pen.to, 1.0, 1.6, "the far pen");
        }
        Curve::Lissajous {
            x_turns,
            y_turns,
            phase_deg,
        } => {
            assert!((1..=5).contains(&x_turns) && (2..=6).contains(&y_turns));
            assert!(coprime(x_turns, y_turns), "{x_turns}:{y_turns}");
            within(phase_deg.from, 0.0, 78.75, "the rest phase");
            within(
                phase_deg.to - phase_deg.from,
                45.0,
                180.0,
                "the phase sweep",
            );
        }
    }
}

/// The points of every figure fit the circle and fill it, at
/// each step of the morph.
#[test]
fn figures_fit_the_circle() {
    let mut stream = Stream(8);
    for _ in 0..400 {
        let look = look_for(stream.key(), stream.next());
        let curve = look.figure.curve;
        let mut widest: f64 = 0.0;
        let morphs = [0.0, 0.25, 0.5, 0.75, 1.0];
        let frames = figure_frames(&curve, &morphs, 300);
        assert_eq!(frames.len(), 5, "one frame for each morph");
        for points in frames {
            assert_eq!(points.len(), 300, "one point for each step");
            for (x, y) in points {
                assert!(x.is_finite() && y.is_finite(), "{curve:?}");
                assert!(x.hypot(y) <= 1.0, "{curve:?} leaves the circle");
                widest = widest.max(x.hypot(y));
            }
        }
        assert!(widest > 0.96, "{curve:?} is too small: {widest}");
    }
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
    for name in ["superformula", "rose", "spirograph", "lissajous"] {
        let hits = looks
            .iter()
            .filter(|look| look.figure.curve.name() == name)
            .count();
        near(hits, 7_500.0, name);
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
