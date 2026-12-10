//! Test looks that cover every loop kind, rendering, an aura and an aurora.

use button_look_adapters::appkit::LookSource;
use button_look_contract::{
    Animation, Aura, Aurora, Blob, ButtonLook, Color, Drift, Glyph, Harmony, Loop, LoopKind,
    Material, Oklch, Palette, Shadow, Spring, Srgb, SymbolEffect, SymbolRendering, SymbolScale,
    SymbolWeight,
};

/// Gives test looks in a cycle that covers every loop kind.
#[derive(Debug, Default)]
pub(crate) struct TestLooks {
    next: u64,
}

impl LookSource for TestLooks {
    fn first_look(&mut self) -> ButtonLook {
        let serial = self.next;
        self.next += 1;
        look(serial)
    }

    /// Serial 9 stands for a ledger error: it gives no look.
    fn next_look(&mut self) -> Option<ButtonLook> {
        let look = self.first_look();
        (look.serial != 9).then_some(look)
    }
}

const fn gray(level: f64) -> Color {
    Color {
        oklch: Oklch {
            l: level,
            c: 0.0,
            h: 0.0,
        },
        srgb: Srgb {
            r: level,
            g: level,
            b: level,
        },
    }
}

const fn spring() -> Spring {
    Spring {
        response_s: 0.4,
        bounce: 0.1,
        stiffness: 246.74,
        damping: 28.27,
    }
}

const KINDS: [LoopKind; 5] = [
    LoopKind::Wobble,
    LoopKind::Orbit,
    LoopKind::Pulse,
    LoopKind::HueDrift,
    LoopKind::GradientSway,
];
const RENDERINGS: [SymbolRendering; 4] = [
    SymbolRendering::Monochrome,
    SymbolRendering::Hierarchical,
    SymbolRendering::Palette,
    SymbolRendering::Multicolor,
];
const WEIGHTS: [SymbolWeight; 9] = [
    SymbolWeight::UltraLight,
    SymbolWeight::Thin,
    SymbolWeight::Light,
    SymbolWeight::Regular,
    SymbolWeight::Medium,
    SymbolWeight::Semibold,
    SymbolWeight::Bold,
    SymbolWeight::Heavy,
    SymbolWeight::Black,
];
const SCALES: [SymbolScale; 3] = [SymbolScale::Small, SymbolScale::Medium, SymbolScale::Large];
const EFFECTS: [SymbolEffect; 6] = [
    SymbolEffect::Bounce,
    SymbolEffect::Pulse,
    SymbolEffect::Wiggle,
    SymbolEffect::Breathe,
    SymbolEffect::Scale,
    SymbolEffect::VariableColor,
];

/// Picks item number `serial` of `items`, round and round.
fn pick<T: Copy>(items: &[T], serial: u64, fallback: T) -> T {
    let index = usize::try_from(serial).unwrap_or_default();
    items.iter().copied().cycle().nth(index).unwrap_or(fallback)
}

/// Builds test look number `serial`. Serial 7 names a symbol that does not
/// exist, so the shell must fall back to `sparkles`.
pub(crate) fn look(serial: u64) -> ButtonLook {
    let stops = [gray(0.3), gray(0.5), gray(0.7)];
    ButtonLook {
        serial,
        glyph: Glyph {
            symbol: if serial == 7 {
                "no.such.symbol"
            } else {
                pick(&["star.fill", "bolt", "leaf.fill"], serial, "star.fill")
            },
            filled: true,
            weight: pick(&WEIGHTS, serial, SymbolWeight::Regular),
            rendering: pick(&RENDERINGS, serial, SymbolRendering::Monochrome),
            scale: pick(&SCALES, serial, SymbolScale::Large),
            aura: serial.is_multiple_of(2).then_some(Aura {
                symmetry: 5,
                n1: 4.0,
                n2: 4.0,
                opacity: 0.2,
            }),
        },
        palette: Palette {
            harmony: pick(
                &[Harmony::Tonal, Harmony::Analogous, Harmony::Wide],
                serial,
                Harmony::Tonal,
            ),
            rest_stops: stops,
            hover_stops: stops,
            gradient_angle_deg: 30.0,
            glyph_rest: gray(0.1),
            glyph_hover: gray(0.95),
            glyph_shadow: Shadow {
                color: gray(0.1),
                alpha: 0.35,
                radius_pt: 2.0,
                offset_y_pt: -1.0,
            },
        },
        material: Material {
            rest_tint_alpha: 0.24,
            hover_opacity: 1.0,
            hover_scale: 1.08,
        },
        animation: Animation {
            hover_in: spring(),
            hover_out: spring(),
            symbol_effect: pick(&EFFECTS, serial, SymbolEffect::Bounce),
            primary: Loop {
                kind: pick(&KINDS, serial, LoopKind::Wobble),
                amplitude: 4.0,
                period_s: 2.0,
            },
            secondary: Some(Loop {
                kind: pick(&KINDS, serial + 1, LoopKind::Wobble),
                amplitude: 4.0,
                period_s: 3.0,
            }),
        },
        aurora: aurora(serial),
    }
}

/// A test aurora whose blobs sit in other places for each serial.
fn aurora(serial: u64) -> Aurora {
    let turn = f64::from(u32::try_from(serial % 4).unwrap_or_default()) * 30.0;
    let blobs = [0_u8, 1, 2, 3].map(|index| {
        let angle = f64::from(index).mul_add(90.0, turn).to_radians();
        Blob {
            rest: gray(0.6),
            hover: gray(0.4),
            opacity: 0.8,
            radius: 0.8,
            center: (0.5 * angle.cos(), 0.5 * angle.sin()),
            drift: Drift {
                amplitude: 0.3,
                x_turns: 1,
                y_turns: 2,
                phase_deg: 90.0,
                period_s: 9.0,
                breath: 0.1,
                breath_period_s: 5.0,
            },
        }
    });
    Aurora {
        blobs,
        turn_period_s: 30.0,
        clockwise: serial.is_multiple_of(2),
        gather: 0.4,
        listen_turn_period_s: 6.0,
    }
}
