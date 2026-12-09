//! A temporary look source: 3 hand-made looks in a cycle. It stands in for
//! the button-look generator and its ledger until they land.

use button_look_adapters::appkit::LookSource;
use button_look_contract::{
    Animation, Aura, ButtonLook, Color, Glyph, Harmony, Loop, LoopKind, Material, Oklch, Palette,
    Spring, Srgb, SymbolEffect, SymbolRendering, SymbolScale, SymbolWeight,
};

/// Gives the 3 fixed looks in turn, with a new serial each time.
#[derive(Debug, Default)]
pub struct FixedLooks {
    next: u64,
}

impl LookSource for FixedLooks {
    fn next_look(&mut self) -> ButtonLook {
        let serial = self.next;
        self.next += 1;
        fixed_look(serial)
    }
}

/// A color from its `OKLCH` and sRGB values.
const fn color(l: f64, c: f64, h: f64, srgb: [f64; 3]) -> Color {
    Color {
        oklch: Oklch { l, c, h },
        srgb: Srgb {
            r: srgb[0],
            g: srgb[1],
            b: srgb[2],
        },
    }
}

/// A spring with its Core Animation values for a mass of 1.
fn spring(response_s: f64, bounce: f64) -> Spring {
    let stiffness = (core::f64::consts::TAU / response_s).powi(2);
    Spring {
        response_s,
        bounce,
        stiffness,
        damping: 2.0 * (1.0 - bounce) * stiffness.sqrt(),
    }
}

/// The parts that differ between the 3 fixed looks.
struct Variant {
    symbol: &'static str,
    filled: bool,
    effect: SymbolEffect,
    primary: Loop,
    secondary: Option<Loop>,
    hover: [Color; 3],
}

/// Gives the parts of fixed look number `serial % 3`.
const fn variant(serial: u64) -> Variant {
    let (symbol, filled, effect, primary, secondary, hover) = match serial % 3 {
        0 => (
            "sparkles",
            false,
            SymbolEffect::Bounce,
            Loop {
                kind: LoopKind::HueDrift,
                amplitude: 30.0,
                period_s: 6.0,
            },
            Some(Loop {
                kind: LoopKind::Wobble,
                amplitude: 6.0,
                period_s: 2.4,
            }),
            [
                color(0.62, 0.17, 285.0, [0.45, 0.42, 0.96]),
                color(0.66, 0.15, 320.0, [0.71, 0.43, 0.86]),
                color(0.64, 0.13, 250.0, [0.36, 0.55, 0.92]),
            ],
        ),
        1 => (
            "leaf.fill",
            true,
            SymbolEffect::Breathe,
            Loop {
                kind: LoopKind::GradientSway,
                amplitude: 60.0,
                period_s: 8.0,
            },
            Some(Loop {
                kind: LoopKind::Pulse,
                amplitude: 0.04,
                period_s: 1.8,
            }),
            [
                color(0.66, 0.15, 150.0, [0.3, 0.66, 0.42]),
                color(0.7, 0.14, 120.0, [0.52, 0.7, 0.3]),
                color(0.64, 0.12, 190.0, [0.15, 0.64, 0.62]),
            ],
        ),
        _ => (
            "heart.fill",
            true,
            SymbolEffect::Wiggle,
            Loop {
                kind: LoopKind::Orbit,
                amplitude: 2.0,
                period_s: 3.0,
            },
            None,
            [
                color(0.64, 0.18, 15.0, [0.9, 0.36, 0.42]),
                color(0.7, 0.15, 50.0, [0.93, 0.5, 0.33]),
                color(0.62, 0.16, 350.0, [0.85, 0.33, 0.55]),
            ],
        ),
    };
    Variant {
        symbol,
        filled,
        effect,
        primary,
        secondary,
        hover,
    }
}

/// Builds fixed look number `serial % 3`.
fn fixed_look(serial: u64) -> ButtonLook {
    let white = color(0.98, 0.0, 0.0, [0.97, 0.97, 0.97]);
    let ink = color(0.22, 0.04, 280.0, [0.13, 0.12, 0.2]);
    let Variant {
        symbol,
        filled,
        effect,
        primary,
        secondary,
        hover,
    } = variant(serial);
    let rest = hover.map(|stop| Color {
        oklch: Oklch {
            l: stop.oklch.l + 0.15,
            c: stop.oklch.c * 0.6,
            h: stop.oklch.h,
        },
        srgb: lighter(stop.srgb),
    });
    ButtonLook {
        serial,
        glyph: Glyph {
            symbol,
            filled,
            weight: SymbolWeight::Semibold,
            rendering: SymbolRendering::Monochrome,
            scale: SymbolScale::Large,
            aura: serial.is_multiple_of(3).then_some(Aura {
                symmetry: 5,
                n1: 4.0,
                n2: 4.0,
                opacity: 0.2,
            }),
        },
        palette: Palette {
            harmony: Harmony::Analogous,
            rest_stops: rest,
            hover_stops: hover,
            gradient_angle_deg: 45.0,
            glyph_rest: ink,
            glyph_hover: white,
        },
        material: Material {
            rest_tint_alpha: 0.24,
            hover_opacity: 1.0,
            hover_scale: 1.08,
        },
        animation: Animation {
            hover_in: spring(0.4, 0.2),
            hover_out: spring(0.4, 0.0),
            symbol_effect: effect,
            primary,
            secondary,
        },
    }
}

/// Lightens an sRGB color toward white, for the rest tint.
fn lighter(color: Srgb) -> Srgb {
    let lift = |channel: f64| 0.4f64.mul_add(1.0 - channel, channel);
    Srgb {
        r: lift(color.r),
        g: lift(color.g),
        b: lift(color.b),
    }
}

#[cfg(test)]
mod tests {
    use button_look_adapters::appkit::LookSource;

    use super::FixedLooks;

    #[test]
    fn looks_cycle_with_new_serials() {
        let mut looks = FixedLooks::default();
        let serials: Vec<u64> = (0..4).map(|_| looks.next_look().serial).collect();
        assert_eq!(serials, [0, 1, 2, 3], "each look has the next serial");
        let symbols: Vec<&str> = (0..3).map(|_| looks.next_look().glyph.symbol).collect();
        assert_eq!(
            symbols,
            ["leaf.fill", "heart.fill", "sparkles"],
            "the 3 looks repeat in order"
        );
    }

    #[test]
    fn springs_match_the_contract_formula() {
        let look = FixedLooks::default().next_look();
        let spring = look.animation.hover_out;
        assert!(
            2.0f64
                .mul_add(-spring.stiffness.sqrt(), spring.damping)
                .abs()
                < 1e-9,
            "bounce 0 is critical damping"
        );
    }
}
