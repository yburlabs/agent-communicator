//! The packet of a pulse: a fine point of light that peels off the
//! button's figure, runs out through the glass, flashes on its edge and
//! flies free to the satellite with a long, soft tail, like a comet.
//!
//! Each grain of light is a shape layer with a small fixed disc. Its
//! position and its fill, which holds the opacity, are the keyframes, so a
//! snapshot draws any frame as still values and the render server never
//! builds a path again. The curves come from `notes_feed` core.

use core::cell::RefCell;

use objc2::Message as _;
use objc2::rc::Retained;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGColor, CGMutablePath};
use objc2_foundation::{NSPoint, NSRect, NSString, ns_string};
use objc2_quartz_core::{CAAnimation, CALayer, CAReplicatorLayer, CAShapeLayer};

use notes_feed::{
    Emit, MARK_SHARE, TAIL_DOTS, TAIL_LAG, TAIL_TAPER, edge_flash, hue_shift, packet, samples, tail,
};

use super::draw::{
    Rgb, cg, color_object, disc_path, fill_layer, keyframes, line_layer, middle, mix, path_object,
    point, quietly,
};

/// The keyframes of a packet's motion.
const STEPS: usize = 60;
/// The widest edge flash, in points, for a throb of strength 1.
const FLASH_RADIUS: f64 = 9.0;
/// The line of the edge flash, in points: a hairline.
const FLASH_WIDTH: f64 = 0.8;
/// How strong the edge flash is at most.
const FLASH_ALPHA: f64 = 0.7;
/// How much light each copy of the tail's grain loses after the one
/// before: the tail fades to almost nothing at its end.
const TRAIL_FADE: f32 = -0.065;
/// The size of the tail's grains, as a share of the core.
const TRAIL_SIZE: f64 = 0.8;
/// How white the core of the packet is.
const CORE_WHITE: f64 = 0.6;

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

/// A grain of light and its color.
type Grain = ((f64, f64), CFRetained<CGColor>);

/// One frame of a packet: where each grain is and its color.
struct Frame {
    /// The core, then each grain of the tail.
    grains: Vec<Grain>,
    /// The flash on the glass edge: a circle and a line color.
    flash: (CFRetained<CGMutablePath>, CFRetained<CGColor>),
}

/// How much grain `index` keeps of the core's size: 0 is the core.
fn taper(index: usize) -> f64 {
    TAIL_TAPER.powi(i32::try_from(index).unwrap_or(0))
}

/// The grain `index` of the tail at progress `p`, 0 the nearest: where it
/// is and its color. Its light carries the swell of the packet.
fn grain(flight: &Flight, emit: Emit, hues: Hues, p: f64, index: usize) -> Grain {
    let dot = tail(p, index);
    let share = (dot.size / taper(index + 1)).min(1.0);
    (
        flight.at(dot.reach),
        cg(hues.at(dot.reach), dot.alpha * share * emit.brightness()),
    )
}

/// The frame of `emit` at progress `p` on `flight`, with `tails` grains of
/// the tail: a motion needs only the first, which the replicator repeats.
fn frame(flight: &Flight, emit: Emit, hues: Hues, p: f64, tails: usize) -> Frame {
    let head = packet(p);
    let color = hues.at(head.reach);
    let mut grains = vec![(
        flight.at(head.reach),
        cg(
            mix(color, (1.0, 1.0, 1.0), CORE_WHITE),
            head.alpha * head.size.min(1.0) * emit.brightness(),
        ),
    )];
    grains.extend((0..tails).map(|index| grain(flight, emit, hues, p, index)));
    let (grow, alpha) = edge_flash(p);
    let widest = FLASH_RADIUS * 0.5f64.mul_add(emit.throb(), 0.5);
    Frame {
        grains,
        flash: (
            disc_path(flight.cross, grow * widest),
            cg(mix(color, (1.0, 1.0, 1.0), 0.5), alpha * FLASH_ALPHA),
        ),
    }
}

/// The keyframes of one pulse, built once and played on any packet: the
/// core, the first grain of the tail, which the replicator repeats, and
/// the flash.
#[derive(Debug)]
pub(crate) struct Motion {
    core: f64,
    seconds: f64,
    parts: [Vec<Retained<CAAnimation>>; 3],
}

impl Motion {
    /// The motion of `emit` on `flight` in `seconds`.
    pub(crate) fn new(flight: &Flight, emit: Emit, hues: Hues, seconds: f64) -> Self {
        let frames = samples(STEPS, |p| frame(flight, emit, hues, p, 1));
        let grain_parts = |index: usize| {
            let (places, fills): (Vec<_>, Vec<_>) = frames
                .iter()
                .filter_map(|shown| shown.grains.get(index))
                .map(|((x, y), fill)| (point(*x, *y), color_object(fill)))
                .unzip();
            vec![
                keyframes(ns_string!("position"), &places, seconds),
                keyframes(ns_string!("fillColor"), &fills, seconds),
            ]
        };
        let (paths, lines): (Vec<_>, Vec<_>) = frames
            .iter()
            .map(|shown| (path_object(&shown.flash.0), color_object(&shown.flash.1)))
            .unzip();
        Self {
            core: emit.size_pt() / 2.0,
            seconds,
            parts: [
                grain_parts(0),
                grain_parts(1),
                vec![
                    keyframes(ns_string!("path"), &paths, seconds),
                    keyframes(ns_string!("strokeColor"), &lines, seconds),
                ],
            ],
        }
    }
}

/// A layer and its animations.
pub(crate) type Part = (Retained<CALayer>, Vec<Retained<CAAnimation>>);

/// The layers of one packet: the core, the tail and the flash. The tail is
/// one grain that a replicator draws again and again, each copy a little
/// later and fainter, so a pulse adds only a few animations. A grain is a
/// small fixed disc that moves, so the render server builds no path.
#[derive(Debug)]
pub(crate) struct Packets {
    holder: Retained<CALayer>,
    core: Retained<CAShapeLayer>,
    trail: Retained<CAReplicatorLayer>,
    grain: Retained<CAShapeLayer>,
    flash: Retained<CAShapeLayer>,
    /// The grains of a still frame, for a snapshot: made on the first pose.
    still: RefCell<Vec<Retained<CAShapeLayer>>>,
}

impl Packets {
    /// Builds the layers, empty, in a holder of `bounds`.
    pub(crate) fn new(bounds: NSRect) -> Self {
        let holder = CALayer::new();
        let flash = line_layer(FLASH_WIDTH);
        let core = fill_layer();
        let grain = fill_layer();
        let trail = CAReplicatorLayer::new();
        trail.addSublayer(&grain);
        trail.setInstanceCount(isize::try_from(TAIL_DOTS).unwrap_or(1));
        trail.setInstanceAlphaOffset(TRAIL_FADE);
        holder.addSublayer(&flash);
        holder.addSublayer(&trail);
        holder.addSublayer(&core);
        let packets = Self {
            holder,
            core,
            trail,
            grain,
            flash,
            still: RefCell::new(Vec::new()),
        };
        packets.set_bounds(bounds);
        packets
    }

    /// The layer that holds every part.
    pub(crate) fn holder(&self) -> &CALayer {
        &self.holder
    }

    /// Sizes the holder, the tail and the flash to `bounds`. A grain has no
    /// size: its disc is around its position.
    pub(crate) fn set_bounds(&self, bounds: NSRect) {
        quietly(|| {
            self.holder.setFrame(bounds);
            self.flash.setFrame(bounds);
            self.trail.setFrame(bounds);
            for grain in [&self.core, &self.grain] {
                grain.setBounds(NSRect::ZERO);
            }
        });
    }

    /// Draws nothing.
    pub(crate) fn clear(&self) {
        quietly(|| {
            for grain in [&self.core, &self.grain]
                .into_iter()
                .chain(self.still.borrow().iter())
            {
                grain.setFillColor(None);
            }
            self.flash.setPath(None);
            self.flash.setStrokeColor(None);
        });
    }

    fn shape(&self, core: f64) {
        quietly(|| {
            self.core.setPath(Some(&disc_path((0.0, 0.0), core)));
            self.grain
                .setPath(Some(&disc_path((0.0, 0.0), core * TRAIL_SIZE)));
        });
    }

    /// Draws the frame of `emit` at progress `p`, for a snapshot, with a
    /// layer for each grain: a replicator draws only on the screen.
    pub(crate) fn pose(&self, flight: &Flight, emit: Emit, hues: Hues, p: f64) {
        let shown = frame(flight, emit, hues, p, TAIL_DOTS);
        let core = emit.size_pt() / 2.0;
        self.shape(core);
        let mut still = self.still.borrow_mut();
        while still.len() < TAIL_DOTS {
            let layer = fill_layer();
            layer.setBounds(NSRect::ZERO);
            self.holder.insertSublayer_below(&layer, Some(&self.core));
            still.push(layer);
        }
        quietly(|| {
            self.trail.setHidden(true);
            let layers = core::iter::once(&self.core).chain(still.iter());
            for (index, (layer, ((x, y), fill))) in layers.zip(&shown.grains).enumerate() {
                let radius = if index == 0 {
                    core
                } else {
                    core * taper(index)
                };
                layer.setPath(Some(&disc_path((0.0, 0.0), radius)));
                layer.setPosition(NSPoint::new(*x, *y));
                layer.setFillColor(Some(fill));
            }
            self.flash.setPath(Some(&shown.flash.0));
            self.flash.setStrokeColor(Some(&shown.flash.1));
        });
    }

    /// Each part with the animations of `motion`.
    pub(crate) fn play(&self, motion: &Motion) -> Vec<Part> {
        self.shape(motion.core);
        quietly(|| {
            self.trail.setHidden(false);
            self.trail.setInstanceDelay(TAIL_LAG * motion.seconds);
        });
        [
            super_layer(&self.core),
            super_layer(&self.grain),
            super_layer(&self.flash),
        ]
        .into_iter()
        .zip(motion.parts.iter().cloned())
        .collect()
    }

    /// Removes the animations of `key` from every part.
    pub(crate) fn remove(&self, key: &NSString) {
        for layer in [&self.core, &self.grain, &self.flash] {
            layer.removeAnimationForKey(key);
        }
    }
}

fn super_layer(layer: &CAShapeLayer) -> Retained<CALayer> {
    Retained::into_super(layer.retain())
}

#[cfg(test)]
mod tests {
    use objc2_foundation::NSSize;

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
