//! What a satellite of the button takes from its look: the colors of the
//! button at rest, its line and the tempo of its loop. A satellite draws
//! its own still mark, so it needs no figure of its own.

use button_look_contract::{ButtonLook, Srgb};

use crate::figure;

/// The share of the button's radius that the unit circle of its figure
/// fills.
pub const FIGURE_SHARE: f64 = 0.58;
/// The points of the button's figure that a snapshot draws.
pub const PLANET_POINTS: usize = 120;
/// The radius of the button's glass circle, in points, which the line's
/// shadow blur is made for.
const PLANET_RADIUS_PT: f64 = 30.0;

/// The look of a satellite of one button.
#[derive(Debug, Clone, PartialEq)]
pub struct Satellite {
    /// The 3 stops of the button's gradient at rest, in gradient order.
    pub colors: [Srgb; 3],
    /// The 3 stops of the button's lit gradient on hover: the colors of
    /// its pulse.
    pub pulse_colors: [Srgb; 3],
    /// The direction of the gradient, in degrees.
    pub angle_deg: f64,
    /// The alpha of the tint over the glass at rest.
    pub tint_alpha: f64,
    /// The line color at rest: the button's white line.
    pub line: Srgb,
    /// The soft shadow under the line: color, opacity, and blur as a share
    /// of the radius.
    pub shadow: (Srgb, f64, f64),
    /// The seconds of one cycle of the button's first loop.
    pub loop_seconds: f64,
    /// The button's own figure at rest, as the button draws it.
    pub planet: Vec<(f64, f64)>,
    /// The button's own line width, as a share of its radius.
    pub planet_line_width: f64,
    /// How far out the figure reaches, as a share of the button's radius.
    pub figure_reach: f64,
}

/// The satellite look of `look`.
#[must_use]
pub fn satellite(look: &ButtonLook) -> Satellite {
    let planet = figure::frames(&look.figure.curve, &[0.0], PLANET_POINTS)
        .pop()
        .unwrap_or_default();
    Satellite {
        colors: look.palette.rest_stops.map(|stop| stop.srgb),
        pulse_colors: look.palette.hover_stops.map(|stop| stop.srgb),
        angle_deg: look.palette.gradient_angle_deg,
        tint_alpha: look.material.rest_tint_alpha,
        line: look.palette.line_rest.srgb,
        shadow: (
            look.palette.line_shadow.color.srgb,
            look.palette.line_shadow.alpha,
            // The button's blur, in points, over its radius.
            look.palette.line_shadow.radius_pt / PLANET_RADIUS_PT,
        ),
        loop_seconds: look.animation.primary.period_s,
        planet_line_width: look.figure.line_width,
        figure_reach: FIGURE_SHARE
            * planet
                .iter()
                .fold(0.0, |far: f64, &(x, y)| far.max(x.hypot(y))),
        planet,
    }
}

#[cfg(test)]
mod tests {
    use button_look_contract::LookKey;

    use super::*;
    use crate::look_for;

    #[test]
    fn a_satellite_takes_the_colors_and_the_tempo_of_its_button() {
        for serial in 0..200 {
            let look = look_for(LookKey([7, 1, 2, 3]), serial);
            let satellite = satellite(&look);
            assert_eq!(satellite.colors[1], look.palette.rest_stops[1].srgb);
            assert!(
                (satellite.loop_seconds - look.animation.primary.period_s).abs() < 1e-9,
                "serial {serial}"
            );
            assert_eq!(satellite.planet.len(), PLANET_POINTS, "serial {serial}");
            assert!(
                satellite.figure_reach > 0.3 && satellite.figure_reach <= FIGURE_SHARE + 1e-9,
                "the figure reaches out inside the glass, serial {serial}"
            );
            assert!(
                satellite
                    .planet
                    .iter()
                    .all(|&(x, y)| x.hypot(y) <= 1.0 + 1e-9),
                "inside the circle, serial {serial}"
            );
        }
    }

    #[test]
    fn the_same_look_gives_the_same_satellite() {
        let look = look_for(LookKey([11, 5, 8, 13]), 42);
        assert_eq!(satellite(&look), satellite(&look));
        assert_ne!(
            satellite(&look).colors,
            satellite(&look_for(LookKey([11, 5, 8, 13]), 43)).colors
        );
    }
}
