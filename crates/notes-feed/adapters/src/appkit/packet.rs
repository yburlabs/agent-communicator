//! The packet of a pulse: a glowing dot that peels off the button's
//! figure, runs out through the glass, flashes on its edge and flies free
//! to the satellite with a short fading tail.
//!
//! Only the dots show, never a path. Each part is a shape layer whose path
//! is a small circle and whose fill holds the opacity, so a snapshot draws
//! any frame as still values. A motion is keyframes of those paths and
//! fills, from the curves of `notes_feed` core.

use objc2::Message as _;
use objc2::rc::Retained;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGColor, CGMutablePath};
use objc2_foundation::{NSRect, NSString, ns_string};
use objc2_quartz_core::{CAAnimation, CALayer, CAShapeLayer};

use notes_feed::{Emit, MARK_SHARE, TAIL_DOTS, edge_flash, hue_shift, packet, samples, tail};

use super::draw::{
    Rgb, cg, color_object, disc_path, fill_layer, keyframes, line_layer, middle, mix, path_object,
    quietly,
};

/// The keyframes of a packet's motion.
const STEPS: usize = 60;
/// How far the halo reaches around the packet: inside the glass it is the
/// glow of the figure, outside a soft light around the packet.
const HALO_INSIDE: f64 = 2.4;
const HALO_OUTSIDE: f64 = 1.9;
/// The widest edge flash, in points, for a throb of strength 1.
const FLASH_RADIUS: f64 = 14.0;
/// The line of the edge flash, in points.
const FLASH_WIDTH: f64 = 2.0;
/// How white the core of the packet is.
const CORE_WHITE: f64 = 0.7;

/// The way of a packet, in the arm's space: out of the figure to the edge
/// of the glass in a straight line, then on a soft arc to the edge of the
/// satellite's mark.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Flight {
    start: (f64, f64),
    cross: (f64, f64),
    arc: [(f64, f64); 3],
}

impl Flight {
    /// The way from the figure of the button at `button`, which reaches
    /// `reach` of its radius, to the orb at `orb`.
    pub(crate) fn new(button: NSRect, orb: NSRect, reach: f64) -> Self {
        let (bx, by) = middle(button);
        let (ox, oy) = middle(orb);
        let (dx, dy) = (ox - bx, oy - by);
        let length = dx.hypot(dy).max(1.0);
        let (ux, uy) = (dx / length, dy / length);
        let radius = button.size.width / 2.0;
        let along = |distance: f64| (ux.mul_add(distance, bx), uy.mul_add(distance, by));
        let start = along(reach.clamp(0.2, 0.95) * radius);
        let cross = along(radius);
        let end = along(MARK_SHARE.mul_add(-orb.size.width / 2.0, length));
        // A soft arc, as a thrown thing flies.
        let bend = 0.3 * (length - radius).max(0.0);
        let control = (
            uy.mul_add(-bend, f64::midpoint(cross.0, end.0)),
            ux.mul_add(bend, f64::midpoint(cross.1, end.1)),
        );
        Self {
            start,
            cross,
            arc: [cross, control, end],
        }
    }

    /// The point at `reach`: 0 the figure's edge, 1 the glass edge, 2 the
    /// edge of the mark.
    fn at(&self, reach: f64) -> (f64, f64) {
        if reach <= 1.0 {
            let share = reach.clamp(0.0, 1.0);
            let part = |a: f64, b: f64| (b - a).mul_add(share, a);
            return (
                part(self.start.0, self.cross.0),
                part(self.start.1, self.cross.1),
            );
        }
        let t = (reach - 1.0).min(1.0);
        let u = 1.0 - t;
        let [(ax, ay), (bx, by), (cx, cy)] = self.arc;
        (
            (t * t).mul_add(cx, (2.0 * u * t).mul_add(bx, u * u * ax)),
            (t * t).mul_add(cy, (2.0 * u * t).mul_add(by, u * u * ay)),
        )
    }
}

/// The colors of a packet: the button's color as it leaves, the
/// satellite's as it lands, or one color all the way, as a note's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hues {
    pub(crate) from: Rgb,
    pub(crate) to: Rgb,
}

impl Hues {
    fn at(self, reach: f64) -> Rgb {
        mix(self.from, self.to, hue_shift(reach))
    }
}

/// A circle and its color.
type Part = (CFRetained<CGMutablePath>, Retained<CGColor>);

/// One frame of a packet: the path and the color of each part.
struct Frame {
    /// The halo, the head and each dot of the tail: a circle and a fill.
    dots: Vec<Part>,
    /// The flash on the glass edge: a circle and a line color.
    flash: Part,
}

/// The frame of `emit` at progress `p` on `flight`.
fn frame(flight: &Flight, emit: Emit, hues: Hues, p: f64) -> Frame {
    let bright = emit.brightness();
    let radius = emit.size_pt() / 2.0;
    let head = packet(p);
    let color = hues.at(head.reach);
    let halo = if head.reach < 1.0 {
        HALO_INSIDE
    } else {
        HALO_OUTSIDE
    };
    let at = flight.at(head.reach);
    let mut dots = vec![
        (
            disc_path(at, radius * head.size * halo),
            cg(color, 0.55 * head.alpha * bright),
        ),
        (
            disc_path(at, radius * head.size),
            cg(mix(color, (1.0, 1.0, 1.0), CORE_WHITE), head.alpha * bright),
        ),
    ];
    dots.extend((0..TAIL_DOTS).map(|index| {
        let dot = tail(p, index);
        (
            disc_path(flight.at(dot.reach), radius * dot.size),
            cg(hues.at(dot.reach), dot.alpha * bright),
        )
    }));
    let (grow, alpha) = edge_flash(p);
    let widest = FLASH_RADIUS * 0.5f64.mul_add(emit.throb(), 0.5);
    Frame {
        dots,
        flash: (
            disc_path(flight.cross, grow * widest),
            cg(mix(color, (1.0, 1.0, 1.0), 0.5), alpha),
        ),
    }
}

/// The layers of one packet: the halo, the head, the tail and the flash.
#[derive(Debug)]
pub(crate) struct Packets {
    holder: Retained<CALayer>,
    /// The halo, the head, then each dot of the tail.
    dots: Vec<Retained<CAShapeLayer>>,
    flash: Retained<CAShapeLayer>,
}

impl Packets {
    /// Builds the layers, empty, in a holder of `bounds`.
    pub(crate) fn new(bounds: NSRect) -> Self {
        let holder = CALayer::new();
        let flash = line_layer(FLASH_WIDTH);
        let dots: Vec<_> = (0..TAIL_DOTS + 2).map(|_| fill_layer()).collect();
        holder.addSublayer(&flash);
        // The tail under the halo, the head on top.
        for dot in dots.iter().skip(2).rev().chain(dots.iter().take(2)) {
            holder.addSublayer(dot);
        }
        let packets = Self {
            holder,
            dots,
            flash,
        };
        packets.set_bounds(bounds);
        packets
    }

    /// The layer that holds every part.
    pub(crate) fn holder(&self) -> &CALayer {
        &self.holder
    }

    /// Sizes every part to `bounds`.
    pub(crate) fn set_bounds(&self, bounds: NSRect) {
        quietly(|| {
            self.holder.setFrame(bounds);
            for layer in self.dots.iter().chain([&self.flash]) {
                layer.setFrame(bounds);
            }
        });
    }

    /// Draws nothing.
    pub(crate) fn clear(&self) {
        quietly(|| {
            for layer in &self.dots {
                layer.setPath(None);
                layer.setFillColor(None);
            }
            self.flash.setPath(None);
            self.flash.setStrokeColor(None);
        });
    }

    /// Draws the frame of `emit` at progress `p`, for a snapshot.
    pub(crate) fn pose(&self, flight: &Flight, emit: Emit, hues: Hues, p: f64) {
        let shown = frame(flight, emit, hues, p);
        quietly(|| {
            for (layer, (path, fill)) in self.dots.iter().zip(&shown.dots) {
                layer.setPath(Some(path));
                layer.setFillColor(Some(fill));
            }
            self.flash.setPath(Some(&shown.flash.0));
            self.flash.setStrokeColor(Some(&shown.flash.1));
        });
    }

    /// The motion of `emit` in `seconds`: each part and its keyframes.
    pub(crate) fn motion(
        &self,
        flight: &Flight,
        emit: Emit,
        hues: Hues,
        seconds: f64,
    ) -> Vec<(Retained<CALayer>, Vec<Retained<CAAnimation>>)> {
        let frames = samples(STEPS, |p| frame(flight, emit, hues, p));
        let mut parts: Vec<_> = self
            .dots
            .iter()
            .enumerate()
            .map(|(index, layer)| {
                let (paths, fills): (Vec<_>, Vec<_>) = frames
                    .iter()
                    .filter_map(|shown| shown.dots.get(index))
                    .map(|(path, fill)| (path_object(path), color_object(fill)))
                    .unzip();
                (
                    super_layer(layer),
                    vec![
                        keyframes(ns_string!("path"), &paths, seconds),
                        keyframes(ns_string!("fillColor"), &fills, seconds),
                    ],
                )
            })
            .collect();
        let (paths, lines): (Vec<_>, Vec<_>) = frames
            .iter()
            .map(|shown| (path_object(&shown.flash.0), color_object(&shown.flash.1)))
            .unzip();
        parts.push((
            super_layer(&self.flash),
            vec![
                keyframes(ns_string!("path"), &paths, seconds),
                keyframes(ns_string!("strokeColor"), &lines, seconds),
            ],
        ));
        parts
    }

    /// Removes the animations of `key` from every part.
    pub(crate) fn remove(&self, key: &NSString) {
        for layer in self.dots.iter().chain([&self.flash]) {
            layer.removeAnimationForKey(key);
        }
    }
}

fn super_layer(layer: &CAShapeLayer) -> Retained<CALayer> {
    Retained::into_super(layer.retain())
}

#[cfg(test)]
mod tests {
    use objc2_foundation::{NSPoint, NSSize};

    use super::*;

    fn flight() -> Flight {
        Flight::new(
            NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(60.0, 60.0)),
            NSRect::new(NSPoint::new(40.0, 40.0), NSSize::new(20.0, 20.0)),
            0.5,
        )
    }

    #[test]
    fn a_flight_leaves_the_figure_and_ends_at_the_mark() {
        let way = flight();
        let (sx, sy) = way.at(0.0);
        let (bx, by) = (130.0, 130.0);
        assert!(
            ((sx - bx).hypot(sy - by) - 15.0).abs() < 1e-6,
            "the figure's edge"
        );
        let (cx, cy) = way.at(1.0);
        assert!(
            ((cx - bx).hypot(cy - by) - 30.0).abs() < 1e-6,
            "the glass edge"
        );
        let (ex, ey) = way.at(2.0);
        assert!(
            MARK_SHARE
                .mul_add(-10.0, (ex - 50.0).hypot(ey - 50.0))
                .abs()
                < 1e-6
        );
        let (mx, my) = way.at(1.5);
        let off = (my - by).mul_add(-(ex - bx), (mx - bx) * (ey - by)).abs();
        assert!(off > 1.0, "the free flight arcs");
    }
}
