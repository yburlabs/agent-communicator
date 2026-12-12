//! The art of the satellite: a still mark on the button's tint, and the
//! pulses that the button's figure sheds into it.
//!
//! - The orb holds the tint (a gradient of the button's colors at rest), a
//!   glow, a landing ring, the mark and the amber dot. The mark never moves.
//! - The window holds the arm: a layer that turns about the button's middle
//!   with the orb, so a packet on its way always reaches the orb. The
//!   packets ride it (`packet.rs`).
//! - The figure throbs as it sheds each packet. The figure is the button's,
//!   so the art asks the button for each throb with a [`Shed`], on the clock
//!   of Core Animation, and both play in step.
//! - The beat is one set of repeating keyframe animations on the packet,
//!   the ring, the glow and the tint, all added at once, so they stay in
//!   step. The render server runs them; the app runs no timer.
//! - Every value comes from a curve of `notes_feed` core, so a snapshot
//!   draws any frame as still values.
//! - Under Reduce Motion nothing moves: no beat, no turn, no packet and no
//!   throb. A signal is a short tint of the mark.
#![expect(
    unsafe_code,
    reason = "CA values, the completion block and the presentation clock are bound as unsafe"
)]

use core::cell::{Cell, RefCell};
use core::f64::consts::TAU;
use std::rc::Rc;

use block2::RcBlock;
use objc2::Message as _;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSColor, NSView};
use objc2_foundation::{NSArray, NSNumber, NSPoint, NSRect, NSSize, NSString, ns_string};
use objc2_quartz_core::{
    CAAnimation, CAAnimationGroup, CABasicAnimation, CACurrentMediaTime, CAFrameRateRange,
    CAGradientLayer, CALayer, CAMediaTiming, CAShapeLayer, CATransaction,
};

use notes_feed::{
    Emit, MARK_SHARE, Mood, ORBIT_SECONDS, SETTLE_SECONDS, SHED_SHARE, THROB_END_SHARE,
    beat_seconds, bloom_pulse, breath, landing, samples, settle, throb,
};
use notes_feed_contract::{SatelliteLook, Shed};

use super::draw::{
    Rgb, cg, color_object, disc_path, edge_path, figure_path, forever, gradient_points, group,
    keyframes, light, line_layer, mark_path, mix, number, object, parts, path_object, point,
    quietly, ring_color, ring_path, stroked,
};
use super::packet::{Flight, Hues, Motion, Packets};

/// The most pulses whose keyframes the art keeps.
const CACHED_SHEDS: usize = 16;

/// The keyframes of one kind of pulse, built once: the packet's flight and
/// the landing's glow and ring.
#[derive(Debug)]
struct Cached {
    emit: Emit,
    note: Option<Rgb>,
    seconds: f64,
    flight: Rc<Motion>,
    glow: Vec<Retained<CAAnimation>>,
    ring: Vec<Retained<CAAnimation>>,
}

/// The key of the beat's animations, on each layer of the beat.
const BEAT_KEY: &str = "beat";
/// The key of the edge's wobble, on the orb's mask.
const EDGE_KEY: &str = "edge";
/// The highest frame rate of the edge's wobble, as the button's.
const EDGE_FRAME_RATE: f32 = 15.0;
/// How much deeper the orb's edge dips than the button's: the orb is a
/// third of the button, so the same share would not show.
const EDGE_GAIN: f64 = 2.0;
/// The key of the sway of the tint's gradient.
const SWAY_KEY: &str = "sway";
/// The key of the arm's turn with the orbit.
const TURN_KEY: &str = "turn";
/// The keyframes of the landing and the tint.
const STEPS: usize = 32;
/// The width of the landing ring, in points.
const RING_WIDTH: f64 = 1.5;
/// The thinnest mark line, in points.
const MIN_LINE: f64 = 1.2;
/// The side of the amber dot, in points.
const DOT_SIDE: f64 = 5.0;
/// How far the tint's gradient sways each way, in degrees, over 4 beats.
const SWAY_DEG: f64 = 30.0;
/// The glow of a small pulse as it enters, as a share of a full landing.
const SMALL_GLOW: f64 = 0.45;
/// The figure's throb in a snapshot, as the button plays it: how much it
/// swells and how much bolder its line grows at strength 1.
const THROB_SCALE: f64 = 0.1;
const THROB_WIDTH: f64 = 0.7;

/// The parts of a motion: each layer and its keyframes.
type Parts = Vec<(Retained<CALayer>, Vec<Retained<CAAnimation>>)>;

/// One frame of a motion, for a snapshot.
#[derive(Debug, Clone)]
pub(crate) enum Pose {
    /// A pulse of `Emit` at progress 0 to 1: the shed, the flight and the
    /// landing, in a note's color if one is given.
    Shed(Emit, f64, Option<Retained<NSColor>>),
    /// A settle at progress 0 to 1.
    Settle(f64),
}

/// The hook that asks the button for each throb of its figure.
#[derive(Default)]
struct ShedHook(RefCell<Option<OnShed>>);

/// What the art calls for each throb.
type OnShed = Box<dyn Fn(Shed)>;

impl core::fmt::Debug for ShedHook {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(if self.0.borrow().is_some() {
            "ShedHook(set)"
        } else {
            "ShedHook(none)"
        })
    }
}

impl ShedHook {
    fn send(&self, shed: Shed) {
        if let Some(hook) = self.0.borrow().as_ref() {
            hook(shed);
        }
    }
}

/// The landing of `emit` at progress `p`: the ring's radius and opacity,
/// and the glow. A small pulse only makes the glass glow a little.
fn landing_of(emit: Emit, p: f64) -> (f64, f64, f64) {
    match emit {
        Emit::Note => bloom_pulse(p),
        Emit::Heard => {
            let (radius, _, glow) = landing(p);
            (radius, 0.0, glow * SMALL_GLOW)
        }
        Emit::Beat | Emit::Turn => landing(p),
    }
}

/// The art of the orb, and the arm of the pulses around the button.
#[derive(Debug)]
pub(crate) struct SatelliteArt {
    /// In the orb, above the glass.
    art: Retained<NSView>,
    /// The fill that stands in for the glass in snapshots, under the tint.
    backing: Retained<CALayer>,
    /// The button's colors over the glass.
    tint: Retained<CAGradientLayer>,
    glow: Retained<CALayer>,
    ring: Retained<CAShapeLayer>,
    mark: Retained<CAShapeLayer>,
    dot: Retained<CALayer>,
    /// The whole window, below the orb.
    effects: Retained<NSView>,
    /// Turns about the button's middle with the orb.
    arm: Retained<CALayer>,
    /// The packet of the beat.
    beat_packet: Packets,
    /// The button's own figure, in the stand-in of the button: snapshots only.
    planet: Retained<CAShapeLayer>,
    /// The stand-in of the button, in the window's view.
    button: Cell<NSRect>,
    look: RefCell<SatelliteLook>,
    mood: Cell<Mood>,
    still: Cell<bool>,
    side: Cell<f64>,
    /// The way of a packet, in the arm's space.
    flight: Cell<Flight>,
    /// The satellite shows, so the beat runs unless it is still.
    beating: Cell<bool>,
    /// The one-shot motions that still play.
    motions: Rc<Cell<usize>>,
    on_shed: ShedHook,
    /// The orb's living edge: a mask on the orb that wobbles with the
    /// button's edge.
    edge: Retained<CAShapeLayer>,
    /// The keyframes of the pulses shed since the aim, the size or the look
    /// last changed, so a pulse builds no path on the main thread.
    cache: RefCell<Vec<Rc<Cached>>>,
    /// The orb's size that the art was laid out for.
    laid: Cell<Option<f64>>,
}

impl SatelliteArt {
    pub(crate) fn new(mtm: MainThreadMarker, orb: &NSView, host: &NSView) -> Self {
        let sizable = NSAutoresizingMaskOptions::ViewWidthSizable
            | NSAutoresizingMaskOptions::ViewHeightSizable;
        let art = NSView::initWithFrame(NSView::alloc(mtm), orb.bounds());
        art.setWantsLayer(true);
        art.setAutoresizingMask(sizable);
        let effects = NSView::initWithFrame(NSView::alloc(mtm), host.bounds());
        effects.setWantsLayer(true);
        effects.setAutoresizingMask(sizable);
        let backing = CALayer::new();
        backing.setHidden(true);
        let tint = CAGradientLayer::new();
        let glow = CALayer::new();
        let ring = line_layer(RING_WIDTH);
        let mark = line_layer(MIN_LINE);
        let dot = CALayer::new();
        dot.setBackgroundColor(Some(
            &NSColor::systemOrangeColor()
                .colorWithAlphaComponent(0.6)
                .CGColor(),
        ));
        dot.setHidden(true);
        let planet = line_layer(1.0);
        planet.setHidden(true);
        let arm = CALayer::new();
        let edge = CAShapeLayer::new();
        if let Some(layer) = orb.layer() {
            // SAFETY: the mask is a layer of its own, in no other tree.
            unsafe { layer.setMask(Some(&edge)) };
        }
        let beat_packet = Packets::new(host.bounds());
        arm.addSublayer(beat_packet.holder());
        if let Some(layer) = effects.layer() {
            layer.addSublayer(&planet);
            layer.addSublayer(&arm);
        }
        if let Some(layer) = art.layer() {
            for part in [&*backing, &tint, &glow, &ring, &mark, &dot] {
                layer.addSublayer(part);
            }
        }
        Self {
            art,
            backing,
            tint,
            glow,
            ring,
            mark,
            dot,
            effects,
            arm,
            beat_packet,
            planet,
            button: Cell::new(NSRect::ZERO),
            look: RefCell::new(SatelliteLook::default()),
            mood: Cell::new(Mood::Calm),
            still: Cell::new(false),
            side: Cell::new(orb.bounds().size.width),
            flight: Cell::new(Flight::default()),
            beating: Cell::new(false),
            motions: Rc::new(Cell::new(0)),
            on_shed: ShedHook::default(),
            cache: RefCell::new(Vec::new()),
            laid: Cell::new(None),
            edge,
        }
    }

    /// The view of the art, for the orb.
    pub(crate) fn art_view(&self) -> &NSView {
        &self.art
    }

    /// The view of the pulses, for the window.
    pub(crate) fn effects_view(&self) -> &NSView {
        &self.effects
    }

    /// Calls `hook` for each throb that the button's figure plays as it
    /// sheds a pulse.
    pub(crate) fn set_on_shed(&self, hook: Box<dyn Fn(Shed)>) {
        self.on_shed.0.replace(Some(hook));
        self.restart();
    }

    /// Lays the layers out for an orb of `side` points.
    pub(crate) fn lay_out(&self, side: f64) {
        // Each show places the orb again: the same size needs no new art.
        if self.laid.replace(Some(side)) == Some(side) {
            return;
        }
        self.side.set(side);
        self.cache.borrow_mut().clear();
        quietly(|| {
            let bounds = NSRect::new(NSPoint::ZERO, NSSize::new(side, side));
            let middle = NSPoint::new(side / 2.0, side / 2.0);
            for layer in [
                &*self.backing,
                &self.tint,
                &self.glow,
                &self.ring,
                &self.mark,
            ] {
                layer.setBounds(bounds);
                layer.setPosition(middle);
            }
            for layer in [&*self.backing, &self.tint, &self.glow] {
                layer.setCornerRadius(side / 2.0);
            }
            self.mark.setPath(Some(&mark_path(side)));
            self.dot
                .setBounds(NSRect::new(NSPoint::ZERO, NSSize::new(DOT_SIDE, DOT_SIDE)));
            self.dot.setCornerRadius(DOT_SIDE / 2.0);
            self.dot
                .setPosition(NSPoint::new(side - DOT_SIDE / 2.0, side - DOT_SIDE / 2.0));
        });
        self.paint();
        self.rest();
        self.shape_edge();
    }

    /// Shapes the orb's edge from the look's frames for the orb's size now,
    /// and lets it wobble in step with the button, unless it is still. With
    /// no frames, the orb stays a circle.
    fn shape_edge(&self) {
        let side = self.side.get();
        let look = self.look.borrow();
        let paths: Vec<_> = if look.edge.is_empty() {
            vec![disc_path((side / 2.0, side / 2.0), side / 2.0)]
        } else {
            look.edge
                .iter()
                .map(|points| {
                    // A small orb dips twice as deep, so its edge shows.
                    let deeper: Vec<_> = points
                        .iter()
                        .map(|&(x, y)| {
                            let radius = x.hypot(y).max(1e-9);
                            let share = EDGE_GAIN.mul_add(radius - 1.0, 1.0) / radius;
                            (x * share, y * share)
                        })
                        .collect();
                    edge_path(&deeper, side)
                })
                .collect()
        };
        let key = NSString::from_str(EDGE_KEY);
        quietly(|| {
            self.edge
                .setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(side, side)));
            self.edge.setPath(paths.first().map(|path| &***path));
            self.edge.removeAnimationForKey(&key);
        });
        if self.still.get() || paths.len() < 2 {
            return;
        }
        let values: Vec<_> = paths.iter().map(|path| path_object(path)).collect();
        let wobble = keyframes(ns_string!("path"), &values, look.edge_seconds);
        forever(&wobble);
        wobble.setPreferredFrameRateRange(CAFrameRateRange {
            minimum: EDGE_FRAME_RATE / 2.0,
            maximum: EDGE_FRAME_RATE,
            preferred: EDGE_FRAME_RATE,
        });
        // The loop starts on the same beat of the clock as the button's.
        let seconds = look.edge_seconds.max(1.0);
        let start = (CACurrentMediaTime() / seconds).floor() * seconds;
        wobble.setBeginTime(self.edge.convertTime_fromLayer(start, None));
        self.edge.addAnimation_forKey(&wobble, Some(&key));
    }

    /// Takes the colors, the line, the tempo and the figure's reach of the
    /// button's look.
    pub(crate) fn set_look(&self, look: SatelliteLook) {
        self.look.replace(look);
        self.cache.borrow_mut().clear();
        self.paint();
        self.rest();
        self.restart();
        self.shape_edge();
    }

    /// The tint's color at `share` of its stops: 0 the first, 1 the last.
    fn stop(&self, share: f64) -> Rgb {
        let look = self.look.borrow();
        let colors = &look.colors;
        let Some(&first) = colors.first() else {
            return (0.55, 0.6, 0.95);
        };
        let spans = f64::from(u32::try_from(colors.len().saturating_sub(1)).unwrap_or(1));
        let at = share.clamp(0.0, 1.0) * spans;
        colors
            .windows(2)
            .zip(0u32..)
            .find_map(|(pair, index)| match pair {
                [below, above] if at <= f64::from(index) + 1.0 => {
                    Some(mix(*below, *above, at - f64::from(index)))
                }
                _ => None,
            })
            .unwrap_or(first)
    }

    /// The colors of a packet: it leaves the button in the first color of
    /// the button's lit gradient and enters the satellite in the last. A
    /// note's packet is the note's color all the way.
    fn hues(&self, note: Option<Rgb>) -> Hues {
        if let Some(color) = note {
            return Hues {
                from: color,
                to: color,
            };
        }
        let look = self.look.borrow();
        match (look.pulse_colors.first(), look.pulse_colors.last()) {
            (Some(&from), Some(&to)) => Hues { from, to },
            _ => Hues {
                from: light(self.stop(0.0)),
                to: light(self.stop(1.0)),
            },
        }
    }

    /// The tint's colors with `share` of its alpha.
    fn tint_colors(&self, share: f64) -> Retained<NSArray> {
        let alpha = (self.look.borrow().tint_alpha.max(0.18) * share).min(0.75);
        let colors: Vec<Retained<AnyObject>> = [0.0, 0.5, 1.0]
            .iter()
            .map(|&at| color_object(&cg(self.stop(at), alpha)))
            .collect();
        NSArray::from_retained_slice(&colors)
    }

    /// Paints the mark, its shadow and the tint, for the orb's size now.
    fn paint(&self) {
        let look = self.look.borrow().clone();
        let side = self.side.get();
        let mark_radius = MARK_SHARE * side / 2.0;
        let (shadow, shadow_alpha, blur) = look.shadow;
        let ((sx, sy), (ex, ey)) = gradient_points(look.angle_deg);
        quietly(|| {
            for layer in [&*self.mark, &self.planet] {
                layer.setShadowColor(Some(&cg(shadow, 1.0)));
                layer.setShadowOpacity(NSNumber::new_f64(shadow_alpha.clamp(0.0, 1.0)).as_f32());
                layer.setShadowOffset(NSSize::new(0.0, -0.5));
            }
            let width = (0.2 * mark_radius).max(MIN_LINE);
            self.mark.setLineWidth(width);
            // A shadow with its own path needs no offscreen pass.
            self.mark
                .setShadowPath(stroked(&mark_path(side), width).as_deref());
            self.mark.setShadowRadius((blur * side / 2.0).max(0.5));
            self.tint.setStartPoint(NSPoint::new(sx, sy));
            self.tint.setEndPoint(NSPoint::new(ex, ey));
        });
    }

    /// Puts every layer of the art at rest: no packet, no ring, no glow.
    fn rest(&self) {
        let line = self.look.borrow().line;
        let trouble = !self.dot.isHidden();
        let colors = self.tint_colors(if self.still.get() { 1.0 } else { breath(0.0) });
        self.beat_packet.clear();
        quietly(|| {
            self.ring.setPath(None);
            self.glow.setBackgroundColor(None);
            self.mark
                .setStrokeColor(Some(&cg(line, if trouble { 0.55 } else { 1.0 })));
            // SAFETY: a gradient takes an array of CGColor values.
            unsafe { self.tint.setColors(Some(&colors)) };
        });
        self.draw_planet(0.0);
    }

    /// Fills the orb with `color` in place of the glass, for a snapshot, or
    /// takes the fill away.
    pub(crate) fn set_backing(&self, color: Option<&NSColor>) {
        quietly(|| {
            self.backing.setHidden(color.is_none());
            if let Some(color) = color {
                self.backing.setBackgroundColor(Some(&color.CGColor()));
            }
        });
    }

    /// Draws the button's own figure over `button`, for a snapshot.
    pub(crate) fn show_planet(&self, button: NSRect, shown: bool) {
        self.button.set(button);
        let empty = self.look.borrow().planet.is_empty();
        quietly(|| self.planet.setHidden(!shown || empty));
        self.draw_planet(0.0);
    }

    /// Draws the stand-in's figure as the button does, with a throb of
    /// `swell`, 0 to 1.
    fn draw_planet(&self, swell: f64) {
        let look = self.look.borrow();
        let button = self.button.get();
        let side = button.size.width;
        let far = look
            .planet
            .iter()
            .fold(0.0, |far: f64, &(x, y)| far.max(x.hypot(y)));
        let share = if far > 0.0 {
            look.figure_reach / far
        } else {
            0.0
        };
        let radius = side / 2.0;
        let scale = THROB_SCALE.mul_add(swell, 1.0);
        let width = (look.planet_line_width * radius).max(1.0);
        quietly(|| {
            self.planet.setFrame(button);
            self.planet
                .setPath(Some(&figure_path(&look.planet, side, share * scale)));
            self.planet
                .setLineWidth(width * THROB_WIDTH.mul_add(swell, 1.0));
            self.planet.setStrokeColor(Some(&cg(look.line, 1.0)));
            self.planet
                .setShadowRadius((look.shadow.2 * radius).max(0.5));
        });
    }

    /// Aims the pulses from `button` at the orb at `orb`, both in the
    /// window's view: the arm turns about the button's middle.
    pub(crate) fn aim(&self, button: NSRect, orb: NSRect) {
        let reach = self.look.borrow().figure_reach;
        let flight = Flight::new(button, orb, reach);
        if self.flight.replace(flight) != flight {
            self.cache.borrow_mut().clear();
        }
        let bounds = self.effects.bounds();
        let (cx, cy) = (
            button.origin.x + button.size.width / 2.0,
            button.origin.y + button.size.height / 2.0,
        );
        quietly(|| {
            self.arm.setBounds(bounds);
            self.arm.setAnchorPoint(NSPoint::new(
                cx / bounds.size.width.max(1.0),
                cy / bounds.size.height.max(1.0),
            ));
            self.arm.setPosition(NSPoint::new(cx, cy));
        });
        self.beat_packet.set_bounds(bounds);
        self.restart();
    }

    /// Turns the arm once in [`ORBIT_SECONDS`], again and again, with the
    /// orb. Call it in the transaction that starts the orbit.
    pub(crate) fn turn(&self) {
        if self.still.get() {
            return;
        }
        let spin = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.rotation.z")));
        // SAFETY: a rotation takes a number, in radians.
        unsafe {
            spin.setFromValue(Some(&number(0.0)));
            spin.setToValue(Some(&number(TAU)));
        };
        spin.setDuration(ORBIT_SECONDS);
        spin.setRepeatCount(f32::INFINITY);
        spin.setRemovedOnCompletion(false);
        self.arm
            .addAnimation_forKey(&spin, Some(&NSString::from_str(TURN_KEY)));
    }

    /// Swings the arm through `turns`, in radians from where it was aimed,
    /// in `seconds`, again and again, with an orb that bounces off a screen
    /// edge. Call it in the transaction that starts the orb's swing.
    pub(crate) fn swing(&self, turns: &[f64], seconds: f64) {
        if self.still.get() {
            return;
        }
        let values: Vec<_> = turns.iter().map(|&turn| number(turn)).collect();
        let swing = keyframes(ns_string!("transform.rotation.z"), &values, seconds);
        swing.setRepeatCount(f32::INFINITY);
        swing.setRemovedOnCompletion(false);
        self.arm
            .addAnimation_forKey(&swing, Some(&NSString::from_str(TURN_KEY)));
    }

    /// Stops the arm's turn.
    pub(crate) fn stop_turn(&self) {
        self.arm
            .removeAnimationForKey(&NSString::from_str(TURN_KEY));
    }

    /// Sets the tempo. `still` holds everything: Reduce Motion.
    pub(crate) fn set_mood(&self, mood: Mood, still: bool) {
        let was_still = self.still.replace(still);
        if self.mood.replace(mood) == mood && was_still == still {
            return;
        }
        self.rest();
        self.restart();
        if was_still != still {
            self.shape_edge();
        }
    }

    pub(crate) const fn mood(&self) -> Mood {
        self.mood.get()
    }

    /// Starts the beat, as the satellite shows.
    pub(crate) fn start_beat(&self) {
        self.beating.set(true);
        self.restart();
    }

    /// Stops the beat, as the satellite hides.
    pub(crate) fn stop_beat(&self) {
        self.beating.set(false);
        self.remove_beat();
        self.stop_turn();
    }

    fn remove_beat(&self) {
        let key = NSString::from_str(BEAT_KEY);
        self.beat_packet.remove(&key);
        let layers: [&CALayer; 3] = [&self.ring, &self.glow, &self.tint];
        for layer in layers {
            layer.removeAnimationForKey(&key);
        }
        self.tint
            .removeAnimationForKey(&NSString::from_str(SWAY_KEY));
        self.on_shed.send(Shed::Stop);
    }

    /// The beat's length now, if it runs.
    pub(crate) fn beat(&self) -> Option<f64> {
        // SAFETY: the key names an animation of this layer, if any.
        let runs = unsafe { self.ring.animationForKey(&NSString::from_str(BEAT_KEY)) }.is_some();
        runs.then(|| self.beat_length())
    }

    fn beat_length(&self) -> f64 {
        beat_seconds(self.look.borrow().loop_seconds, self.mood.get())
    }

    /// The time now on the clock of Core Animation, which the button's
    /// figure shares.
    fn now(&self) -> f64 {
        self.arm.convertTime_fromLayer(CACurrentMediaTime(), None)
    }

    /// Starts the beat again from its start, with the tempo, the colors and
    /// the aim of now. Each layer's animation is added in one transaction
    /// from one start time, and the button's figure throbs from the same
    /// time, so all of them stay in step.
    fn restart(&self) {
        self.remove_beat();
        if !self.beating.get() || self.still.get() {
            return;
        }
        let seconds = self.beat_length();
        let begin = self.now();
        let hues = self.hues(None);
        let cached = self.cached(Emit::Beat, None, hues, seconds);
        let mut beats = self.beat_packet.play(&cached.flight);
        beats.extend(self.landing_parts(hues.to, &samples(STEPS, landing), seconds));
        let key = NSString::from_str(BEAT_KEY);
        CATransaction::begin();
        for (layer, parts) in beats {
            let group = CAAnimationGroup::animation();
            group.setAnimations(Some(&NSArray::from_retained_slice(&parts)));
            group.setDuration(seconds);
            group.setBeginTime(begin);
            forever(&group);
            layer.addAnimation_forKey(&group, Some(&key));
        }
        self.tint
            .addAnimation_forKey(&self.sway(seconds), Some(&NSString::from_str(SWAY_KEY)));
        CATransaction::commit();
        self.on_shed.send(Shed::Beat {
            begin,
            every: seconds,
            rise: SHED_SHARE * seconds,
            fall: (THROB_END_SHARE - SHED_SHARE) * seconds,
            strength: Emit::Beat.throb(),
        });
    }

    /// The beat's motion of the ring, the glow and the tint: a landing of
    /// `color` through `poses`, and the tint's breath.
    fn landing_parts(&self, color: Rgb, poses: &[(f64, f64, f64)], seconds: f64) -> Parts {
        let side = self.side.get();
        let times = samples(STEPS, |p| p);
        let rings: Vec<_> = poses
            .iter()
            .map(|&(radius, _, _)| path_object(&ring_path(side, radius * side / 2.0)))
            .collect();
        let ring_colors: Vec<_> = poses
            .iter()
            .map(|&(_, alpha, _)| color_object(&cg(ring_color(color), alpha)))
            .collect();
        let glows: Vec<_> = poses
            .iter()
            .map(|&(_, _, alpha)| color_object(&cg(color, alpha)))
            .collect();
        let tints: Vec<_> = times
            .iter()
            .map(|&p| object(self.tint_colors(breath(p))))
            .collect();
        vec![
            (
                Retained::into_super(self.ring.retain()),
                vec![
                    keyframes(ns_string!("path"), &rings, seconds),
                    keyframes(ns_string!("strokeColor"), &ring_colors, seconds),
                ],
            ),
            (
                self.glow.retain(),
                vec![keyframes(ns_string!("backgroundColor"), &glows, seconds)],
            ),
            (
                Retained::into_super(self.tint.retain()),
                vec![keyframes(ns_string!("colors"), &tints, seconds)],
            ),
        ]
    }

    /// The slow sway of the tint's gradient: 4 beats each way.
    fn sway(&self, beat: f64) -> Retained<CAAnimationGroup> {
        let angle = self.look.borrow().angle_deg;
        let swing = [0.0, SWAY_DEG, 0.0, -SWAY_DEG, 0.0].map(|turn| gradient_points(angle + turn));
        let starts: Vec<_> = swing.iter().map(|((x, y), _)| point(*x, *y)).collect();
        let ends: Vec<_> = swing.iter().map(|(_, (x, y))| point(*x, *y)).collect();
        let sway = CAAnimationGroup::animation();
        sway.setAnimations(Some(&NSArray::from_retained_slice(&[
            keyframes(ns_string!("startPoint"), &starts, beat * 8.0),
            keyframes(ns_string!("endPoint"), &ends, beat * 8.0),
        ])));
        sway.setDuration(beat * 8.0);
        forever(&sway);
        sway
    }

    /// Shows or hides the amber dot, and dims the mark with it.
    pub(crate) fn set_trouble(&self, trouble: bool) {
        quietly(|| self.dot.setHidden(!trouble));
        self.rest();
    }

    pub(crate) fn has_trouble(&self) -> bool {
        !self.dot.isHidden()
    }

    /// Plays the `parts` of a one-shot motion in `holder`, a layer made for
    /// it in `host`, then removes the holder.
    fn once(&self, host: &CALayer, holder: &CALayer, parts: Parts, seconds: f64) {
        host.addSublayer(holder);
        let gone = holder.retain();
        let motions = Rc::clone(&self.motions);
        motions.set(motions.get() + 1);
        let done = RcBlock::new(move || {
            gone.removeFromSuperlayer();
            motions.set(motions.get().saturating_sub(1));
        });
        CATransaction::begin();
        // SAFETY: the block owns what it uses, and Core Animation calls it once
        // on the main thread when this transaction's animations end.
        unsafe { CATransaction::setCompletionBlock(Some(&done)) };
        for (layer, animations) in parts {
            group(&layer, ns_string!("once"), &animations, seconds);
        }
        CATransaction::commit();
    }

    /// The figure sheds one pulse of `emit`, in the color of a note if one
    /// is given: the figure throbs, the packet flies, and it enters the
    /// orb. Under Reduce Motion only the mark takes the color for a moment.
    pub(crate) fn shed(&self, emit: Emit, note: Option<&NSColor>) {
        let hues = self.hues(note.map(parts));
        let seconds = emit.seconds(self.beat_length());
        if self.still.get() {
            if emit != Emit::Heard {
                let poses = samples(STEPS, |p| landing_of(emit, p));
                let alphas: Vec<f64> = poses.iter().map(|&(_, _, glow)| glow / 0.7).collect();
                self.flash(hues.to, &alphas, seconds);
            }
            return;
        }
        let begin = self.now();
        let cached = self.cached(emit, note.map(parts), hues, seconds);
        let packet = Packets::new(self.arm.bounds());
        let flight = packet.play(&cached.flight);
        self.once(&self.arm, packet.holder(), flight, seconds);
        self.land(&cached, seconds);
        self.on_shed.send(Shed::Once {
            begin,
            rise: SHED_SHARE * seconds,
            fall: (THROB_END_SHARE - SHED_SHARE) * seconds,
            strength: emit.throb(),
        });
    }

    /// The keyframes of a pulse of `emit` in the color of `note`, from the
    /// cache, or built now and kept.
    fn cached(&self, emit: Emit, note: Option<Rgb>, hues: Hues, seconds: f64) -> Rc<Cached> {
        let found = self
            .cache
            .borrow()
            .iter()
            .find(|kept| {
                kept.emit == emit && kept.note == note && (kept.seconds - seconds).abs() < 1e-9
            })
            .cloned();
        if let Some(kept) = found {
            return kept;
        }
        let side = self.side.get();
        let color = hues.to;
        let poses = samples(STEPS, |p| landing_of(emit, p));
        let rings: Vec<_> = poses
            .iter()
            .map(|&(radius, _, _)| path_object(&ring_path(side, radius * side / 2.0)))
            .collect();
        let ring_colors: Vec<_> = poses
            .iter()
            .map(|&(_, alpha, _)| color_object(&cg(ring_color(color), alpha)))
            .collect();
        let glows: Vec<_> = poses
            .iter()
            .map(|&(_, _, alpha)| color_object(&cg(color, alpha)))
            .collect();
        let made = Rc::new(Cached {
            emit,
            note,
            seconds,
            flight: Rc::new(Motion::new(&self.flight.get(), emit, hues, seconds)),
            glow: vec![keyframes(ns_string!("backgroundColor"), &glows, seconds)],
            ring: vec![
                keyframes(ns_string!("path"), &rings, seconds),
                keyframes(ns_string!("strokeColor"), &ring_colors, seconds),
            ],
        });
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= CACHED_SHEDS {
            cache.remove(0);
        }
        cache.push(Rc::clone(&made));
        made
    }

    /// The ring and the glow of `cached` in the orb.
    fn land(&self, cached: &Cached, seconds: f64) {
        let Some(host) = self.art.layer() else {
            return;
        };
        let side = self.side.get();
        let holder = CALayer::new();
        let circle = line_layer(RING_WIDTH + 0.3);
        let glow = CALayer::new();
        let bounds = NSRect::new(NSPoint::ZERO, NSSize::new(side, side));
        quietly(|| {
            holder.setFrame(bounds);
            circle.setFrame(bounds);
            glow.setFrame(bounds);
            glow.setCornerRadius(side / 2.0);
            holder.addSublayer(&glow);
            holder.addSublayer(&circle);
        });
        self.once(
            &host,
            &holder,
            vec![
                (glow, cached.glow.clone()),
                (Retained::into_super(circle), cached.ring.clone()),
            ],
            seconds,
        );
        // The mark stays above the glow.
        host.addSublayer(&self.mark);
        host.addSublayer(&self.dot);
    }

    /// A short gray tint of the mark: checked, nothing to keep.
    pub(crate) fn settle(&self) {
        let gray = parts(&NSColor::systemGrayColor());
        self.flash(gray, &samples(STEPS, settle), SETTLE_SECONDS);
    }

    /// The mark takes `color` through the shares `alphas`, and back.
    fn flash(&self, color: Rgb, alphas: &[f64], seconds: f64) {
        let line = self.look.borrow().line;
        let colors: Vec<_> = alphas
            .iter()
            .map(|&share| color_object(&cg(mix(line, color, share), 1.0)))
            .collect();
        let parts = [keyframes(ns_string!("strokeColor"), &colors, seconds)];
        let flash = CAAnimationGroup::animation();
        flash.setAnimations(Some(&NSArray::from_retained_slice(&parts)));
        flash.setDuration(seconds);
        self.mark
            .addAnimation_forKey(&flash, Some(ns_string!("flash")));
    }

    /// The count of one-shot motions that still play.
    pub(crate) fn motions(&self) -> usize {
        self.motions.get()
    }

    /// Draws one frame of a motion as still values, for snapshots: no
    /// animation runs offscreen. An offscreen draw skips the opacity of a
    /// layer, so the colors hold it. The stand-in's figure throbs as the
    /// button's would.
    pub(crate) fn pose(&self, frame: &Pose) {
        let side = self.side.get();
        let line = self.look.borrow().line;
        match frame {
            Pose::Shed(emit, p, note) => {
                let hues = self.hues(note.as_deref().map(parts));
                self.beat_packet.pose(&self.flight.get(), *emit, hues, *p);
                self.draw_planet(throb(*p) * emit.throb());
                let (radius, ring_alpha, glow) = landing_of(*emit, *p);
                let colors = self.tint_colors(breath(*p));
                quietly(|| {
                    self.ring
                        .setPath(Some(&ring_path(side, radius * side / 2.0)));
                    self.ring
                        .setStrokeColor(Some(&cg(ring_color(hues.to), ring_alpha)));
                    self.glow.setBackgroundColor(Some(&cg(hues.to, glow)));
                    // SAFETY: a gradient takes an array of CGColor values.
                    unsafe { self.tint.setColors(Some(&colors)) };
                });
            }
            Pose::Settle(p) => {
                let gray = parts(&NSColor::systemGrayColor());
                quietly(|| {
                    self.mark
                        .setStrokeColor(Some(&cg(mix(line, gray, settle(*p)), 1.0)));
                });
            }
        }
    }

    /// Ends every pose: the art goes back to rest.
    pub(crate) fn clear_poses(&self) {
        self.rest();
        self.restart();
    }
}
