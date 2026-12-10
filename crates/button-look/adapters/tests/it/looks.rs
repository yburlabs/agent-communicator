//! Test looks that cover every loop kind, every figure family and an aurora.

use button_look_adapters::appkit::LookSource;
use button_look_contract::{
    Animation, Aurora, Blob, ButtonLook, Color, Curve, Drift, Figure, Harmony, Loop, LoopKind,
    Material, Oklch, Palette, Shadow, Span, Spring, Srgb,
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
/// One curve of each family.
const CURVES: [Curve; 4] = [
    Curve::Superformula {
        lobes: 5,
        n: Span { from: 4.0, to: 0.5 },
    },
    Curve::Rose {
        petals: 5,
        loops: 2,
        depth: Span { from: 0.3, to: 0.9 },
    },
    Curve::Spirograph {
        ring: 7,
        wheel: 3,
        pen: Span { from: 0.6, to: 1.3 },
    },
    Curve::Lissajous {
        x_turns: 3,
        y_turns: 4,
        phase_deg: Span {
            from: 0.0,
            to: 90.0,
        },
    },
];

/// Picks item number `serial` of `items`, round and round.
fn pick<T: Copy>(items: &[T], serial: u64, fallback: T) -> T {
    let index = usize::try_from(serial).unwrap_or_default();
    items.iter().copied().cycle().nth(index).unwrap_or(fallback)
}

/// Builds test look number `serial`.
pub(crate) fn look(serial: u64) -> ButtonLook {
    let stops = [gray(0.3), gray(0.5), gray(0.7)];
    ButtonLook {
        serial,
        figure: Figure {
            curve: pick(&CURVES, serial, CURVES[0]),
            line_width: 0.06,
            morph_period_s: 4.0,
            comet: 0.1,
            echo_lag: 0.08,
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
            line_rest: gray(0.1),
            line_hover: gray(0.95),
            line_shadow: Shadow {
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
