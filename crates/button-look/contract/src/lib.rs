//! The public contract of the `button-look` module.
//!
//! Other modules use only this crate. It holds plain data types and the
//! traits that the module offers, with no I/O and no `serde` derives.
//!
//! A *look* is everything that the floating button shows: its glyph, its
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
    /// The SF Symbol on the button.
    pub glyph: Glyph,
    /// The colors of the glass, the hover fill and the glyph.
    pub palette: Palette,
    /// The opacity and scale of the button at rest and on hover.
    pub material: Material,
    /// The springs, the effect and the loops that move the button on hover.
    pub animation: Animation,
    /// The soft color field under the glyph, in its 3 modes.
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
    /// contrast to the hover glyph is at least 3:1.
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

/// The SF Symbol on the button.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    /// The full SF Symbol name, such as `leaf` or `leaf.fill`. It ends with
    /// `.fill` when `filled` is true. If the system has no symbol with this
    /// name, draw `sparkles`.
    pub symbol: &'static str,
    /// True if `symbol` is the filled variant.
    pub filled: bool,
    /// The stroke weight of the symbol.
    pub weight: SymbolWeight,
    /// How the symbol uses the palette colors.
    pub rendering: SymbolRendering,
    /// The symbol scale relative to the button size.
    pub scale: SymbolScale,
    /// A soft shape behind the glyph. The generator always sets it.
    pub aura: Option<Aura>,
}

/// The stroke weight of an SF Symbol, from the thinnest to the heaviest.
/// The generator uses only `Regular` to `Heavy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymbolWeight {
    /// `NSFont.Weight.ultraLight`.
    UltraLight,
    /// `NSFont.Weight.thin`.
    Thin,
    /// `NSFont.Weight.light`.
    Light,
    /// `NSFont.Weight.regular`.
    Regular,
    /// `NSFont.Weight.medium`.
    Medium,
    /// `NSFont.Weight.semibold`.
    Semibold,
    /// `NSFont.Weight.bold`.
    Bold,
    /// `NSFont.Weight.heavy`.
    Heavy,
    /// `NSFont.Weight.black`.
    Black,
}

/// How an SF Symbol uses colors. The generator never uses `Multicolor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymbolRendering {
    /// One color: the glyph color of the current state.
    Monochrome,
    /// One color in several opacities.
    Hierarchical,
    /// The glyph color, then the stops of the current state, in layer order.
    Palette,
    /// The symbol's own colors.
    Multicolor,
}

/// The size of the symbol relative to the button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymbolScale {
    /// `NSImage.SymbolScale.small`.
    Small,
    /// `NSImage.SymbolScale.medium`.
    Medium,
    /// `NSImage.SymbolScale.large`.
    Large,
}

/// A soft superformula shape behind the glyph.
///
/// The radius at angle `t` is
/// `(|cos(m t / 4)|^n2 + |sin(m t / 4)|^n2)^(-1 / n1)`, with `a = b = 1`
/// and `n3 = n2`. The ranges keep the shape round, with no spikes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aura {
    /// The symmetry `m`: the number of lobes, 3 to 8.
    pub symmetry: u8,
    /// The exponent `n1`, 6 to 12.
    pub n1: f64,
    /// The exponents `n2` and `n3`, which are equal, 2 to 4.
    pub n2: f64,
    /// The opacity of the shape over the glass, 0.08 to 0.14.
    pub opacity: f64,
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
    /// The glyph color at rest: white, at alpha 1. The glass behind it is
    /// clear, so `glyph_shadow` gives it contrast on any desktop.
    pub glyph_rest: Color,
    /// The soft shadow under the glyph at rest. Draw no shadow on hover.
    pub glyph_shadow: Shadow,
    /// The glyph color on hover. Its contrast to each of 7 gradient
    /// samples of the hover stops is at least 3:1.
    pub glyph_hover: Color,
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
/// the springs, the symbol effect and the loops.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Animation {
    /// The spring from rest to hover.
    pub hover_in: Spring,
    /// The spring from hover back to rest.
    pub hover_out: Spring,
    /// The SF Symbol effect that plays once when hover starts.
    pub symbol_effect: SymbolEffect,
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

/// An SF Symbol effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymbolEffect {
    /// `NSSymbolBounceEffect`.
    Bounce,
    /// `NSSymbolPulseEffect`.
    Pulse,
    /// `NSSymbolWiggleEffect`.
    Wiggle,
    /// `NSSymbolBreatheEffect`.
    Breathe,
    /// `NSSymbolScaleEffect`.
    Scale,
    /// `NSSymbolVariableColorEffect`.
    VariableColor,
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
    /// Rotate the glyph by ± `amplitude` degrees, 4 to 10.
    Wobble,
    /// Move the glyph on a circle of radius `amplitude` points, 1 to 3.
    Orbit,
    /// Scale the button by 1 ± `amplitude`, 0.02 to 0.06.
    Pulse,
    /// Turn the hue of every hover stop by ± `amplitude` degrees, at most
    /// 40. Draw it with the frames of `button_look::hue_drift_frames`, each
    /// through `button_look::gradient_colors`. The glyph contrast is at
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
