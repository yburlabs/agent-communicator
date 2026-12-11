//! The satellite: a small orb that circles the button while the pointer is
//! on it, and parks on the side with more free screen space.
//!
//! Angles are in radians, counterclockwise from the right, in screen points
//! with the origin at the bottom left, as `AppKit` does.

use core::f64::consts::{FRAC_PI_4, TAU};

use crate::place::Rect;

/// The free way between the button's glass and the orb, as a share of the
/// button's side: a pulse needs room to fly so the eye can follow it.
const GAP_SHARE: f64 = 1.0;
/// The smallest orb side, so the count stays readable.
const MIN_ORB: f64 = 20.0;
/// The seconds of one full circle: slow, so it never pulls the eye.
pub const ORBIT_SECONDS: f64 = 14.0;

/// The path of the orb around one button.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    /// The center of the button and of the path.
    pub center_x: f64,
    /// The center of the button and of the path.
    pub center_y: f64,
    /// The distance from the center to the orb's center.
    pub radius: f64,
    /// The side of the orb: about a third of the button.
    pub orb: f64,
}

impl Orbit {
    /// The path around `button`. The orb stays one button side away from
    /// the button's glass circle, so it never covers the button and a pulse
    /// flies free between them.
    #[must_use]
    pub fn around(button: Rect) -> Self {
        let side = button.width.min(button.height);
        let orb = (side / 3.0).round().max(MIN_ORB);
        Self {
            center_x: button.x + button.width / 2.0,
            center_y: button.y + button.height / 2.0,
            radius: GAP_SHARE.mul_add(side, side / 2.0) + orb / 2.0,
            orb,
        }
    }

    /// The square that holds the whole path: the frame of the satellite's
    /// window.
    #[must_use]
    pub fn bounds(&self) -> Rect {
        let half = self.radius + self.orb / 2.0;
        Rect::new(
            self.center_x - half,
            self.center_y - half,
            half * 2.0,
            half * 2.0,
        )
    }

    /// The frame of the orb at `angle`.
    #[must_use]
    pub fn orb_at(&self, angle: f64) -> Rect {
        let (sin, cos) = angle.sin_cos();
        let x = self.radius.mul_add(cos, self.center_x);
        let y = self.radius.mul_add(sin, self.center_y);
        Rect::new(x - self.orb / 2.0, y - self.orb / 2.0, self.orb, self.orb)
    }

    /// The angle of the point `(x, y)` around the center, from 0 to 2π.
    #[must_use]
    pub fn angle_of(&self, x: f64, y: f64) -> f64 {
        (y - self.center_y).atan2(x - self.center_x).rem_euclid(TAU)
    }

    /// The angle where the orb parks: toward the larger free space of
    /// `visible`, on a diagonal, so it sits beside the button and not over
    /// the Dock or the menu bar.
    #[must_use]
    pub fn park_angle(&self, visible: Rect) -> f64 {
        let right = visible.x + visible.width - self.center_x;
        let left = self.center_x - visible.x;
        let above = visible.y + visible.height - self.center_y;
        let below = self.center_y - visible.y;
        let eighths = match (right >= left, above >= below) {
            (true, true) => 1.0,
            (false, true) => 3.0,
            (false, false) => 5.0,
            (true, false) => 7.0,
        };
        eighths * FRAC_PI_4
    }
}

/// Tells if the point `(x, y)` is on `orb`, with `slop` points around it, so
/// a small orb is still easy to hit.
#[must_use]
pub fn on_orb(orb: Rect, x: f64, y: f64, slop: f64) -> bool {
    let radius = orb.width / 2.0 + slop;
    let center_x = orb.x + orb.width / 2.0;
    let center_y = orb.y + orb.height / 2.0;
    (x - center_x).hypot(y - center_y) <= radius
}

/// The count inside the orb: the number of today's notes, at most «99+».
#[must_use]
pub fn badge(today: usize) -> String {
    if today > 99 {
        "99+".to_owned()
    } else {
        today.to_string()
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::{FRAC_PI_4, PI};

    use super::{Orbit, badge, on_orb};
    use crate::place::Rect;

    const SCREEN: Rect = Rect::new(0.0, 0.0, 1440.0, 900.0);

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn the_orb_is_a_third_of_the_button_and_a_button_away() {
        let orbit = Orbit::around(Rect::new(100.0, 100.0, 64.0, 64.0));
        assert!(near(orbit.orb, 21.0));
        let corner = 32.0 * 2.0_f64.sqrt();
        assert!(
            orbit.radius - orbit.orb / 2.0 > corner,
            "it clears the corners"
        );
        assert!(
            near(orbit.radius - orbit.orb / 2.0 - 32.0, 64.0),
            "a button's side of free way from the glass"
        );
        assert!(near(
            Orbit::around(Rect::new(0.0, 0.0, 30.0, 30.0)).orb,
            20.0
        ));
    }

    #[test]
    fn the_bounds_hold_the_whole_path() {
        let orbit = Orbit::around(Rect::new(100.0, 100.0, 64.0, 64.0));
        let bounds = orbit.bounds();
        for step in 0..8 {
            let orb = orbit.orb_at(f64::from(step) * FRAC_PI_4);
            assert!(orb.x >= bounds.x - 1e-9 && orb.y >= bounds.y - 1e-9);
            assert!(orb.x + orb.width <= bounds.x + bounds.width + 1e-9);
            assert!(orb.y + orb.height <= bounds.y + bounds.height + 1e-9);
        }
    }

    #[test]
    fn the_orb_parks_toward_the_free_space() {
        let right_edge = Orbit::around(Rect::new(1360.0, 300.0, 64.0, 64.0));
        assert!(near(right_edge.park_angle(SCREEN), 3.0 * FRAC_PI_4));
        let left_low = Orbit::around(Rect::new(20.0, 20.0, 64.0, 64.0));
        assert!(near(left_low.park_angle(SCREEN), FRAC_PI_4));
        let left_high = Orbit::around(Rect::new(20.0, 800.0, 64.0, 64.0));
        assert!(near(left_high.park_angle(SCREEN), 7.0 * FRAC_PI_4));
        let right_high = Orbit::around(Rect::new(1360.0, 800.0, 64.0, 64.0));
        assert!(near(right_high.park_angle(SCREEN), 5.0 * FRAC_PI_4));
    }

    #[test]
    fn angle_of_inverts_orb_at() {
        let orbit = Orbit::around(Rect::new(100.0, 100.0, 64.0, 64.0));
        let orb = orbit.orb_at(PI / 3.0);
        let angle = orbit.angle_of(orb.x + orb.width / 2.0, orb.y + orb.height / 2.0);
        assert!(near(angle, PI / 3.0));
    }

    #[test]
    fn a_hit_counts_with_slop() {
        let orb = Rect::new(0.0, 0.0, 20.0, 20.0);
        assert!(on_orb(orb, 10.0, 10.0, 0.0));
        assert!(!on_orb(orb, 10.0, 33.0, 0.0));
        assert!(on_orb(orb, 10.0, 23.0, 4.0));
    }

    #[test]
    fn the_badge_caps_at_99() {
        assert_eq!(badge(0), "0");
        assert_eq!(badge(7), "7");
        assert_eq!(badge(120), "99+");
    }
}
