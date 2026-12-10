//! Pure math that turns `ButtonLook` values into drawing values, with no
//! `AppKit` calls.

use core::f64::consts::TAU;

use button_look_contract::{Aura, Drift};

/// The point size of the symbol. The contract scales it with `SymbolScale`.
pub(crate) const SYMBOL_POINT_SIZE: f64 = 24.0;

/// Gives the superformula radius of `aura` at `angle`, with `a = b = 1` and
/// `n3 = n2`.
pub(crate) fn aura_radius(aura: Aura, angle: f64) -> f64 {
    let quarter = f64::from(aura.symmetry) * angle / 4.0;
    let sum = quarter.cos().abs().powf(aura.n2) + quarter.sin().abs().powf(aura.n2);
    if sum <= f64::EPSILON {
        1.0
    } else {
        sum.powf(-1.0 / aura.n1)
    }
}

/// Gives `steps + 1` points of the aura outline around `center`, scaled so
/// that the widest point is at `reach`.
pub(crate) fn aura_outline(
    aura: Aura,
    center: (f64, f64),
    reach: f64,
    steps: u32,
) -> Vec<(f64, f64)> {
    let angles = (0..=steps).map(|step| TAU * f64::from(step) / f64::from(steps.max(1)));
    let radii: Vec<f64> = angles
        .clone()
        .map(|angle| aura_radius(aura, angle))
        .collect();
    let widest = radii.iter().copied().fold(f64::EPSILON, f64::max);
    angles
        .zip(radii)
        .map(|(angle, radius)| {
            let length = reach * radius / widest;
            (
                length.mul_add(angle.cos(), center.0),
                length.mul_add(angle.sin(), center.1),
            )
        })
        .collect()
}

/// Gives the gradient start and end points, in unit coordinates, for a
/// direction of `degrees`.
pub(crate) fn gradient_points(degrees: f64) -> ((f64, f64), (f64, f64)) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    (
        (0.5f64.mul_add(-cos, 0.5), 0.5f64.mul_add(-sin, 0.5)),
        (0.5f64.mul_add(cos, 0.5), 0.5f64.mul_add(sin, 0.5)),
    )
}

/// Gives `steps + 1` offsets of one drift period, as shares of the circle
/// radius. The first and the last offset are 0.
pub(crate) fn drift_offsets(drift: Drift, steps: u32) -> Vec<(f64, f64)> {
    let phase = drift.phase_deg.to_radians();
    (0..=steps)
        .map(|step| {
            let t = TAU * f64::from(step) / f64::from(steps.max(1));
            let x = f64::from(drift.x_turns).mul_add(t, phase).sin() - phase.sin();
            let y = (f64::from(drift.y_turns) * t).sin();
            (drift.amplitude * x, drift.amplitude * y)
        })
        .collect()
}

/// Gives `steps + 1` scales of one breath: from 1 up to `1 + breath`, down
/// to `1 - breath` and back to 1.
pub(crate) fn breath_scales(breath: f64, steps: u32) -> Vec<f64> {
    (0..=steps)
        .map(|step| {
            let t = TAU * f64::from(step) / f64::from(steps.max(1));
            breath.mul_add(t.sin(), 1.0)
        })
        .collect()
}

/// How the aurora moves in one mode, relative to the hover drift.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AuroraMotion {
    /// The share of the drift amplitude that the blobs move.
    pub(crate) reach: f64,
    /// The factor on every period: above 1 is slower.
    pub(crate) pace: f64,
    /// The factor on the breath period, or `None` for no breath.
    pub(crate) breath_pace: Option<f64>,
}

impl AuroraMotion {
    /// The motion of idle, hover or listening. Idle is slow and small, so
    /// it does not pull the eye. Listening is quick and tight, so it reads
    /// as attention.
    pub(crate) const fn of(idle: bool, listening: bool) -> Self {
        if listening {
            Self {
                reach: 0.7,
                pace: 0.45,
                breath_pace: Some(0.4),
            }
        } else if idle {
            Self {
                reach: 0.5,
                pace: 2.5,
                breath_pace: None,
            }
        } else {
            Self {
                reach: 1.0,
                pace: 1.0,
                breath_pace: Some(1.0),
            }
        }
    }
}

/// The scale of the aurora for a sound level, 0 to 1. The power below 1
/// lifts quiet speech, so the field answers a normal voice.
pub(crate) fn swell_scale(level: f64) -> f64 {
    let level = if level.is_finite() {
        level.clamp(0.0, 1.0)
    } else {
        0.0
    };
    0.3f64.mul_add(level.powf(0.6), 1.0)
}

/// The particle burst of one click: a count, a life in seconds and a reach
/// in points. The serial varies it, so bursts differ from click to click.
pub(crate) fn burst_shape(serial: u64) -> (u32, f64, f64) {
    let step = u32::try_from(serial % 21).unwrap_or_default();
    let life = 0.1_f64.mul_add(f64::from(step % 3), 0.4);
    (20 + step, life, 34.0)
}

#[cfg(test)]
mod tests {
    use button_look_contract::{Aura, Drift};

    use super::{
        AuroraMotion, aura_outline, aura_radius, breath_scales, burst_shape, drift_offsets,
        gradient_points, swell_scale,
    };

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn a_round_aura_is_a_circle() {
        let aura = Aura {
            symmetry: 4,
            n1: 2.0,
            n2: 2.0,
            opacity: 0.2,
        };
        assert!(
            close(aura_radius(aura, 0.0), 1.0),
            "n1 = n2 = 2 gives a circle"
        );
        assert!(
            close(aura_radius(aura, 1.0), 1.0),
            "n1 = n2 = 2 gives a circle"
        );
        let outline = aura_outline(aura, (30.0, 30.0), 10.0, 4);
        assert_eq!(outline.len(), 5, "steps + 1 points close the shape");
        assert!(
            outline
                .iter()
                .all(|(x, y)| close((x - 30.0).hypot(y - 30.0), 10.0)),
            "every point is at the reach"
        );
    }

    #[test]
    fn gradient_points_follow_the_angle() {
        let ((sx, sy), (ex, ey)) = gradient_points(0.0);
        assert!(
            close(sx, 0.0) && close(sy, 0.5) && close(ex, 1.0) && close(ey, 0.5),
            "0 degrees runs left to right"
        );
    }

    #[test]
    fn bursts_stay_in_range() {
        for serial in 0..100 {
            let (count, life, reach) = burst_shape(serial);
            assert!((20..=40).contains(&count), "20 to 40 particles");
            assert!((0.4..=0.6 + 1e-9).contains(&life), "0.4 to 0.6 seconds");
            assert!(reach > 0.0, "the particles fly out");
        }
    }

    #[test]
    fn a_drift_leaves_and_comes_back_to_rest() {
        let drift = Drift {
            amplitude: 0.3,
            x_turns: 2,
            y_turns: 3,
            phase_deg: 50.0,
            period_s: 9.0,
            breath: 0.1,
            breath_period_s: 5.0,
        };
        let offsets = drift_offsets(drift, 48);
        assert_eq!(offsets.len(), 49, "steps + 1 points close the path");
        for (x, y) in [offsets[0], offsets[48]] {
            assert!(
                close(x, 0.0) && close(y, 0.0),
                "the path starts and ends at rest"
            );
        }
        assert!(
            offsets
                .iter()
                .all(|(x, y)| x.abs() <= 0.6 + 1e-9 && y.abs() <= 0.3 + 1e-9),
            "the path stays within twice the amplitude"
        );
        let scales = breath_scales(0.1, 24);
        assert!(
            close(scales[0], 1.0) && close(scales[24], 1.0),
            "a breath starts and ends at 1"
        );
        assert!(
            scales.iter().all(|s| (0.9 - 1e-9..=1.1 + 1e-9).contains(s)),
            "a breath stays within 1 ± breath"
        );
    }

    #[test]
    fn the_swell_follows_the_level() {
        assert!(close(swell_scale(0.0), 1.0), "silence keeps the size");
        assert!(
            close(swell_scale(1.0), 1.3),
            "the loudest level grows by 30 %"
        );
        assert!(close(swell_scale(7.0), 1.3), "a level above 1 counts as 1");
        assert!(
            close(swell_scale(f64::NAN), 1.0),
            "a broken level counts as silence"
        );
        assert!(
            swell_scale(0.2) > swell_scale(0.1),
            "a louder voice swells more"
        );
    }

    #[test]
    fn idle_is_calm_and_listening_is_quick() {
        let idle = AuroraMotion::of(true, false);
        let hover = AuroraMotion::of(false, false);
        let listening = AuroraMotion::of(false, true);
        assert!(
            idle.pace > hover.pace && hover.pace > listening.pace,
            "pace"
        );
        assert!(idle.reach < hover.reach, "idle moves less");
        assert!(idle.breath_pace.is_none(), "idle does not breathe");
    }
}
