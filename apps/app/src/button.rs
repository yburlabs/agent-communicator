//! The floating Liquid Glass button: a small panel that floats above all
//! windows on every Space.
//!
//! At rest the glass is clear and half transparent. On hover it turns
//! regular, opaque and tinted, scales up with a spring and bounces its
//! symbol. A click shows the next symbol. A drag moves the panel.
#![expect(
    unsafe_code,
    reason = "an NSView subclass and the symbol-effect messages have no safe binding"
)]

use core::cell::{Cell, OnceCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSBackingStoreType, NSBitmapImageFileType,
    NSBox, NSBoxType, NSColor, NSEvent, NSFloatingWindowLevel, NSFontWeightSemibold,
    NSGlassEffectView, NSGlassEffectViewStyle, NSImage, NSImageSymbolConfiguration,
    NSImageSymbolScale, NSImageView, NSPanel, NSResponder, NSScreen, NSTitlePosition,
    NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{
    NSDictionary, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSValue, ns_string,
};
use objc2_quartz_core::{
    CALayer, CAMediaTiming, CASpringAnimation, CATransform3D, NSValueCATransform3DAdditions,
};
use objc2_symbols::NSSymbolBounceEffect;

use crate::geometry::{GLASS_INSET, PANEL_SIDE, dragged_origin, is_drag, resting_origin};

/// The SF Symbols that a click steps through until the generator module
/// takes over.
const SYMBOLS: [&str; 6] = [
    "sparkles",
    "star.fill",
    "heart.fill",
    "bolt.fill",
    "leaf.fill",
    "moon.stars.fill",
];
/// The glass alpha at rest: the screen behind shows through.
const REST_ALPHA: f64 = 0.6;
/// The glass scale on hover.
const HOVER_SCALE: f64 = 1.08;
/// The duration of the alpha fade, in seconds.
const FADE_SECONDS: f64 = 0.25;

/// The state of one press of the mouse button.
#[derive(Clone, Copy, Debug)]
struct Press {
    mouse: NSPoint,
    window: NSPoint,
    dragged: bool,
}

/// The views and state that the button view owns.
#[derive(Debug)]
struct Ivars {
    glass: Retained<NSGlassEffectView>,
    symbol: Retained<NSImageView>,
    hovered: Cell<bool>,
    press: Cell<Option<Press>>,
    next_symbol: Cell<usize>,
    /// A solid circle in place of the glass, for snapshots only.
    fill: OnceCell<Retained<NSBox>>,
}

define_class!(
    // SAFETY: NSView has no subclassing rules that this class breaks.
    #[unsafe(super(NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACFloatingButtonView"]
    #[ivars = Ivars]
    #[derive(Debug)]
    struct ButtonView;

    // SAFETY: the selectors and their argument types match NSView and NSResponder.
    impl ButtonView {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<&NSView> {
            let frame = self.frame();
            let inside = point.x >= frame.origin.x
                && point.y >= frame.origin.y
                && point.x < frame.origin.x + frame.size.width
                && point.y < frame.origin.y + frame.size.height;
            inside.then_some(&**self)
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.set_hovered(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.set_hovered(false);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            self.press_at(NSEvent::mouseLocation());
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, _event: &NSEvent) {
            self.drag_to(NSEvent::mouseLocation());
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            self.release();
        }
    }

    // SAFETY: NSObjectProtocol has no required methods.
    unsafe impl NSObjectProtocol for ButtonView {}
);

impl ButtonView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let side = 2.0f64.mul_add(-GLASS_INSET, PANEL_SIDE);
        let glass_frame = NSRect::new(
            NSPoint::new(GLASS_INSET, GLASS_INSET),
            NSSize::new(side, side),
        );
        let glass = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), glass_frame);
        glass.setCornerRadius(side / 2.0);
        glass.setWantsLayer(true);
        let symbol = NSImageView::new(mtm);
        symbol.setSymbolConfiguration(Some(&symbol_configuration()));
        glass.setContentView(Some(&symbol));

        let this = Self::alloc(mtm).set_ivars(Ivars {
            glass,
            symbol,
            hovered: Cell::new(false),
            press: Cell::new(None),
            next_symbol: Cell::new(0),
            fill: OnceCell::new(),
        });
        let bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(PANEL_SIDE, PANEL_SIDE));
        // SAFETY: initWithFrame: is the designated initializer of NSView.
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: bounds] };
        this.addSubview(&this.ivars().glass);
        this.add_tracking_area();
        this.show_next_symbol();
        this.apply_rest_look();
        this
    }

    /// Tracks the mouse over the whole view, also when the app is not active.
    fn add_tracking_area(&self) {
        let options = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        let owner: &AnyObject = self;
        // SAFETY: the owner is this view, which outlives its own tracking area.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                options,
                Some(owner),
                None,
            )
        };
        self.addTrackingArea(&area);
    }

    fn set_hovered(&self, hovered: bool) {
        let ivars = self.ivars();
        if ivars.hovered.replace(hovered) == hovered {
            return;
        }
        if hovered {
            ivars.glass.setStyle(NSGlassEffectViewStyle::Regular);
            ivars
                .glass
                .setTintColor(Some(&NSColor::systemIndigoColor()));
            ivars
                .symbol
                .setContentTintColor(Some(&NSColor::whiteColor()));
            fade_alpha(&ivars.glass, 1.0);
            self.paint_fill();
            self.spring_scale(HOVER_SCALE);
            self.bounce_symbol();
        } else {
            self.apply_rest_look();
            fade_alpha(&ivars.glass, REST_ALPHA);
            self.spring_scale(1.0);
        }
    }

    fn apply_rest_look(&self) {
        let ivars = self.ivars();
        ivars.glass.setStyle(NSGlassEffectViewStyle::Clear);
        ivars.glass.setTintColor(None);
        ivars.glass.setAlphaValue(REST_ALPHA);
        ivars
            .symbol
            .setContentTintColor(Some(&NSColor::labelColor()));
        self.paint_fill();
    }

    /// Hides the glass and puts the symbol on a solid circle. Liquid Glass
    /// does not draw offscreen, so only snapshots need this.
    fn use_solid_fill(&self, mtm: MainThreadMarker) {
        let ivars = self.ivars();
        let fill = NSBox::initWithFrame(NSBox::alloc(mtm), ivars.glass.frame());
        fill.setBoxType(NSBoxType::Custom);
        fill.setTitlePosition(NSTitlePosition::NoTitle);
        fill.setBorderWidth(0.0);
        fill.setCornerRadius(ivars.glass.cornerRadius());
        // The symbol sits above the circle, not in the box, so the box
        // layout cannot move it.
        ivars.symbol.removeFromSuperview();
        // The glass lays out its content view with constraints; a frame
        // needs them off.
        ivars
            .symbol
            .setTranslatesAutoresizingMaskIntoConstraints(true);
        ivars.symbol.setFrame(ivars.glass.frame());
        ivars.glass.removeFromSuperview();
        self.addSubview(&fill);
        self.addSubview(&ivars.symbol);
        if ivars.fill.set(fill).is_ok() {
            self.paint_fill();
        }
    }

    /// Paints the solid circle, if any, in the colors of the current look.
    fn paint_fill(&self) {
        let ivars = self.ivars();
        let Some(fill) = ivars.fill.get() else {
            return;
        };
        if ivars.hovered.get() {
            fill.setFillColor(&NSColor::systemIndigoColor());
        } else {
            // The alpha goes in the color: offscreen drawing skips a view
            // whose alpha is below 1.
            fill.setFillColor(&NSColor::systemGrayColor().colorWithAlphaComponent(REST_ALPHA));
        }
    }

    fn press_at(&self, mouse: NSPoint) {
        let window = self
            .window()
            .map_or(NSPoint::ZERO, |window| window.frame().origin);
        self.ivars().press.set(Some(Press {
            mouse,
            window,
            dragged: false,
        }));
    }

    fn drag_to(&self, mouse: NSPoint) {
        let Some(mut press) = self.ivars().press.get() else {
            return;
        };
        press.dragged |= is_drag(press.mouse, mouse);
        if press.dragged
            && let Some(window) = self.window()
        {
            window.setFrameOrigin(dragged_origin(press.window, press.mouse, mouse));
        }
        self.ivars().press.set(Some(press));
    }

    fn release(&self) {
        if let Some(press) = self.ivars().press.take()
            && !press.dragged
        {
            self.show_next_symbol();
            self.bounce_symbol();
        }
    }

    fn show_next_symbol(&self) {
        let ivars = self.ivars();
        let index = ivars.next_symbol.get() % SYMBOLS.len();
        ivars.next_symbol.set(index + 1);
        let name = SYMBOLS.get(index).copied().unwrap_or("sparkles");
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(name),
            None,
        );
        ivars.symbol.setImage(image.as_deref());
    }

    fn symbol_name(&self) -> String {
        let count = SYMBOLS.len();
        let index = (self.ivars().next_symbol.get() + count - 1) % count;
        SYMBOLS.get(index).copied().unwrap_or_default().to_owned()
    }

    fn bounce_symbol(&self) {
        // SAFETY: bounceUpEffect is a class method with no arguments.
        let effect = unsafe { NSSymbolBounceEffect::bounceUpEffect() };
        // SAFETY: addSymbolEffect: takes an NSSymbolEffect, and objc2-app-kit 0.3.2 does not bind it.
        let () = unsafe { msg_send![&*self.ivars().symbol, addSymbolEffect: &*effect] };
    }

    fn spring_scale(&self, scale: f64) {
        let Some(layer) = self.ivars().glass.layer() else {
            return;
        };
        let bounds = self.ivars().glass.bounds();
        let target = scale_about_center(bounds.size, scale);
        // SAFETY: the presentation layer is a read-only copy of what is on screen now.
        let shown = unsafe { layer.presentationLayer() };
        // Start from the shown transform, so a new hover never jumps.
        let from = shown.map_or_else(|| layer.transform(), |shown| shown.transform());
        spring(&layer, from, target);
    }
}

/// Builds the symbol size and weight for the glass circle.
fn symbol_configuration() -> Retained<NSImageSymbolConfiguration> {
    // SAFETY: NSFontWeightSemibold is a constant that AppKit sets at load time.
    let weight = unsafe { NSFontWeightSemibold };
    NSImageSymbolConfiguration::configurationWithPointSize_weight_scale(
        24.0,
        weight,
        NSImageSymbolScale::Large,
    )
}

/// Fades the alpha of `view` to `alpha`.
fn fade_alpha(view: &NSView, alpha: f64) {
    NSAnimationContext::beginGrouping();
    NSAnimationContext::currentContext().setDuration(FADE_SECONDS);
    view.animator().setAlphaValue(alpha);
    NSAnimationContext::endGrouping();
}

/// A view layer has its anchor at the bottom-left, so the scale moves the
/// center there, scales, and moves it back.
fn scale_about_center(size: NSSize, scale: f64) -> CATransform3D {
    let (x, y) = (size.width / 2.0, size.height / 2.0);
    CATransform3D::new_translation(-x, -y, 0.0)
        .concat(CATransform3D::new_scale(scale, scale, 1.0))
        .concat(CATransform3D::new_translation(x, y, 0.0))
}

/// Animates the layer transform from `from` to `to` with a soft spring.
fn spring(layer: &CALayer, from: CATransform3D, to: CATransform3D) {
    let animation = CASpringAnimation::animationWithKeyPath(Some(ns_string!("transform")));
    animation.setMass(1.0);
    animation.setStiffness(260.0);
    animation.setDamping(14.0);
    animation.setDuration(animation.settlingDuration());
    // SAFETY: valueWithCATransform3D: boxes a plain struct.
    let (from, to_value) = unsafe {
        (
            NSValue::valueWithCATransform3D(from),
            NSValue::valueWithCATransform3D(to),
        )
    };
    // SAFETY: a transform animation takes an NSValue that boxes a CATransform3D.
    unsafe { animation.setFromValue(Some(&from)) };
    // SAFETY: as above, for the end value.
    unsafe { animation.setToValue(Some(&to_value)) };
    layer.setTransform(to);
    layer.addAnimation_forKey(&animation, Some(ns_string!("hover-scale")));
}

/// The floating button: a borderless panel that holds one glass circle.
#[derive(Debug)]
pub struct FloatingButton {
    panel: Retained<NSPanel>,
    view: Retained<ButtonView>,
}

impl FloatingButton {
    /// Builds the panel near the bottom-right corner of the main screen. It
    /// stays hidden until [`Self::show`].
    #[must_use]
    pub fn new(mtm: MainThreadMarker) -> Self {
        let visible =
            NSScreen::mainScreen(mtm).map_or(NSRect::ZERO, |screen| screen.visibleFrame());
        let frame = NSRect::new(resting_origin(visible), NSSize::new(PANEL_SIDE, PANEL_SIDE));
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            frame,
            style,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: this struct owns the panel, so AppKit must not free it on close.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false);
        panel.setLevel(NSFloatingWindowLevel);
        panel.setFloatingPanel(true);
        panel.setBecomesKeyOnlyIfNeeded(true);
        panel.setHidesOnDeactivate(false);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        let view = ButtonView::new(mtm);
        panel.setContentView(Some(&view));
        Self { panel, view }
    }

    /// Shows the panel above other windows, without activating the app.
    pub fn show(&self) {
        self.panel.orderFrontRegardless();
    }

    /// Tells if the panel is on screen.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.panel.isVisible()
    }

    /// Gives the panel frame in screen points.
    #[must_use]
    pub fn frame(&self) -> NSRect {
        self.panel.frame()
    }

    /// Sets the hover look, as when the mouse enters or leaves the button.
    pub fn set_hovered(&self, hovered: bool) {
        self.view.set_hovered(hovered);
    }

    /// Tells if the button shows its hover look.
    #[must_use]
    pub fn is_hovered(&self) -> bool {
        self.view.ivars().hovered.get()
    }

    /// Tells if the glass uses the regular, opaque style.
    #[must_use]
    pub fn is_glass_regular(&self) -> bool {
        self.view.ivars().glass.style() == NSGlassEffectViewStyle::Regular
    }

    /// Gives the alpha that the glass fades to.
    #[must_use]
    pub fn glass_alpha(&self) -> f64 {
        self.view.ivars().glass.alphaValue()
    }

    /// Gives the name of the SF Symbol on the button.
    #[must_use]
    pub fn symbol_name(&self) -> String {
        self.view.symbol_name()
    }

    /// Presses the mouse button at `mouse`, in screen points.
    pub fn press_at(&self, mouse: NSPoint) {
        self.view.press_at(mouse);
    }

    /// Moves the pressed mouse to `mouse`, in screen points.
    pub fn drag_to(&self, mouse: NSPoint) {
        self.view.drag_to(mouse);
    }

    /// Releases the mouse button. A press with no drag is a click.
    pub fn release(&self) {
        self.view.release();
    }

    /// Draws a solid circle in place of the glass, for snapshots only:
    /// Liquid Glass does not draw offscreen.
    pub fn use_solid_fill(&self, mtm: MainThreadMarker) {
        self.view.use_solid_fill(mtm);
    }

    /// Draws the panel content offscreen and encodes it as a PNG.
    #[must_use]
    pub fn render_png(&self) -> Option<Vec<u8>> {
        let bounds = self.view.bounds();
        let bitmap = self.view.bitmapImageRepForCachingDisplayInRect(bounds)?;
        self.view
            .cacheDisplayInRect_toBitmapImageRep(bounds, &bitmap);
        let properties = NSDictionary::new();
        // SAFETY: an empty property dictionary is valid for every file type.
        let data = unsafe {
            bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties)
        }?;
        Some(data.to_vec())
    }
}
