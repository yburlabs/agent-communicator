//! The floating Liquid Glass button: a small panel that floats above all
//! windows on every Space and draws one `ButtonLook`.
//!
//! The middle of the button holds an abstract figure: a curve from a small
//! formula. At rest the glass is clear and half transparent, with the rest
//! stops and a slow aurora as a faint tint, and the figure morphs a little.
//! On hover the glass turns regular, fades to the opaque hover stops and
//! scales with a spring; the loops run, the aurora flows, a comet runs along
//! the figure, and the figure melts into a new one of another family again
//! and again. A click fires a particle burst, shows the next look and starts
//! listening: the figure on screen freezes, turns and swells with the sound.
//! Reduce Motion leaves only 0.2 s crossfades. A drag moves the panel. A
//! right-click opens a menu.
#![expect(
    unsafe_code,
    reason = "an NSView subclass, its menu and its init have no safe binding"
)]

use core::cell::{Cell, OnceCell, RefCell};

use block2::RcBlock;
use button_look_contract::{ButtonLook, Throb};
use objc2::Message as _;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::runtime::ProtocolObject;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityButtonRole, NSAccessibilityWindowRole,
    NSAnimatablePropertyContainer, NSAnimationContext,
    NSApplicationDidChangeScreenParametersNotification, NSBackingStoreType, NSBitmapImageFileType,
    NSBox, NSBoxType, NSColor, NSControlStateValueOn, NSEvent, NSEventModifierFlags,
    NSFloatingWindowLevel, NSGlassEffectView, NSGlassEffectViewStyle, NSMenu, NSMenuDelegate,
    NSPanel, NSResponder, NSScreen, NSTitlePosition, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSWindowCollectionBehavior, NSWindowDidChangeScreenNotification, NSWindowDidMoveNotification,
    NSWindowOrderingMode, NSWindowStyleMask, NSWorkspace,
    NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceSessionDidResignActiveNotification,
};
use objc2_core_foundation::CGPoint;
use objc2_foundation::{
    NSDictionary, NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSNumber,
    NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSTimer, ns_string,
};
use objc2_quartz_core::{CAGradientLayer, CALayer, CATransform3D};

use super::LookSource;
use super::action_menu::{self, ActionMenu, ActionTarget};
use super::aurora::{AuroraLayers, Mode, Placement};
use super::choice_menu::{self, ChoiceMenu, ChoiceTarget};
use super::command_menu::{self, CommandItem, CommandTarget};
use super::edge::LiveEdge;
use super::figure::FigureLayers;
use super::geometry::{
    GLASS_INSET, GLASS_SIDE, PANEL_SIDE, dragged_origin, is_drag, resting_origin,
};
use super::menu::{add_check_for_updates, context_menu};
use super::notes_menu::{self, NotesMenu, NotesTarget, add_items};
use super::render::{
    Burst, LoopTargets, animation_keys, burst, burst_size, fade_opacity, gradient_layer, jump_to,
    paint_gradient, paint_shadow, scale_about_center, shown_transform, spring_to, start_loop,
    stop_loops_from_shown,
};
use super::style::burst_shape;
use super::text_menu::{self, TextMenu, TextTarget};
use super::toggle_menu::{self, ToggleMenu, ToggleTarget, add_item};
use super::trace;
use super::updater::Updates;

/// The panel title, for assistive apps and window lists. It stays hidden.
const PANEL_TITLE: &str = "AgentCommunicator";
/// What assistive apps call the button, before the figure name.
const ACCESSIBILITY_LABEL: &str = "Magic button";

/// The glass alpha at rest: the screen behind shows through.
const REST_ALPHA: f64 = 0.6;
/// The fade time of the tint and the gradient, in seconds.
const FADE_SECONDS: f64 = 0.25;
/// The crossfade time when Reduce Motion is on, in seconds.
const REDUCED_FADE_SECONDS: f64 = 0.2;

/// The code that hears when listening starts (`true`) or ends (`false`).
#[derive(Default)]
struct ListenHook(RefCell<Option<Listener>>);

/// Tells another module when the pointer comes onto the button or leaves
/// it, with the frame of the glass circle on the screen.
#[derive(Default)]
struct HoverHook(RefCell<Option<Hovered>>);

/// Tells another module where the glass circle is, after each move.
#[derive(Default)]
struct MoveHook(RefCell<Option<Moved>>);

/// The code that a [`MoveHook`] calls.
type Moved = Box<dyn Fn(NSRect)>;

impl core::fmt::Debug for MoveHook {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("MoveHook")
    }
}

/// Tells another module the look that the button shows now.
#[derive(Default)]
struct LookHook(RefCell<Option<Looked>>);

/// The code that a [`LookHook`] calls.
type Looked = Box<dyn Fn(ButtonLook)>;

impl core::fmt::Debug for LookHook {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("LookHook")
    }
}

/// The glass circle inside the panel frame `panel`, on the screen.
fn glass_in(panel: NSRect) -> NSRect {
    NSRect::new(
        NSPoint::new(panel.origin.x + GLASS_INSET, panel.origin.y + GLASS_INSET),
        NSSize::new(GLASS_SIDE, GLASS_SIDE),
    )
}

/// The code that a [`HoverHook`] calls.
type Hovered = Box<dyn Fn(bool, NSRect)>;

impl core::fmt::Debug for HoverHook {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("HoverHook")
    }
}

/// The code that a [`ListenHook`] calls.
type Listener = Box<dyn Fn(bool)>;

/// The code that gives the sound level, from 0 to 1.
type LevelSource = Box<dyn Fn() -> f32>;

/// The code that gives the sound level, if there is any.
#[derive(Default)]
struct LevelHook(RefCell<Option<LevelSource>>);

impl core::fmt::Debug for LevelHook {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(if self.0.borrow().is_some() {
            "LevelHook(set)"
        } else {
            "LevelHook(none)"
        })
    }
}

/// How often the button reads the sound level while it listens, in seconds.
const LEVEL_INTERVAL_SECONDS: f64 = 1.0 / 30.0;

impl ListenHook {
    fn call(&self, listening: bool) {
        if let Some(hook) = self.0.borrow().as_ref() {
            hook(listening);
        }
    }
}

impl core::fmt::Debug for ListenHook {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(if self.0.borrow().is_some() {
            "ListenHook(set)"
        } else {
            "ListenHook(none)"
        })
    }
}

/// The state of one press of the mouse button.
#[derive(Clone, Copy, Debug)]
struct Press {
    mouse: NSPoint,
    window: NSPoint,
    dragged: bool,
}

/// The views, layers and state that the button view owns.
#[derive(Debug)]
struct Ivars {
    /// Holds the glass and the figure, so the hover spring scales both,
    /// while only the glass dims at rest.
    stage: Retained<NSView>,
    glass: Retained<NSGlassEffectView>,
    content: Retained<NSView>,
    /// The view above the glass that holds the figure. The loops move it.
    shape: Retained<NSView>,
    /// The curve and its echo and comet.
    figure: FigureLayers,
    gradient: Retained<CAGradientLayer>,
    /// The soft color blobs inside the gradient.
    aurora: AuroraLayers,
    particles: Retained<CALayer>,
    look: Cell<ButtonLook>,
    source: RefCell<Box<dyn LookSource>>,
    hovered: Cell<bool>,
    /// True from the click that starts listening to the click that ends it.
    listening: Cell<bool>,
    /// Tells another module when listening starts or ends.
    on_listening: ListenHook,
    /// Tells another module when the pointer comes and goes, even while the
    /// button listens.
    on_hover: HoverHook,
    /// Tells another module each new look.
    on_look: LookHook,
    /// Tells another module each move of the button, a drag included.
    on_move: MoveHook,
    /// Gives the sound level while the button listens. It is read about 30 times a second.
    level_source: LevelHook,
    /// The timer that reads `level_source`. It runs only while the button listens.
    level_timer: RefCell<Option<Retained<NSTimer>>>,
    /// The timer that melts the figure into the next one. It runs only on
    /// hover, with Reduce Motion off.
    wander_timer: RefCell<Option<Retained<NSTimer>>>,
    /// The targets of the on/off items in the menu. The items hold them weakly.
    toggle_targets: RefCell<Vec<Retained<ToggleTarget>>>,
    /// The targets of the submenus of actions. The items hold them weakly.
    action_targets: RefCell<Vec<Retained<ActionTarget>>>,
    choice_targets: RefCell<Vec<Retained<ChoiceTarget>>>,
    /// The targets of the command items in the menu. The items hold them weakly.
    command_targets: RefCell<Vec<Retained<CommandTarget>>>,
    /// The targets of the text items. The items hold them weakly.
    text_targets: RefCell<Vec<Retained<TextTarget>>>,
    /// The target of the notes items in the menu. The items hold it weakly.
    notes_target: RefCell<Option<Retained<NotesTarget>>>,
    press: Cell<Option<Press>>,
    /// Overrides the system Reduce Motion setting, for tests.
    reduce_motion: Cell<Option<bool>>,
    /// The living edge of the glass: a mask on the stage.
    edge: LiveEdge,
    /// The edge holds still now, if it was shown.
    edge_still: Cell<Option<bool>>,
    /// Writes every hover, click and look to stderr too.
    trace: Cell<bool>,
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
            let origin = self.frame().origin;
            self.is_on_glass(NSPoint::new(point.x - origin.x, point.y - origin.y)).then_some(&**self)
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            self.hover_at(screen_location(event));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.hover_at(screen_location(event));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.set_hovered(false);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if is_menu_click(event.modifierFlags()) {
                // A control-click opens the menu, as a right-click does, and
                // takes no serial.
                self.rightMouseDown(event);
                return;
            }
            self.press_at(screen_location(event));
        }

        /// The system hides the screen: the pointer can leave unseen, so the
        /// loops stop, and idle CPU stays at 0 %.
        #[unsafe(method(screenWillHide:))]
        fn screen_will_hide(&self, _notification: &NSNotification) {
            self.set_hovered(false);
        }

        /// The panel moved, at each step of a drag too, or it went to
        /// another screen, or the screens changed.
        #[unsafe(method(buttonDidMove:))]
        fn button_did_move(&self, _notification: &NSNotification) {
            let ivars = self.ivars();
            if let (Some(hook), Some(window)) = (ivars.on_move.0.borrow().as_ref(), self.window()) {
                hook(glass_in(window.frame()));
            }
        }

        /// The user turned Reduce Motion on or off: the aurora stops or
        /// starts to move.
        #[unsafe(method(displayOptionsDidChange:))]
        fn display_options_did_change(&self, _notification: &NSNotification) {
            self.show_mode(self.mode(), false);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.drag_to(screen_location(event));
        }

        /// `VoiceOver` and other assistive apps press the button as a click.
        #[unsafe(method(accessibilityPerformPress))]
        fn accessibility_perform_press(&self) -> bool {
            self.click();
            true
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            self.release();
        }
    }

    // SAFETY: NSObjectProtocol has no required methods.
    unsafe impl NSObjectProtocol for ButtonView {}

    // SAFETY: menuDidClose: takes an NSMenu, as NSMenuDelegate declares.
    unsafe impl NSMenuDelegate for ButtonView {
        /// The menu tracks the mouse on its own, so the view misses the
        /// exit: hover follows where the pointer is now.
        #[unsafe(method(menuDidClose:))]
        fn menu_did_close(&self, _menu: &NSMenu) {
            self.hover_at(NSEvent::mouseLocation());
        }
    }
);

/// Gives where `event` happened, in screen points. A real event uses the
/// mouse location; an event with no window, as from the self-test, has its
/// location in screen points already.
fn screen_location(event: &NSEvent) -> NSPoint {
    if event.windowNumber() == 0 {
        event.locationInWindow()
    } else {
        NSEvent::mouseLocation()
    }
}

/// Tells if a left click with `flags` asks for the menu.
const fn is_menu_click(flags: NSEventModifierFlags) -> bool {
    flags.contains(NSEventModifierFlags::Control)
}

/// What the self-test checks after each step.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ButtonState {
    pub(crate) glass_regular: bool,
    pub(crate) glass_alpha: f64,
    /// The opacity of the tint gradient.
    pub(crate) tint_alpha: f64,
    pub(crate) figure_alpha: f64,
    /// The scale of the glass and figure on screen now.
    pub(crate) shown_scale: f64,
    /// The scale that the hover spring goes to.
    pub(crate) model_scale: f64,
    /// How far, in points, the shown scale moves the glass center.
    pub(crate) center_drift: f64,
    /// Tells if the hover spring still runs.
    pub(crate) springing: bool,
    pub(crate) serial: u64,
    /// The family name of the figure on the button now.
    pub(crate) figure: &'static str,
    /// How many times the figure has melted into a next one.
    pub(crate) steps: u64,
    /// Tells if the figure has a path.
    pub(crate) drawn: bool,
    pub(crate) loops: usize,
    /// Idle, hover or listening.
    pub(crate) mode: Mode,
    /// The number of aurora animations that flow now.
    pub(crate) flows: usize,
    /// The number of figure animations that loop now.
    pub(crate) figure_flows: usize,
}

/// Builds the glass circle: a stage with the glass, its tint and the figure.
fn build_glass(mtm: MainThreadMarker) -> Parts {
    let size = NSSize::new(GLASS_SIDE, GLASS_SIDE);
    let bounds = NSRect::new(NSPoint::ZERO, size);
    let stage = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::new(GLASS_INSET, GLASS_INSET), size),
    );
    stage.setWantsLayer(true);
    let glass = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), bounds);
    glass.setCornerRadius(GLASS_SIDE / 2.0);
    let content = NSView::initWithFrame(NSView::alloc(mtm), bounds);
    content.setWantsLayer(true);
    glass.setContentView(Some(&content));
    let shape = NSView::initWithFrame(NSView::alloc(mtm), bounds);
    shape.setWantsLayer(true);
    stage.addSubview(&glass);
    stage.addSubview(&shape);
    Parts {
        stage,
        glass,
        content,
        shape,
    }
}

/// The views of the glass circle: the stage holds the glass, whose content
/// view holds the tint layers, and the figure view above the glass.
struct Parts {
    stage: Retained<NSView>,
    glass: Retained<NSGlassEffectView>,
    content: Retained<NSView>,
    shape: Retained<NSView>,
}

impl ButtonView {
    fn new(mtm: MainThreadMarker, mut source: Box<dyn LookSource>) -> Retained<Self> {
        let Parts {
            stage,
            glass,
            content,
            shape,
        } = build_glass(mtm);
        let size = NSSize::new(GLASS_SIDE, GLASS_SIDE);
        let look = source.first_look();
        let this = Self::alloc(mtm).set_ivars(Ivars {
            stage,
            glass,
            content,
            shape,
            figure: FigureLayers::new(size),
            gradient: gradient_layer(size),
            aurora: AuroraLayers::new(size),
            particles: CALayer::new(),
            look: Cell::new(look),
            source: RefCell::new(source),
            hovered: Cell::new(false),
            listening: Cell::new(false),
            on_listening: ListenHook::default(),
            on_hover: HoverHook::default(),
            on_look: LookHook::default(),
            on_move: MoveHook::default(),
            level_source: LevelHook::default(),
            level_timer: RefCell::new(None),
            wander_timer: RefCell::new(None),
            toggle_targets: RefCell::new(Vec::new()),
            action_targets: RefCell::new(Vec::new()),
            choice_targets: RefCell::new(Vec::new()),
            command_targets: RefCell::new(Vec::new()),
            text_targets: RefCell::new(Vec::new()),
            notes_target: RefCell::new(None),
            press: Cell::new(None),
            reduce_motion: Cell::new(None),
            edge: LiveEdge::new(GLASS_SIDE),
            edge_still: Cell::new(None),
            trace: Cell::new(false),
            fill: OnceCell::new(),
        });
        let bounds = NSRect::new(NSPoint::ZERO, NSSize::new(PANEL_SIDE, PANEL_SIDE));
        // SAFETY: initWithFrame: is the designated initializer of NSView.
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: bounds] };
        this.setWantsLayer(true);
        // One button for assistive apps, such as VoiceOver; its label names
        // the current figure, see `update_label`.
        this.setAccessibilityElement(true);
        // SAFETY: the role constants are strings that AppKit sets at load time.
        this.setAccessibilityRole(Some(unsafe { NSAccessibilityButtonRole }));
        this.addSubview(&this.ivars().stage);
        this.add_layers(bounds);
        this.add_tracking_area();
        let menu = context_menu(mtm);
        menu.setDelegate(Some(ProtocolObject::from_ref(&*this)));
        // SAFETY: `menu` is a valid NSMenu; the view keeps a strong reference
        // to it, so it lives as long as the view.
        unsafe { this.setMenu(Some(&menu)) };
        this.observe_screen();
        this.show_mode(Mode::Idle, false);
        this
    }

    /// Puts the gradient under the figure, and the particles on top.
    fn add_layers(&self, bounds: NSRect) {
        let ivars = self.ivars();
        if let Some(content) = ivars.content.layer() {
            content.insertSublayer_atIndex(&ivars.gradient, 0);
            // The gradient clips the field to the circle and fades it with
            // the tint.
            ivars.gradient.addSublayer(ivars.aurora.field());
        }
        if let Some(shape) = ivars.shape.layer() {
            shape.addSublayer(ivars.figure.root());
        }
        if let Some(stage) = ivars.stage.layer() {
            ivars.edge.clip(&stage);
        }
        ivars.particles.setFrame(bounds);
        if let Some(layer) = self.layer() {
            layer.addSublayer(&ivars.particles);
        }
    }

    /// Tracks the mouse over the whole panel, also when the app is not
    /// active. Hover follows the circle inside it, see [`Self::hover_at`].
    fn add_tracking_area(&self) {
        let options = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::ActiveAlways;
        let owner: &AnyObject = self;
        // SAFETY: the owner is this view, which outlives its own tracking area.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                self.bounds(),
                options,
                Some(owner),
                None,
            )
        };
        self.addTrackingArea(&area);
    }

    /// Stops the hover when the displays sleep, the screen locks or the
    /// user session switches away.
    fn observe_screen(&self) {
        let observer: &AnyObject = self;
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        let distributed = NSDistributedNotificationCenter::defaultCenter();
        // SAFETY: the observer is this view, screenWillHide: takes one
        // NSNotification, and the names are valid. A selector observer needs
        // no removal: the center does not retain it.
        unsafe {
            for name in [
                NSWorkspaceScreensDidSleepNotification,
                NSWorkspaceSessionDidResignActiveNotification,
            ] {
                workspace.addObserver_selector_name_object(
                    observer,
                    sel!(screenWillHide:),
                    Some(name),
                    None,
                );
            }
            workspace.addObserver_selector_name_object(
                observer,
                sel!(displayOptionsDidChange:),
                Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
                None,
            );
            distributed.addObserver_selector_name_object(
                observer,
                sel!(screenWillHide:),
                Some(ns_string!("com.apple.screenIsLocked")),
                None,
            );
        }
    }

    /// Sets the hover from the pointer at `mouse`, in screen points.
    fn hover_at(&self, mouse: NSPoint) {
        let origin = self
            .window()
            .map_or(NSPoint::ZERO, |window| window.frame().origin);
        self.set_hovered(self.is_on_glass(NSPoint::new(mouse.x - origin.x, mouse.y - origin.y)));
    }

    /// Tells if `point`, in view points, is on the glass circle at its
    /// current size: the rest size, or the hover size while hovered.
    fn is_on_glass(&self, point: NSPoint) -> bool {
        let center = PANEL_SIDE / 2.0;
        let ivars = self.ivars();
        let scale = if ivars.hovered.get() {
            ivars.look.get().material.hover_scale.max(1.0)
        } else {
            1.0
        };
        (point.x - center).hypot(point.y - center) <= GLASS_SIDE / 2.0 * scale
    }

    fn reduce_motion(&self) -> bool {
        self.ivars().reduce_motion.get().unwrap_or_else(|| {
            NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
        })
    }

    /// Runs `body` with the layers that the loops move.
    fn with_targets(&self, body: impl FnOnce(&LoopTargets<'_>)) {
        let ivars = self.ivars();
        let (Some(figure), Some(glass)) = (ivars.shape.layer(), ivars.stage.layer()) else {
            return;
        };
        let look = ivars.look.get();
        body(&LoopTargets {
            figure: &figure,
            glass: &glass,
            gradient: &ivars.gradient,
            stops: &look.palette.hover_stops,
            angle: look.palette.gradient_angle_deg,
        });
    }

    /// Starts the figure loops. The figure anchor moves to its center first,
    /// so the loops turn and scale it in place.
    fn start_loops(&self) {
        let look = self.ivars().look.get();
        self.with_targets(|targets| {
            targets.figure.setAnchorPoint(CGPoint::new(0.5, 0.5));
            targets
                .figure
                .setPosition(CGPoint::new(GLASS_SIDE / 2.0, GLASS_SIDE / 2.0));
            start_loop(targets, 0, look.animation.primary);
            if let Some(secondary) = look.animation.secondary {
                start_loop(targets, 1, secondary);
            }
        });
    }

    /// Stops the figure loops from where they are on screen, so nothing
    /// snaps: the figure springs back, or jumps back with `reduce`.
    fn stop_loops_smoothly(&self, reduce: bool) {
        let spring = self.ivars().look.get().animation.hover_out;
        let seconds = if reduce { 0.0 } else { FADE_SECONDS };
        self.with_targets(|targets| {
            stop_loops_from_shown(targets, seconds);
            let rest = CATransform3D::new_scale(1.0, 1.0, 1.0);
            if reduce {
                jump_to(targets.figure, rest);
            } else {
                spring_to(targets.figure, rest, spring);
            }
        });
    }

    /// The mode of the button now. Listening wins over hover.
    fn mode(&self) -> Mode {
        let ivars = self.ivars();
        if ivars.listening.get() {
            Mode::Listening
        } else if ivars.hovered.get() {
            Mode::Hover
        } else {
            Mode::Idle
        }
    }

    fn set_hovered(&self, hovered: bool) {
        let ivars = self.ivars();
        if ivars.hovered.replace(hovered) == hovered {
            return;
        }
        let serial = ivars.look.get().serial;
        let state = if hovered { "hover in" } else { "hover out" };
        trace::detail(&format!("{state}, serial {serial}"), ivars.trace.get());
        if let (Some(hook), Some(window)) = (ivars.on_hover.0.borrow().as_ref(), self.window()) {
            hook(hovered, glass_in(window.frame()));
        }
        // While the button listens, the pointer does not change its look.
        if ivars.listening.get() {
            return;
        }
        let from = if hovered { Mode::Idle } else { Mode::Hover };
        self.show_mode(from, false);
    }

    /// Shows the current mode after the button was in mode `from`. With
    /// `new_look`, the look changed too, so the blobs move even if the mode
    /// stays.
    fn show_mode(&self, from: Mode, new_look: bool) {
        let ivars = self.ivars();
        let mode = self.mode();
        let reduce = self.reduce_motion();
        let fade = if reduce {
            REDUCED_FADE_SECONDS
        } else {
            FADE_SECONDS
        };
        let look = ivars.look.get();
        if ivars.edge_still.get() != Some(reduce) {
            ivars.edge_still.set(Some(reduce));
            ivars.edge.show(reduce);
        }
        if from == Mode::Hover {
            self.stop_loops_smoothly(reduce);
        }
        self.paint_state(fade);
        let active = mode != Mode::Idle;
        let (style, alpha) = if active {
            (NSGlassEffectViewStyle::Regular, 1.0)
        } else {
            (NSGlassEffectViewStyle::Clear, REST_ALPHA)
        };
        ivars.glass.setStyle(style);
        // Fade only when the glass lights up or dims: a fade to the same
        // alpha would race with one that still runs.
        if active == (from != Mode::Idle) {
            ivars.glass.setAlphaValue(alpha);
        } else {
            fade_alpha(&ivars.glass, alpha, fade);
        }
        let (scale, spring) = if active {
            (look.material.hover_scale, look.animation.hover_in)
        } else {
            (1.0, look.animation.hover_out)
        };
        if reduce {
            self.jump_glass(scale);
        } else {
            self.scale_glass(scale, spring);
        }
        let placement = match (reduce, new_look || from != mode) {
            (false, _) => Placement::Spring,
            (true, true) => Placement::Fade(REDUCED_FADE_SECONDS),
            (true, false) => Placement::Jump,
        };
        ivars.aurora.place(&look.aurora, mode, placement);
        if !reduce {
            ivars.aurora.start_flow(&look.aurora, mode);
        }
        ivars
            .figure
            .show(&look.figure, mode, reduce, REDUCED_FADE_SECONDS);
        if mode != Mode::Listening {
            ivars.aurora.swell(0.0, !reduce);
            ivars.figure.swell(0.0, !reduce);
        }
        if mode == Mode::Hover && !reduce {
            self.start_loops();
            self.wander();
            self.start_wander_timer();
        } else {
            self.stop_wander_timer();
        }
        self.update_label();
    }

    /// Melts the figure into the next one, while the pointer is on the
    /// button and Reduce Motion is off.
    fn wander(&self) {
        let ivars = self.ivars();
        if self.mode() != Mode::Hover || self.reduce_motion() {
            return;
        }
        let look = ivars.look.get();
        ivars.figure.wander(&look.figure, look.serial);
        self.update_label();
    }

    /// Starts the hover timer: each tick melts the figure into the next one.
    /// The tick builds one path; Core Animation draws every frame.
    fn start_wander_timer(&self) {
        let ivars = self.ivars();
        if ivars.wander_timer.borrow().is_some() {
            return;
        }
        // The timer holds the block, so the block holds the view only weakly.
        let view = objc2::rc::Weak::from_retained(&self.retain());
        let block = RcBlock::new(move |_timer: core::ptr::NonNull<NSTimer>| {
            if let Some(view) = view.load() {
                view.wander();
            }
        });
        let hop = FigureLayers::hop_seconds(&ivars.look.get().figure);
        // SAFETY: the block takes the timer, as the API says, and it runs on the main
        // thread: this view and its timer live there.
        let timer =
            unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(hop, true, &block) };
        ivars.wander_timer.replace(Some(timer));
    }

    /// Stops the hover timer.
    fn stop_wander_timer(&self) {
        if let Some(timer) = self.ivars().wander_timer.take() {
            timer.invalidate();
        }
    }

    fn scale_glass(&self, scale: f64, spring: button_look_contract::Spring) {
        if let Some(layer) = self.ivars().stage.layer() {
            spring_to(
                &layer,
                scale_about_center(self.ivars().glass.bounds().size, scale),
                spring,
            );
        }
    }

    fn jump_glass(&self, scale: f64) {
        if let Some(layer) = self.ivars().stage.layer() {
            jump_to(
                &layer,
                scale_about_center(self.ivars().glass.bounds().size, scale),
            );
        }
    }

    /// Paints the colors of the current mode: the gradient stops and
    /// opacity, the aurora and the figure color. It fades
    /// in `seconds`, or changes at once with 0.
    fn paint_state(&self, seconds: f64) {
        let ivars = self.ivars();
        let look = ivars.look.get();
        let palette = look.palette;
        let mode = self.mode();
        let active = mode != Mode::Idle;
        let (stops, opacity_value, line) = if active {
            (
                palette.hover_stops,
                look.material.hover_opacity,
                palette.line_hover,
            )
        } else {
            (
                palette.rest_stops,
                look.material.rest_tint_alpha,
                palette.line_rest,
            )
        };
        paint_gradient(&ivars.gradient, &stops, palette.gradient_angle_deg, seconds);
        ivars.aurora.paint(&look.aurora, mode, seconds);
        if seconds > 0.0 {
            fade_opacity(&ivars.gradient, opacity(opacity_value), seconds);
        } else {
            ivars.gradient.setOpacity(opacity(opacity_value));
        }
        ivars.figure.paint(&look.figure, line.srgb, seconds);
        if let Some(layer) = ivars.shape.layer() {
            // The shadow lifts the white line off a light background at rest.
            paint_shadow(&layer, palette.line_shadow, !active, seconds);
        }
        self.paint_fill();
    }

    /// Names the button, its state and its figure for assistive apps.
    fn update_label(&self) {
        let ivars = self.ivars();
        let state = if ivars.listening.get() {
            "listening, "
        } else {
            ""
        };
        let figure = ivars.figure.curve(&ivars.look.get().figure).name();
        self.setAccessibilityLabel(Some(&NSString::from_str(&format!(
            "{ACCESSIBILITY_LABEL}, {state}{figure}"
        ))));
    }

    fn press_at(&self, mouse: NSPoint) {
        let serial = self.ivars().look.get().serial;
        let at = format!(
            "mouse down at ({:.0}, {:.0}), serial {serial}",
            mouse.x, mouse.y
        );
        trace::event(&at, self.ivars().trace.get());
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
            self.click();
        }
    }

    /// Turns listening on or off. Each start of listening shows the next
    /// look with a particle burst; the end keeps the look.
    fn click(&self) {
        let ivars = self.ivars();
        let trace_on = ivars.trace.get();
        let from = self.mode();
        let serial = ivars.look.get().serial;
        if ivars.listening.replace(false) {
            trace::event(&format!("click, listening off, serial {serial}"), trace_on);
            self.show_mode(from, false);
            self.stop_level_timer();
            ivars.on_listening.call(false);
            return;
        }
        // With no new look, such as on a ledger error, the look stays and
        // the button still listens.
        let next = ivars.source.borrow_mut().next_look();
        match next {
            Some(look) => trace::event(
                &format!(
                    "click, listening on, serial {serial} -> {} ({})",
                    look.serial,
                    look.figure.curve.name()
                ),
                trace_on,
            ),
            None => trace::event(
                &format!("click, listening on, no new look: serial {serial} stays"),
                trace_on,
            ),
        }
        if let Some(look) = next {
            // `show_mode` blends the old figure into the new one.
            ivars.look.set(look);
            if let Some(hook) = ivars.on_look.0.borrow().as_ref() {
                hook(look);
            }
        }
        ivars.listening.set(true);
        self.show_mode(from, next.is_some());
        if let Some(look) = next
            && !self.reduce_motion()
        {
            let (particles, seconds, reach) = burst_shape(look.serial);
            let center = CGPoint::new(PANEL_SIDE / 2.0, PANEL_SIDE / 2.0);
            burst(
                &ivars.particles,
                center,
                Burst {
                    particles,
                    seconds,
                    reach,
                },
                &look.palette.hover_stops,
            );
        }
        self.start_level_timer();
        ivars.on_listening.call(true);
    }

    /// Starts to read the level source about 30 times a second, if there is one.
    fn start_level_timer(&self) {
        let ivars = self.ivars();
        if ivars.level_source.0.borrow().is_none() || ivars.level_timer.borrow().is_some() {
            return;
        }
        // The timer holds the block, so the block holds the view only weakly.
        let view = objc2::rc::Weak::from_retained(&self.retain());
        let block = RcBlock::new(move |_timer: core::ptr::NonNull<NSTimer>| {
            if let Some(view) = view.load() {
                let level = view
                    .ivars()
                    .level_source
                    .0
                    .borrow()
                    .as_ref()
                    .map(|source| source());
                if let Some(level) = level {
                    view.set_level(level);
                }
            }
        });
        // SAFETY: the block takes the timer, as the API says, and it runs on the main
        // thread: this view and its timer live there.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(
                LEVEL_INTERVAL_SECONDS,
                true,
                &block,
            )
        };
        ivars.level_timer.replace(Some(timer));
    }

    /// Stops the level timer.
    fn stop_level_timer(&self) {
        if let Some(timer) = self.ivars().level_timer.take() {
            timer.invalidate();
        }
    }

    /// Swells the aurora and the figure with the sound `level`, 0 to 1,
    /// while the button listens. Reduce Motion keeps both still.
    fn throb(&self, throb: Throb) {
        if self.reduce_motion() && throb != Throb::Stop {
            return;
        }
        self.ivars().figure.throb(throb);
    }

    fn set_level(&self, level: f32) {
        if self.ivars().listening.get() && !self.reduce_motion() {
            self.ivars().aurora.swell(level, true);
            self.ivars().figure.swell(level, true);
        }
    }

    /// Hides the glass and draws a solid circle under the content. Liquid
    /// Glass does not draw offscreen, so only snapshots need this.
    fn use_solid_fill(&self, mtm: MainThreadMarker) {
        let ivars = self.ivars();
        let bounds = ivars.stage.bounds();
        let fill = NSBox::initWithFrame(NSBox::alloc(mtm), bounds);
        fill.setBoxType(NSBoxType::Custom);
        fill.setTitlePosition(NSTitlePosition::NoTitle);
        fill.setBorderWidth(0.0);
        fill.setCornerRadius(GLASS_SIDE / 2.0);
        // The glass lays out its content view with constraints; a frame
        // needs them off.
        ivars.content.removeFromSuperview();
        ivars
            .content
            .setTranslatesAutoresizingMaskIntoConstraints(true);
        ivars.content.setFrame(bounds);
        ivars.glass.removeFromSuperview();
        let below = NSWindowOrderingMode::Below;
        ivars
            .stage
            .addSubview_positioned_relativeTo(&fill, below, Some(&ivars.shape));
        ivars
            .stage
            .addSubview_positioned_relativeTo(&ivars.content, below, Some(&ivars.shape));
        if ivars.fill.set(fill).is_ok() {
            self.paint_fill();
        }
    }

    /// Paints the solid circle, if any, as a stand-in for the clear glass.
    /// The alpha goes in the color: offscreen drawing skips a view whose
    /// alpha is below 1.
    fn paint_fill(&self) {
        if let Some(fill) = self.ivars().fill.get() {
            fill.setFillColor(&NSColor::systemGrayColor().colorWithAlphaComponent(0.35));
        }
    }
}

/// Converts a 0..=1 opacity to the `f32` that a layer takes. Foundation
/// does the narrowing, so no lossy cast is needed.
fn opacity(value: f64) -> f32 {
    NSNumber::new_f64(value.clamp(0.0, 1.0)).as_f32()
}

/// Fades the alpha of `view` to `alpha` in `seconds`.
fn fade_alpha(view: &NSView, alpha: f64, seconds: f64) {
    NSAnimationContext::beginGrouping();
    NSAnimationContext::currentContext().setDuration(seconds);
    view.animator().setAlphaValue(alpha);
    NSAnimationContext::endGrouping();
}

/// The floating button: a borderless panel that holds one glass circle.
#[derive(Debug)]
pub struct FloatingButton {
    panel: Retained<NSPanel>,
    view: Retained<ButtonView>,
}

impl FloatingButton {
    /// Builds the panel near the bottom-right corner of the main screen,
    /// with the first look from `source`. It stays hidden until
    /// [`Self::show`].
    #[must_use]
    pub fn new(mtm: MainThreadMarker, source: Box<dyn LookSource>) -> Self {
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
        // A borderless panel shows no title, but assistive apps and window
        // lists need one to list the panel.
        panel.setTitle(&NSString::from_str(PANEL_TITLE));
        // SAFETY: as above, for the window role.
        panel.setAccessibilityRole(Some(unsafe { NSAccessibilityWindowRole }));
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
        let view = ButtonView::new(mtm, source);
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

    /// Makes the panel invisible to the user, for tests: it stays on screen
    /// at alpha 0, and real mouse events pass through it. Synthetic events
    /// go straight to the view, so they still work.
    pub fn hide_from_user(&self) {
        self.panel.setAlphaValue(0.0);
        self.panel.setIgnoresMouseEvents(true);
    }

    /// Shows a panel hidden from the user with `alpha`, so low that the user
    /// does not see it, for a profile: the render server skips a window of
    /// alpha 0.
    pub fn set_ghost(&self, alpha: f64) {
        self.panel.setAlphaValue(alpha);
    }

    /// Tells if the user cannot see or hit the panel, after
    /// [`Self::hide_from_user`].
    #[must_use]
    pub fn is_hidden_from_user(&self) -> bool {
        self.panel.alphaValue() == 0.0 && self.panel.ignoresMouseEvents()
    }

    /// Gives the panel frame in screen points.
    #[must_use]
    pub fn frame(&self) -> NSRect {
        self.panel.frame()
    }

    /// Moves the panel by `dx` and `dy` points, as one step of a drag does.
    /// The move hook hears it at once.
    pub fn move_by(&self, dx: f64, dy: f64) {
        let origin = self.panel.frame().origin;
        self.panel
            .setFrameOrigin(NSPoint::new(origin.x + dx, origin.y + dy));
    }

    /// Moves the panel to the middle of screen `index`, as a drag to another
    /// display does. Gives `false` if there is no such screen.
    #[must_use = "false means there is no such screen"]
    pub fn move_to_screen(&self, index: usize) -> bool {
        let screens = NSScreen::screens(self.view.mtm());
        if index >= screens.count() {
            return false;
        }
        let area = screens.objectAtIndex(index).visibleFrame();
        let side = self.panel.frame().size;
        self.panel.setFrameOrigin(NSPoint::new(
            area.origin.x + (area.size.width - side.width) / 2.0,
            area.origin.y + (area.size.height - side.height) / 2.0,
        ));
        true
    }

    /// Gives the glass circle's frame in screen points. The panel around
    /// it is larger, for the hover scale and the burst.
    #[must_use]
    pub fn glass_frame(&self) -> NSRect {
        glass_in(self.panel.frame())
    }

    /// Calls `hook` with the glass circle's frame after each move of the
    /// button: each step of a drag, a move by code, a new screen, or a
    /// change of the screens.
    pub fn set_on_move(&self, hook: Box<dyn Fn(NSRect)>) {
        let view = &self.view;
        if view.ivars().on_move.0.replace(Some(hook)).is_some() {
            return;
        }
        let observer: &AnyObject = view;
        let window: &AnyObject = &self.panel;
        let center = NSNotificationCenter::defaultCenter();
        // SAFETY: the observer is the view, buttonDidMove: takes one
        // NSNotification, and the names are valid. The view lives as long
        // as the panel, and a selector observer needs no removal.
        unsafe {
            for name in [
                NSWindowDidMoveNotification,
                NSWindowDidChangeScreenNotification,
            ] {
                center.addObserver_selector_name_object(
                    observer,
                    sel!(buttonDidMove:),
                    Some(name),
                    Some(window),
                );
            }
            center.addObserver_selector_name_object(
                observer,
                sel!(buttonDidMove:),
                Some(NSApplicationDidChangeScreenParametersNotification),
                None,
            );
        }
    }

    /// Calls `hook` with the look now, and again with each new look.
    pub fn set_on_look(&self, hook: Box<dyn Fn(ButtonLook)>) {
        hook(self.look());
        self.view.ivars().on_look.0.replace(Some(hook));
    }

    /// Writes every hover, click and look to stderr too, if `trace`.
    pub fn set_trace(&self, trace: bool) {
        self.view.ivars().trace.set(trace);
        let look = self.look();
        trace::detail(
            &format!(
                "launch, serial {} ({})",
                look.serial,
                look.figure.curve.name()
            ),
            trace,
        );
    }

    /// Overrides the system Reduce Motion setting; `None` follows the system.
    pub fn set_reduce_motion(&self, reduce: Option<bool>) {
        self.view.ivars().reduce_motion.set(reduce);
        self.view.show_mode(self.view.mode(), false);
    }

    /// Tells if the button listens: a click turned listening on, and no
    /// click has turned it off yet.
    #[must_use]
    pub fn is_listening(&self) -> bool {
        self.view.ivars().listening.get()
    }

    /// Calls `hook` with `true` when a click starts listening and with
    /// `false` when a click ends it.
    pub fn set_on_listening(&self, hook: Box<dyn Fn(bool)>) {
        self.view.ivars().on_listening.0.replace(Some(hook));
    }

    /// Calls `hook` when the pointer comes onto the button (`true`) or
    /// leaves it, with the frame of the glass circle on the screen. The
    /// figure still melts on hover; the hook runs as well.
    pub fn set_on_hover(&self, hook: Box<dyn Fn(bool, NSRect)>) {
        self.view.ivars().on_hover.0.replace(Some(hook));
    }

    /// Reads the sound level from `source`, about 30 times a second, while
    /// the button listens: an RMS from 0 to 1. It replaces any earlier source.
    pub fn set_level_source(&self, source: Box<dyn Fn() -> f32>) {
        self.view.ivars().level_source.0.replace(Some(source));
    }

    /// Takes the sound level while the button listens: an RMS from 0 to 1,
    /// about 30 times a second. The aurora and the figure swell with it. Outside
    /// listening, or with Reduce Motion, it does nothing.
    pub fn set_level(&self, level: f32) {
        self.view.set_level(level);
    }

    /// Gives a hook that makes the figure throb, for a satellite that
    /// sheds its pulses from the figure. Under Reduce Motion it does
    /// nothing.
    pub fn throb_hook(&self) -> Box<dyn Fn(Throb)> {
        let view = self.view.clone();
        Box::new(move |throb| view.throb(throb))
    }

    /// Counts the figure's throbs that play or repeat now.
    #[must_use]
    pub fn figure_throbs(&self) -> usize {
        self.view.ivars().figure.throbs()
    }

    /// Gives the scale that the aurora swells to now.
    #[must_use]
    pub fn aurora_swell(&self) -> f64 {
        self.view.ivars().aurora.swell_target()
    }

    /// Gives the scale that the figure swells to now.
    #[must_use]
    pub fn figure_swell(&self) -> f64 {
        self.view.ivars().figure.swell_target()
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

    /// Gives the look on the button.
    #[must_use]
    pub fn look(&self) -> ButtonLook {
        self.view.ivars().look.get()
    }

    /// Tells if the button draws its figure.
    #[must_use]
    pub fn has_figure(&self) -> bool {
        self.view.ivars().figure.is_drawn()
    }

    /// Gives the number of loops that run now.
    #[must_use]
    pub fn running_loops(&self) -> usize {
        let ivars = self.view.ivars();
        let mut keys = animation_keys(&ivars.gradient);
        for layer in [ivars.shape.layer(), ivars.stage.layer()]
            .into_iter()
            .flatten()
        {
            keys.extend(animation_keys(&layer));
        }
        // A gradient sway has a second key for its end point.
        keys.iter()
            .filter(|key| key.starts_with("loop") && !key.ends_with("-end"))
            .count()
    }

    /// Gives the number of aurora animations that flow now: a drift for
    /// each blob, a breath for each blob except at idle, and the turn of
    /// the field.
    #[must_use]
    pub fn aurora_flows(&self) -> usize {
        self.view.ivars().aurora.flows()
    }

    /// Gives the number of figure animations that loop now: the idle morph
    /// of the line and the echo, the comet on hover and while listening,
    /// and the turn while listening. A melt on hover ends on its own, so
    /// it does not count.
    #[must_use]
    pub fn figure_flows(&self) -> usize {
        self.view.ivars().figure.flows()
    }

    /// Gives how many times the figure has melted into a next one on hover.
    #[must_use]
    pub fn figure_steps(&self) -> u64 {
        self.view.ivars().figure.steps()
    }

    /// Gives the family name of the figure on the button now.
    #[must_use]
    pub fn figure_name(&self) -> &'static str {
        let ivars = self.view.ivars();
        ivars.figure.curve(&ivars.look.get().figure).name()
    }

    /// Gives the state that the self-test checks.
    pub(crate) fn state(&self) -> ButtonState {
        let ivars = self.view.ivars();
        let look = self.look();
        ButtonState {
            glass_regular: self.is_glass_regular(),
            glass_alpha: self.glass_alpha(),
            tint_alpha: f64::from(ivars.gradient.opacity()),
            figure_alpha: ivars.shape.alphaValue(),
            shown_scale: ivars
                .stage
                .layer()
                .map_or(1.0, |layer| shown_transform(&layer).m11),
            center_drift: ivars.stage.layer().map_or(0.0, |layer| {
                let shown = shown_transform(&layer);
                let center = GLASS_SIDE / 2.0;
                // A scale s about the center moves the corner by c(1 - s).
                center
                    .mul_add(-(1.0 - shown.m11), shown.m41)
                    .hypot(center.mul_add(-(1.0 - shown.m22), shown.m42))
            }),
            model_scale: ivars
                .stage
                .layer()
                .map_or(1.0, |layer| layer.transform().m11),
            springing: ivars
                .stage
                .layer()
                .is_some_and(|layer| animation_keys(&layer).iter().any(|key| key == "hover")),
            serial: look.serial,
            figure: self.figure_name(),
            steps: self.figure_steps(),
            drawn: self.has_figure(),
            loops: self.running_loops(),
            mode: self.view.mode(),
            flows: self.aurora_flows(),
            figure_flows: self.figure_flows(),
        }
    }

    /// Gives the view that takes the mouse events.
    pub(crate) fn responder(&self) -> &NSView {
        &self.view
    }

    /// Gives the accessibility role and label of the button, and the panel
    /// title.
    #[must_use]
    pub fn accessibility(&self) -> (String, String, String) {
        let text =
            |value: Option<Retained<NSString>>| value.map_or_default(|value| value.to_string());
        (
            text(self.view.accessibilityRole()),
            text(self.view.accessibilityLabel()),
            self.panel.title().to_string(),
        )
    }

    /// Presses the button as an assistive app does.
    #[must_use]
    pub fn accessibility_press(&self) -> bool {
        self.view.accessibilityPerformPress()
    }

    /// Closes the menu as `AppKit` does: through the menu delegate.
    pub fn close_menu(&self) {
        if let Some(menu) = self.view.menu()
            && let Some(delegate) = menu.delegate()
        {
            delegate.menuDidClose(&menu);
        }
    }

    /// Gives the number of particles of the last burst.
    #[must_use]
    pub fn burst_particles(&self) -> usize {
        burst_size(&self.view.ivars().particles)
    }

    /// Puts "Check for Updates…" at the top of the right-click menu.
    pub(crate) fn add_check_for_updates(&self, updates: &Updates) {
        if let Some(menu) = self.view.menu() {
            add_check_for_updates(self.view.mtm(), &menu, updates);
        }
    }

    /// Puts an on/off item with a check mark at the top of the right-click menu.
    pub fn add_toggle_menu(&self, toggle: ToggleMenu) {
        let mtm = self.view.mtm();
        let target = toggle_menu::target(mtm, toggle);
        if let Some(menu) = self.view.menu() {
            add_item(mtm, &menu, &target);
        }
        self.view.ivars().toggle_targets.borrow_mut().push(target);
    }

    /// Puts an item that runs a command at the top of the right-click menu.
    pub fn add_command_menu(&self, command: CommandItem) {
        let mtm = self.view.mtm();
        let target = command_menu::target(mtm, command);
        if let Some(menu) = self.view.menu() {
            command_menu::add_item(mtm, &menu, &target);
        }
        self.view.ivars().command_targets.borrow_mut().push(target);
    }

    /// Puts the notes switch, its status line and a separator at the top of
    /// the right-click menu.
    pub fn add_notes_menu(&self, notes: NotesMenu) {
        let mtm = self.view.mtm();
        let target = notes_menu::target(mtm, notes);
        if let Some(menu) = self.view.menu() {
            add_items(mtm, &menu, &target);
        }
        self.view.ivars().notes_target.replace(Some(target));
    }

    /// Puts a submenu of actions at the top of the right-click menu. Each action
    /// asks the user to confirm before it runs.
    pub fn add_action_menu(&self, actions: ActionMenu) {
        let mtm = self.view.mtm();
        let target = action_menu::target(mtm, actions);
        if let Some(menu) = self.view.menu() {
            action_menu::add_submenu(mtm, &menu, &target);
        }
        self.view.ivars().action_targets.borrow_mut().push(target);
    }

    /// Puts a submenu of choices at the top of the right-click menu. The lines
    /// are made again each time the menu opens.
    pub fn add_choice_menu(&self, choices: ChoiceMenu) {
        let mtm = self.view.mtm();
        let target = choice_menu::target(mtm, choices);
        if let Some(menu) = self.view.menu() {
            choice_menu::add_submenu(mtm, &menu, &target);
        }
        self.view.ivars().choice_targets.borrow_mut().push(target);
    }

    /// Puts an item at the top of the right-click menu that asks for one line of text.
    pub fn add_text_menu(&self, item: TextMenu) {
        let mtm = self.view.mtm();
        let target = text_menu::target(mtm, item);
        if let Some(menu) = self.view.menu() {
            text_menu::add_item(mtm, &menu, &target);
        }
        self.view.ivars().text_targets.borrow_mut().push(target);
    }

    /// Gives the titles of the items of the submenu at `index` of the right-click menu.
    #[must_use]
    pub fn submenu_titles(&self, index: isize) -> Vec<String> {
        self.view
            .menu()
            .and_then(|menu| menu.itemAtIndex(index))
            .and_then(|item| item.submenu())
            .map_or_else(Vec::new, |sub| {
                sub.itemArray()
                    .iter()
                    .map(|item| item.title().to_string())
                    .collect()
            })
    }

    /// Gives whether each item of the submenu at `index` has a check mark.
    #[must_use]
    pub fn submenu_checks(&self, index: isize) -> Vec<bool> {
        self.view
            .menu()
            .and_then(|menu| menu.itemAtIndex(index))
            .and_then(|item| item.submenu())
            .map_or_else(Vec::new, |sub| {
                sub.itemArray()
                    .iter()
                    .map(|item| item.state() == NSControlStateValueOn)
                    .collect()
            })
    }

    /// Gives whether each item of the submenu at `index` can be clicked.
    #[must_use]
    pub fn submenu_enabled(&self, index: isize) -> Vec<bool> {
        self.view
            .menu()
            .and_then(|menu| menu.itemAtIndex(index))
            .and_then(|item| item.submenu())
            .map_or_else(Vec::new, |sub| {
                sub.itemArray()
                    .iter()
                    .map(|item| item.isEnabled())
                    .collect()
            })
    }

    /// Asks the open submenu at `index` for its lines again, as its timer does.
    pub fn refresh_submenu(&self, index: isize) {
        let Some(sub) = self
            .view
            .menu()
            .and_then(|menu| menu.itemAtIndex(index))
            .and_then(|item| item.submenu())
        else {
            return;
        };
        if let Some(target) = usize::try_from(index)
            .ok()
            .and_then(|i| self.view.ivars().choice_targets.borrow().get(i).cloned())
        {
            target.refresh(&sub);
        }
    }

    /// Chooses the item `line` of the submenu at `index`, as a click on it does.
    pub fn choose_submenu_item(&self, index: isize, line: isize) {
        if let Some(sub) = self
            .view
            .menu()
            .and_then(|menu| menu.itemAtIndex(index))
            .and_then(|item| item.submenu())
        {
            sub.performActionForItemAtIndex(line);
        }
    }

    /// Gives the titles of the right-click menu items, top to bottom. Menu
    /// validation runs first, as when the menu opens.
    #[must_use]
    pub fn menu_titles(&self) -> Vec<String> {
        self.view.menu().map_or_else(Vec::new, |menu| {
            menu.update();
            menu.itemArray()
                .iter()
                .map(|item| item.title().to_string())
                .collect()
        })
    }

    /// Gives whether each right-click menu item has a check mark, top to
    /// bottom. Menu validation runs first, as when the menu opens.
    #[must_use]
    pub fn menu_checks(&self) -> Vec<bool> {
        self.view.menu().map_or_else(Vec::new, |menu| {
            menu.update();
            menu.itemArray()
                .iter()
                .map(|item| item.state() == NSControlStateValueOn)
                .collect()
        })
    }

    /// Chooses the menu item at `index`, as a click on it does.
    pub fn choose_menu_item(&self, index: isize) {
        if let Some(menu) = self.view.menu() {
            menu.performActionForItemAtIndex(index);
        }
    }

    /// Tells if a right-click opens a menu.
    #[must_use]
    pub fn has_context_menu(&self) -> bool {
        self.view
            .menu()
            .is_some_and(|menu| menu.numberOfItems() > 0)
    }

    /// Tells if `point`, in panel points, is on the glass circle.
    #[must_use]
    pub fn is_on_glass(&self, point: NSPoint) -> bool {
        self.view.is_on_glass(point)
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

#[cfg(test)]
mod tests {
    use objc2_app_kit::NSEventModifierFlags;

    use super::is_menu_click;

    #[test]
    fn only_a_control_click_asks_for_the_menu() {
        assert!(is_menu_click(NSEventModifierFlags::Control));
        assert!(is_menu_click(
            NSEventModifierFlags::Control | NSEventModifierFlags::Shift
        ));
        assert!(!is_menu_click(NSEventModifierFlags::empty()));
        assert!(!is_menu_click(NSEventModifierFlags::Command));
    }
}
