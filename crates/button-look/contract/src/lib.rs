//! The public contract of the `button-look` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.
//!
//! A *look* is everything that the floating button shows: its figure, its
//! colors, its glass and its motion. Each click that starts listening gets
//! a new look. No two serials below `button_look::LOOK_COUNT` give the same
//! look.

#![forbid(unsafe_code)]

use core::fmt;

/// The full look of the button for one start of listening.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ButtonLook {
    /// The number of the start of listening that made this look. It starts
    /// at 0.
    pub serial: u64,
    /// The abstract figure on the button.
    pub figure: Figure,
    /// The colors of the glass, the hover fill and the figure line.
    pub palette: Palette,
    /// The opacity and scale of the button at rest and on hover.
    pub material: Material,
    /// The springs, the effect and the loops that move the button on hover.
    pub animation: Animation,
    /// The soft color field under the figure, in its 3 modes.
    pub aurora: Aurora,
}

/// The number of blobs in an aurora.
pub const AURORA_BLOBS: usize = 4;

/// A soft color field: blobs that blend into each other inside the
/// circle. It has 3 modes, one for each state of the button.
///
/// - Idle: the blobs drift very slowly on their paths, at a low frame
///   rate, so the field looks alive and costs almost nothing.
/// - Hover: the blobs drift faster, breathe, and the field turns.
/// - Listening: the blobs gather near the center and swirl fast. The
///   sound level makes the whole field swell.
///
/// If the user turns on Reduce Motion, the field holds still in every
/// mode, and the sound level does not move it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aurora {
    /// The blobs, from the bottom one to the top one.
    pub blobs: [Blob; AURORA_BLOBS],
    /// The time of one full turn of the field on hover, 24 to 48 seconds.
    pub turn_period_s: f64,
    /// True if the field turns clockwise.
    pub clockwise: bool,
    /// The share of its rest distance that each blob keeps from the
    /// center while listening, 0.3 to 0.55.
    pub gather: f64,
    /// The time of one full turn of the field while listening, 5 to 9
    /// seconds.
    pub listen_turn_period_s: f64,
}

/// One blob of an aurora: a radial gradient from its color to clear.
///
/// Lengths are shares of the circle radius, and positions are from the
/// circle center, with y up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blob {
    /// The color at rest, near the rest stops.
    pub rest: Color,
    /// The color on hover and while listening, near the hover stops. Its
    /// contrast to the hover line color is at least 3:1.
    pub hover: Color,
    /// The opacity at the blob center, 0.6 to 0.95.
    pub opacity: f64,
    /// The blob radius, 0.6 to 1.0.
    pub radius: f64,
    /// The rest position, `(x, y)`, at most 0.7 from the center.
    pub center: (f64, f64),
    /// The drift on hover. Idle uses the same path, slower and smaller.
    pub drift: Drift,
}

/// A Lissajous path that a blob moves on, from its rest position.
///
/// `x = amplitude * (sin(x_turns * t + phase) - sin(phase))` and
/// `y = amplitude * sin(y_turns * t)`, with `t` from 0 to a full turn
/// over one period. It starts and ends at the rest position, so the
/// drift starts with no jump.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drift {
    /// How far the blob moves from its rest position, 0.15 to 0.4.
    pub amplitude: f64,
    /// The turns on x in one period: 1 to 3.
    pub x_turns: u8,
    /// The turns on y in one period: 1 to 3.
    pub y_turns: u8,
    /// The x phase in degrees, 0 up to 360.
    pub phase_deg: f64,
    /// The length of one path, 7 to 14 seconds.
    pub period_s: f64,
    /// How much the blob grows and shrinks: its scale is 1 ± `breath`,
    /// 0.05 to 0.15.
    pub breath: f64,
    /// The length of one breath, 4 to 9 seconds.
    pub breath_period_s: f64,
}

/// The abstract figure in the middle of the button: one curve from a
/// small formula, drawn as a line, with a faint echo.
///
/// - Idle: the figure morphs a small part of the way between the 2 shapes
///   of its curve, very slowly, at a low frame rate.
/// - Hover: it melts again and again into a new figure of another family,
///   from `button_look::next_figure`, and a short bright comet runs along
///   it.
/// - Listening: the shape on screen at the click freezes for the whole
///   session. The comet runs on it, it turns, and the sound level makes it
///   swell. When listening ends, the figure goes back to idle.
///
/// If the user turns on Reduce Motion, the figure holds still in every
/// mode, and the sound level does not move it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Figure {
    /// The curve and the 2 shapes that it morphs between.
    pub curve: Curve,
    /// The line width as a share of the circle radius, 0.05 to 0.08.
    pub line_width: f64,
    /// The time of one idle morph there and back, before the idle pace,
    /// 3 to 7 seconds. One hover step takes 0.75 of it.
    pub morph_period_s: f64,
    /// The share of the curve that the comet covers, 0.06 to 0.15.
    pub comet: f64,
    /// How far the echo lags behind the line, as a share of one morph,
    /// 0.04 to 0.12.
    pub echo_lag: f64,
}

/// A curve family and its shape. Each `Span` names the parameter that
/// morphs: the figure goes from `from` to `to` and back.
///
/// Every curve is closed. The points come from
/// `button_look::figure_frames`, which scales them into the unit circle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    /// The Gielis superformula with `n1 = n2 = n3 = n`:
    /// `r(t) = (|cos(m t / 4)|^n + |sin(m t / 4)|^n)^(-1 / n)`, with
    /// `m = 2 * lobes`. Below `n = 2` it is a star, at 2 a circle, and
    /// above 2 a soft polygon.
    Superformula {
        /// The number of lobes or points, 3 to 10.
        lobes: u8,
        /// The exponent `n`, from a soft polygon (2.5 to 6) to a star
        /// (0.35 to 0.9).
        n: Span,
    },
    /// A rose: `r(t) = (1 - depth) + depth * cos(petals / loops * t)`,
    /// with `t` over `loops` full turns.
    Rose {
        /// The numerator of the petal ratio, 3 to 8.
        petals: u8,
        /// The denominator of the petal ratio, 1 to 3. It shares no factor
        /// with `petals`.
        loops: u8,
        /// The petal depth, from a wavy ring (0.15 to 0.5) to a full rose
        /// (0.7 to 1.0).
        depth: Span,
    },
    /// A hypotrochoid, as a spirograph draws: a wheel of radius `wheel`
    /// rolls inside a ring of radius `ring`, and the pen sits `pen *
    /// wheel` from the wheel center.
    Spirograph {
        /// The ring radius, 5 to 9.
        ring: u8,
        /// The wheel radius, 2 to 5. It shares no factor with `ring`.
        wheel: u8,
        /// The pen distance as a share of the wheel radius, from 0.3 to 0.9
        /// up to 1.0 to 1.6.
        pen: Span,
    },
    /// A Lissajous curve: `x = sin(x_turns * t + phase)`,
    /// `y = sin(y_turns * t)`. A phase that moves makes it look as if it
    /// turns in space.
    Lissajous {
        /// The turns on x, 1 to 5.
        x_turns: u8,
        /// The turns on y, 2 to 6. It shares no factor with `x_turns`.
        y_turns: u8,
        /// The phase in degrees: from 0 to 78.75, up 45 to 180 more.
        phase_deg: Span,
    },
}

/// The 2 ends of a parameter that morphs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    /// The value at rest, where each morph starts.
    pub from: f64,
    /// The value at the far end of the morph.
    pub to: f64,
}

impl Curve {
    /// The family name, for assistive apps and logs.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Superformula { .. } => "superformula",
            Self::Rose { .. } => "rose",
            Self::Spirograph { .. } => "spirograph",
            Self::Lissajous { .. } => "lissajous",
        }
    }
}

/// A color in `OKLCH`, the perceptual color space, with its sRGB value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    /// The `OKLCH` coordinates that the generator chose.
    pub oklch: Oklch,
    /// The same color in gamma-encoded sRGB. It is always in gamut.
    pub srgb: Srgb,
}

/// `OKLCH` coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Oklch {
    /// The perceptual lightness, 0 to 1.
    pub l: f64,
    /// The chroma, 0 to about 0.37.
    pub c: f64,
    /// The hue angle in degrees, 0 up to 360.
    pub h: f64,
}

/// Gamma-encoded sRGB, each channel 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Srgb {
    /// Red.
    pub r: f64,
    /// Green.
    pub g: f64,
    /// Blue.
    pub b: f64,
}

/// The color harmony of the gradient stops. In each one the 3 hues turn
/// the same way from the base hue, and the sweep stays under 100 degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Harmony {
    /// Nearly one hue: steps of 3 to 8 degrees, with more lightness change.
    Tonal,
    /// Neighbour hues: steps of 12 to 26 degrees.
    Analogous,
    /// A wider sweep: steps of 32 to 46 degrees, at a lower chroma.
    Wide,
}

/// The colors of the button.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// The rule that placed the stop hues.
    pub harmony: Harmony,
    /// The 3 gradient stops of the glass tint at rest, in gradient order.
    /// Draw them with the alpha `Material::rest_tint_alpha`, through the
    /// samples of `button_look::gradient_colors`.
    pub rest_stops: [Color; 3],
    /// The 3 gradient stops of the opaque fill on hover, in gradient order.
    /// Draw them through the samples of `button_look::gradient_colors`.
    pub hover_stops: [Color; 3],
    /// The direction of the gradient in degrees, 0 up to 360.
    pub gradient_angle_deg: f64,
    /// The figure line color at rest: white, at alpha 1. The glass behind
    /// it is clear, so `line_shadow` gives it contrast on any desktop.
    pub line_rest: Color,
    /// The soft shadow under the figure at rest. Draw no shadow on hover.
    pub line_shadow: Shadow,
    /// The figure line color on hover. Its contrast to each of 7 gradient
    /// samples of the hover stops is at least 3:1.
    pub line_hover: Color,
}

/// A soft drop shadow, as `CALayer` shadow values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    /// The shadow color: a dark ink of the base hue.
    pub color: Color,
    /// The shadow opacity, 0 to 1.
    pub alpha: f64,
    /// The blur radius in points.
    pub radius_pt: f64,
    /// The vertical offset in points. A negative value moves the shadow
    /// down, as in `AppKit` layer coordinates.
    pub offset_y_pt: f64,
}

/// The glass of the button.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    /// The alpha of the tint over the glass at rest, 0.18 to 0.30.
    pub rest_tint_alpha: f64,
    /// The opacity of the fill on hover. It is 1: fully opaque.
    pub hover_opacity: f64,
    /// The scale of the button on hover, 1.04 to 1.10.
    pub hover_scale: f64,
}

/// The motion of the button.
///
/// If the user turns on Reduce Motion, use only a 0.2 s crossfade. Ignore
/// the springs and the loops.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Animation {
    /// The spring from rest to hover.
    pub hover_in: Spring,
    /// The spring from hover back to rest.
    pub hover_out: Spring,
    /// The first loop, which runs while the pointer is on the button.
    pub primary: Loop,
    /// A second loop of another kind, in 2 of 3 looks, or none.
    pub secondary: Option<Loop>,
}

/// A spring, in both the `SwiftUI` and the Core Animation terms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    /// The perceptual duration in seconds.
    pub response_s: f64,
    /// The bounce, 0 (no overshoot) to 0.25.
    pub bounce: f64,
    /// The `CASpringAnimation` stiffness for a mass of 1.
    pub stiffness: f64,
    /// The `CASpringAnimation` damping for a mass of 1.
    pub damping: f64,
}

/// A repeating motion while the pointer is on the button.
///
/// Every loop runs back and forth (autoreverse) with an ease-in-out curve.
/// One `period_s` is one full cycle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loop {
    /// What the loop moves. It also sets the unit of `amplitude`.
    pub kind: LoopKind,
    /// How far the loop moves, in the unit that `kind` names.
    pub amplitude: f64,
    /// The length of one cycle in seconds. It is never below 1.2 s.
    pub period_s: f64,
}

/// What a loop moves, and the unit of its amplitude.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoopKind {
    /// Rotate the figure by ± `amplitude` degrees, 4 to 10.
    Wobble,
    /// Move the figure on a circle of radius `amplitude` points, 1 to 3.
    Orbit,
    /// Scale the button by 1 ± `amplitude`, 0.02 to 0.06.
    Pulse,
    /// Turn the hue of every hover stop by ± `amplitude` degrees, at most
    /// 40. Draw it with the frames of `button_look::hue_drift_frames`, each
    /// through `button_look::gradient_colors`. The line contrast is at
    /// least 3:1 at each frame.
    HueDrift,
    /// Turn the gradient direction by ± `amplitude` degrees, 30 to 90.
    GradientSway,
}

/// The secret of one installation. It makes the order of looks different on
/// every Mac.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LookKey(pub [u32; 4]);

/// The store of the look counter and the key.
pub trait LookLedger {
    /// The key of this installation. It never changes.
    fn key(&self) -> LookKey;

    /// Return the next serial and store the one after it.
    ///
    /// It stores the new counter before it returns, so it never gives a
    /// serial twice, even after a crash.
    ///
    /// # Errors
    ///
    /// Returns `LedgerError::InUse` if another process holds the ledger,
    /// `LedgerError::Exhausted` if every serial is used, or
    /// `LedgerError::Failed` if it cannot store the counter.
    fn take_next(&mut self) -> Result<u64, LedgerError>;
}

/// The ledger could not give a serial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerError {
    /// Another app process holds the ledger. Only one process may give
    /// serials, or 2 clicks would share one.
    InUse,
    /// Every serial with a unique look is used.
    Exhausted,
    /// The ledger cannot read or store its state. The message is for a
    /// person.
    Failed(String),
}

impl LedgerError {
    /// Make a `Failed` error with a message for a person.
    pub fn new(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }
}

impl fmt::Display for LedgerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InUse => f.write_str("another copy of the app holds the look ledger"),
            Self::Exhausted => f.write_str("every serial with a unique look is used"),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for LedgerError {}

/// A throb of the figure: it swells and its line grows bolder for a
/// moment, then settles. Times are on the clock of Core Animation
/// (`CACurrentMediaTime`), so another window can play in step with it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Throb {
    /// A throb at each beat from `begin`, every `every` seconds, until the
    /// next `Repeat` or `Stop`.
    Repeat {
        /// The time of the first throb's start.
        begin: f64,
        /// The seconds from one throb to the next.
        every: f64,
        /// The seconds to the throb's peak.
        rise: f64,
        /// The seconds from the peak back to rest.
        fall: f64,
        /// How hard, 0 to 1.
        strength: f64,
    },
    /// One throb from `begin`, over any repeating ones.
    Once {
        /// The time of its start.
        begin: f64,
        /// The seconds to its peak.
        rise: f64,
        /// The seconds from the peak back to rest.
        fall: f64,
        /// How hard, 0 to 1.
        strength: f64,
    },
    /// No more repeating throbs.
    Stop,
}

#[cfg(test)]
mod tests {
    use super::LedgerError;

    #[test]
    fn ledger_error_shows_its_message() {
        assert_eq!(
            LedgerError::new("disk full").to_string(),
            "disk full",
            "the message must pass through"
        );
        assert!(
            LedgerError::InUse.to_string().contains("another copy"),
            "in use"
        );
        assert!(
            LedgerError::Exhausted.to_string().contains("every serial"),
            "exhausted"
        );
    }
}
