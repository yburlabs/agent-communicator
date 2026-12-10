//! The feed panel: hidden, a small satellite that circles the button, or
//! the full feed in a glass window. `notes_feed::Reveal` decides the stage; this
//! module draws it, runs the timers and reads the store.
#![expect(
    unsafe_code,
    reason = "NSTimer blocks, event monitors, the pasteboard type and appearance names are bound as unsafe"
)]

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, PoisonError};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAnimatablePropertyContainer, NSAnimationContext, NSAppearance,
    NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSAutoresizingMaskOptions, NSBitmapImageFileType, NSBox, NSBoxType, NSButton, NSColor, NSEvent,
    NSEventMask, NSEventType, NSFloatingWindowLevel, NSFontWeightBold, NSGlassEffectView,
    NSImageSymbolConfiguration, NSLayoutAttribute, NSPasteboard, NSPasteboardTypeString,
    NSScrollView, NSSearchField, NSStackView, NSTextField, NSTitlePosition,
    NSUserInterfaceLayoutOrientation, NSView, NSWindow, NSWindowButton, NSWindowCollectionBehavior,
    NSWindowStyleMask, NSWindowTitleVisibility, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSTimer, NSUserDefaults};

use notes_feed::{
    Activity, Change, Cue, DWELL_SECONDS, Event, GRACE_SECONDS, KINDS, LINGER_SECONDS, Mood, Orbit,
    Rect, Reveal, SOURCE_CHIPS, Scene, Stage, badge, copy_text, days, empty_state, kind_style,
    mini_text, on_orb, place, speech_text, spoken_share, taker_off_line,
};
use notes_feed_contract::{ActivitySink, FeedNote, FeedStore, Filter, Happening, MoonFigure};
use speech_out_contract::{Speaker, SpeechError, SpeechEvent};

use super::card::{self, Card};
use super::moon::Pose;
use super::satellite::Satellite;
use super::views::{
    ActionTarget, Command, DashButton, FeedWindow, FlippedView, RootView, SearchDelegate,
};
use super::widgets::{Text, chip, fill, label, ns, set_chip, stack, symbol, tint_color};

/// What the feed needs from the app.
pub struct FeedParts {
    /// The notes.
    pub store: Box<dyn FeedStore>,
    /// Tells if the note taker runs now.
    pub taker_on: Box<dyn Fn() -> bool>,
    /// True to keep the size of the full panel in the app's defaults.
    pub remember_size: bool,
    /// The voice that reads a note aloud, or `None` to hide the play button.
    pub speaker: Option<Arc<dyn Speaker>>,
}

impl core::fmt::Debug for FeedParts {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FeedParts")
            .field("remember_size", &self.remember_size)
            .finish_non_exhaustive()
    }
}

/// The size of the full panel before the user resizes it.
const FULL: NSSize = NSSize::new(380.0, 560.0);
/// The smallest size of the full panel.
const MIN_FULL: NSSize = NSSize::new(320.0, 360.0);
/// The points around the orb that still count as on it, so the small orb
/// is easy to hit.
const ORB_SLOP: f64 = 6.0;
/// The corner radius of the full panel.
const FULL_RADIUS: f64 = 22.0;
/// The points between the panel edge and its content.
pub(crate) const INSET: f64 = 14.0;
/// The most notes that the feed shows.
const LIMIT: usize = 200;
/// The seconds between two checks for new notes while the panel shows.
const POLL_SECONDS: f64 = 1.0;
/// The seconds between two reads of the speech events while a note plays.
const SPEECH_SECONDS: f64 = 0.1;
/// The seconds of a fade.
const FADE_SECONDS: f64 = 0.18;
/// The defaults keys of the size of the full panel.
const WIDTH_KEY: &str = "NotesFeedWidth";
const HEIGHT_KEY: &str = "NotesFeedHeight";

/// The views of the full panel.
#[derive(Debug)]
struct Full {
    view: Retained<NSView>,
    search: Retained<NSSearchField>,
    delegate: Retained<SearchDelegate>,
    banner: Retained<NSTextField>,
    /// The dash that collapses the panel.
    dash_view: Retained<DashButton>,
    pinned: Control,
    sources: Vec<(&'static str, Control)>,
    kinds: Vec<(&'static str, Control)>,
    list: Retained<NSStackView>,
    empty: Retained<NSStackView>,
    empty_title: Retained<NSTextField>,
    empty_detail: Retained<NSTextField>,
}

/// A filter chip: its button, the target that it runs and its capsule.
#[derive(Debug)]
struct Control {
    button: Retained<NSButton>,
    target: Retained<ActionTarget>,
    capsule: Retained<NSBox>,
    tint: Option<notes_feed::Tint>,
}

impl Control {
    fn show(&self, on: bool) {
        set_chip(&self.capsule, &self.button, self.tint, on);
    }
}

/// What the feed shows and what the user chose.
#[derive(Debug, Default)]
struct State {
    reveal: Reveal,
    filter: Filter,
    /// The notes of the full panel, newest first.
    notes: Vec<FeedNote>,
    expanded: HashSet<String>,
    sources_open: HashSet<String>,
    selected: Option<String>,
    revision: Option<i64>,
    /// The frame of the button on the screen.
    button: Rect,
    /// The text of the last store error, if the last read failed.
    error: Option<String>,
}

/// The note that the voice reads now.
#[derive(Debug, Default)]
struct Speech {
    /// The id of the note that plays, if any.
    playing: Option<String>,
    /// The share of the note that the voice has read, from 0 to 1.
    share: f64,
    /// The number of the current speech. Events of an older speech are dropped.
    token: u64,
}

/// Speech events, tagged with their speech, from the speaker's thread.
type SpeechQueue = Arc<Mutex<Vec<(u64, SpeechEvent)>>>;

/// The feed and its window. The views hold it only weakly.
pub(crate) struct Feed {
    mtm: MainThreadMarker,
    parts: FeedParts,
    window: Retained<FeedWindow>,
    root: Retained<RootView>,
    glass: Retained<NSGlassEffectView>,
    fill: Retained<NSBox>,
    stage: Retained<FlippedView>,
    satellite: Satellite,
    /// The event monitors: they run only while the satellite or the full
    /// panel shows.
    monitors: RefCell<Vec<Retained<AnyObject>>>,
    /// The pointer is on the button, or on the orb.
    on_button: Cell<bool>,
    on_orb: Cell<bool>,
    /// The count line and the newest title, as the satellite tells them.
    mini_lines: RefCell<(String, String)>,
    full: Full,
    state: RefCell<State>,
    pub(crate) cards: RefCell<Vec<Card>>,
    /// Wrapping labels and the points of width that their insets take.
    pub(crate) wrapped: RefCell<Vec<(Retained<NSTextField>, f64)>>,
    grace: RefCell<Option<Retained<NSTimer>>>,
    dwell: RefCell<Option<Retained<NSTimer>>>,
    poll: RefCell<Option<Retained<NSTimer>>>,
    /// What the satellite shows of the app's work.
    activity: RefCell<Activity>,
    /// Hides the satellite after its last motion. It runs only then.
    linger: RefCell<Option<Retained<NSTimer>>>,
    speech: RefCell<Speech>,
    speech_queue: SpeechQueue,
    /// Reads the speech events. It runs only while a note plays.
    speech_timer: RefCell<Option<Retained<NSTimer>>>,
    reduce_motion: Cell<Option<bool>>,
    /// The visible screen area that tests fix, in place of the real screens.
    screen: Cell<Option<Rect>>,
    /// The frame that the full feed last asked for. A session with no
    /// screen keeps the window where it was, so tests read this.
    placed: Cell<NSRect>,
    invisible: Cell<bool>,
    morphing: Cell<bool>,
    now: Cell<Option<i64>>,
    pasteboard: RefCell<Retained<NSPasteboard>>,
}

impl core::fmt::Debug for Feed {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Feed").finish_non_exhaustive()
    }
}

/// A frame in `AppKit` from a core rectangle, and back.
const fn ns_rect(rect: Rect) -> NSRect {
    NSRect::new(
        NSPoint::new(rect.x, rect.y),
        NSSize::new(rect.width, rect.height),
    )
}

const fn core_rect(rect: NSRect) -> Rect {
    Rect::new(
        rect.origin.x,
        rect.origin.y,
        rect.size.width,
        rect.size.height,
    )
}

fn now_ms() -> i64 {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

/// Builds a target that calls `action` on the feed while it lives.
pub(crate) fn on_feed(
    mtm: MainThreadMarker,
    feed: &Weak<Feed>,
    action: impl Fn(&Rc<Feed>) + 'static,
) -> Retained<ActionTarget> {
    let feed = Weak::clone(feed);
    ActionTarget::new(
        mtm,
        Box::new(move || {
            if let Some(feed) = feed.upgrade() {
                action(&feed);
            }
        }),
    )
}

/// A row of chips that scrolls sideways when the panel is narrow.
fn chip_strip(mtm: MainThreadMarker, chips: &[&NSView]) -> Retained<NSScrollView> {
    let row = stack(
        mtm,
        NSUserInterfaceLayoutOrientation::Horizontal,
        6.0,
        chips,
    );
    let scroll = NSScrollView::new(mtm);
    scroll.setDrawsBackground(false);
    scroll.setHasHorizontalScroller(false);
    scroll.setHasVerticalScroller(false);
    scroll.setDocumentView(Some(&row));
    row.setTranslatesAutoresizingMaskIntoConstraints(false);
    let clip = scroll.contentView();
    row.leadingAnchor()
        .constraintEqualToAnchor(&clip.leadingAnchor())
        .setActive(true);
    row.topAnchor()
        .constraintEqualToAnchor(&clip.topAnchor())
        .setActive(true);
    row.bottomAnchor()
        .constraintEqualToAnchor(&clip.bottomAnchor())
        .setActive(true);
    scroll.setTranslatesAutoresizingMaskIntoConstraints(false);
    scroll
        .heightAnchor()
        .constraintEqualToConstant(26.0)
        .setActive(true);
    scroll
}

/// The borderless floating panel of the feed.
fn build_window(mtm: MainThreadMarker, frame: NSRect) -> Retained<FeedWindow> {
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::FullSizeContentView
        | NSWindowStyleMask::NonactivatingPanel;
    let window = FeedWindow::new(mtm, frame, style);
    // SAFETY: the feed owns the window, so AppKit must not free it on close.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&ns("Лента заметок"));
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setTitlebarAppearsTransparent(true);
    for kind in [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ] {
        if let Some(button) = window.standardWindowButton(kind) {
            button.setHidden(true);
        }
    }
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(true);
    window.setLevel(NSFloatingWindowLevel);
    window.setFloatingPanel(true);
    window.setHidesOnDeactivate(false);
    window.setMovableByWindowBackground(false);
    window.setContentMinSize(MIN_FULL);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window
}

/// The solid fill that stands in for the glass in snapshots, which cannot
/// draw Liquid Glass.
fn build_solid(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSBox> {
    let solid = NSBox::initWithFrame(NSBox::alloc(mtm), frame);
    solid.setBoxType(NSBoxType::Custom);
    solid.setTitlePosition(NSTitlePosition::NoTitle);
    solid.setBorderWidth(0.0);
    solid.setFillColor(&NSColor::windowBackgroundColor());
    solid.setContentViewMargins(NSSize::ZERO);
    solid.setCornerRadius(FULL_RADIUS);
    solid.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    solid.setHidden(true);
    solid
}

impl Feed {
    fn new(mtm: MainThreadMarker, parts: FeedParts) -> Rc<Self> {
        Rc::new_cyclic(|weak| {
            let frame = NSRect::new(NSPoint::ZERO, FULL);
            let window = build_window(mtm, frame);
            let root = RootView::new(mtm, frame);
            window.setContentView(Some(&root));
            let glass = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), frame);
            glass.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            glass.setCornerRadius(FULL_RADIUS);
            let solid = build_solid(mtm, frame);
            root.addSubview(&solid);
            root.addSubview(&glass);
            let stage = FlippedView::new(mtm);
            stage.setFrame(frame);
            stage.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            glass.setContentView(Some(&stage));
            let full = build_full(mtm, weak);
            full.view.setHidden(true);
            stage.addSubview(&full.view);
            Self {
                mtm,
                parts,
                window,
                root,
                glass,
                fill: solid,
                stage,
                satellite: Satellite::new(mtm),
                monitors: RefCell::new(Vec::new()),
                on_button: Cell::new(false),
                on_orb: Cell::new(false),
                mini_lines: RefCell::new((String::new(), String::new())),
                full,
                state: RefCell::new(State::default()),
                cards: RefCell::new(Vec::new()),
                wrapped: RefCell::new(Vec::new()),
                grace: RefCell::new(None),
                dwell: RefCell::new(None),
                poll: RefCell::new(None),
                activity: RefCell::new(Activity::default()),
                linger: RefCell::new(None),
                speech: RefCell::new(Speech::default()),
                speech_queue: Arc::new(Mutex::new(Vec::new())),
                speech_timer: RefCell::new(None),
                reduce_motion: Cell::new(None),
                screen: Cell::new(None),
                placed: Cell::new(NSRect::ZERO),
                invisible: Cell::new(false),
                morphing: Cell::new(false),
                now: Cell::new(None),
                pasteboard: RefCell::new(NSPasteboard::generalPasteboard()),
            }
        })
    }

    /// Connects the hooks of the window, the root view and the search field.
    fn wire(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let hooks = self.root.ivars();
        let on_size = Weak::clone(&weak);
        hooks.sized.set(Box::new(move || {
            if let Some(feed) = on_size.upgrade() {
                feed.fit_full();
            }
        }));
        let on_resize = Weak::clone(&weak);
        hooks.resized.set(Box::new(move || {
            if let Some(feed) = on_resize.upgrade() {
                feed.save_size();
            }
        }));
        let on_escape = Weak::clone(&weak);
        self.window.on_escape(Box::new(move || {
            if let Some(feed) = on_escape.upgrade() {
                feed.send(Event::Collapse);
            }
        }));
        let search = self.full.delegate.ivars();
        let on_change = Weak::clone(&weak);
        search.changed.set(Box::new(move || {
            if let Some(feed) = on_change.upgrade() {
                let text = feed.full.search.stringValue().to_string();
                feed.state.borrow_mut().filter.text = text;
                feed.render_full();
            }
        }));
        let on_command = weak;
        search.command.set(Box::new(move |command| {
            on_command
                .upgrade()
                .is_some_and(|feed| feed.command(command))
        }));
    }

    pub(crate) fn stage(&self) -> Stage {
        self.state.borrow().reveal.stage()
    }

    fn reduce_motion(&self) -> bool {
        self.reduce_motion.get().unwrap_or_else(|| {
            NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
        })
    }

    fn now(&self) -> i64 {
        self.now.get().unwrap_or_else(now_ms)
    }

    /// Applies `event` and shows the stage that follows.
    pub(crate) fn send(self: &Rc<Self>, event: Event) {
        let (from, step) = {
            let mut state = self.state.borrow_mut();
            let from = state.reveal.stage();
            (from, state.reveal.on(event))
        };
        if step.start_grace {
            self.start_timer(&self.grace, GRACE_SECONDS, Event::GraceOver);
        }
        if step.start_dwell {
            self.start_timer(&self.dwell, DWELL_SECONDS, Event::DwellOver);
        }
        if step.stage != from {
            self.show(from, step.stage);
        }
    }

    /// Starts the one-shot timer in `slot`, which sends `event`.
    fn start_timer(
        self: &Rc<Self>,
        slot: &RefCell<Option<Retained<NSTimer>>>,
        seconds: f64,
        event: Event,
    ) {
        if let Some(old) = slot.take() {
            old.invalidate();
        }
        let feed = Rc::downgrade(self);
        let block = RcBlock::new(move |_timer: core::ptr::NonNull<NSTimer>| {
            if let Some(feed) = feed.upgrade() {
                feed.send(event);
            }
        });
        // SAFETY: the block takes the timer, as the API says, and it runs on
        // the main thread, where the feed lives.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(seconds, false, &block)
        };
        slot.replace(Some(timer));
    }

    /// Fires the grace and dwell timers now, for tests.
    pub(crate) fn finish_timers(self: &Rc<Self>) {
        for (slot, event) in [
            (&self.grace, Event::GraceOver),
            (&self.dwell, Event::DwellOver),
        ] {
            if let Some(timer) = slot.take() {
                timer.invalidate();
                self.send(event);
            }
        }
    }

    /// Reads the notes about once a second while the panel shows. The timer
    /// stops when the panel hides, so a hidden feed takes no CPU.
    fn start_poll(self: &Rc<Self>) {
        if self.poll.borrow().is_some() {
            return;
        }
        let feed = Rc::downgrade(self);
        let block = RcBlock::new(move |_timer: core::ptr::NonNull<NSTimer>| {
            if let Some(feed) = feed.upgrade() {
                feed.poll_now();
            }
        });
        // SAFETY: as in `start_timer`.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(POLL_SECONDS, true, &block)
        };
        timer.setTolerance(POLL_SECONDS / 4.0);
        self.poll.replace(Some(timer));
    }

    fn stop_poll(&self) {
        if let Some(timer) = self.poll.take() {
            timer.invalidate();
        }
    }

    pub(crate) fn is_polling(&self) -> bool {
        self.poll.borrow().is_some()
    }

    /// Reads the notes again if they changed since the last read.
    pub(crate) fn poll_now(self: &Rc<Self>) {
        let revision = self.parts.store.revision().ok();
        if revision.is_some() && revision == self.state.borrow().revision {
            return;
        }
        self.render_mini();
        if self.stage() == Stage::Full {
            self.render_full();
        }
    }

    /// The frame of a panel of `size` beside the button.
    fn frame_for(&self, size: NSSize) -> NSRect {
        let button = self.state.borrow().button;
        ns_rect(place(button, size.width, size.height, self.visible()))
    }

    /// The visible frame of the button's screen: no menu bar and no Dock.
    /// The screen is the one under the button's middle, so a button that
    /// moves to another screen takes the feed with it.
    fn visible(&self) -> Rect {
        if let Some(screen) = self.screen.get() {
            return screen;
        }
        let button = self.state.borrow().button;
        let middle = NSPoint::new(
            button.width.mul_add(0.5, button.x),
            button.height.mul_add(0.5, button.y),
        );
        let screen = objc2_app_kit::NSScreen::screens(self.mtm)
            .iter()
            .find(|screen| objc2_foundation::NSPointInRect(middle, screen.frame()))
            .or_else(|| self.satellite.window().screen())
            .or_else(|| self.window.screen())
            .or_else(|| objc2_app_kit::NSScreen::mainScreen(self.mtm));
        screen.map_or(Rect::new(0.0, 0.0, 1440.0, 900.0), |screen| {
            core_rect(screen.visibleFrame())
        })
    }

    /// Where the orb parks beside the button, on the side with free space.
    fn park_frame(&self) -> Rect {
        let orbit = Orbit::around(self.state.borrow().button);
        orbit.orb_at(orbit.park_angle(self.visible()))
    }

    fn full_size(&self) -> NSSize {
        if !self.parts.remember_size {
            return FULL;
        }
        let defaults = NSUserDefaults::standardUserDefaults();
        let width = defaults.doubleForKey(&ns(WIDTH_KEY));
        let height = defaults.doubleForKey(&ns(HEIGHT_KEY));
        if width >= MIN_FULL.width && height >= MIN_FULL.height {
            NSSize::new(width, height)
        } else {
            FULL
        }
    }

    fn save_size(&self) {
        if !self.parts.remember_size || self.stage() != Stage::Full {
            return;
        }
        let size = self.window.frame().size;
        let defaults = NSUserDefaults::standardUserDefaults();
        defaults.setDouble_forKey(size.width, &ns(WIDTH_KEY));
        defaults.setDouble_forKey(size.height, &ns(HEIGHT_KEY));
    }

    fn set_radius(&self, radius: f64) {
        self.glass.setCornerRadius(radius);
        self.fill.setCornerRadius(radius);
    }

    /// Fades `view` to `alpha`, or sets it at once under Reduce Motion.
    fn fade(&self, view: &NSView, alpha: f64) {
        if self.reduce_motion() && !self.invisible.get() {
            // A crossfade is still calm under Reduce Motion, but short.
            NSAnimationContext::beginGrouping();
            NSAnimationContext::currentContext().setDuration(FADE_SECONDS / 2.0);
            view.animator().setAlphaValue(alpha);
            NSAnimationContext::endGrouping();
        } else if self.invisible.get() {
            view.setAlphaValue(alpha);
        } else {
            NSAnimationContext::beginGrouping();
            NSAnimationContext::currentContext().setDuration(FADE_SECONDS);
            view.animator().setAlphaValue(alpha);
            NSAnimationContext::endGrouping();
        }
    }

    /// Shows stage `to` after stage `from`.
    fn show(self: &Rc<Self>, from: Stage, to: Stage) {
        match to {
            Stage::Hidden => self.hide(from),
            Stage::Mini => self.show_mini(),
            Stage::Full => self.show_full(from),
        }
    }

    fn show_mini(self: &Rc<Self>) {
        self.render_mini();
        let button = self.state.borrow().button;
        let orbit = Orbit::around(button);
        self.satellite
            .place(button, orbit.park_angle(self.visible()));
        self.on_orb.set(false);
        self.satellite.show(0.0);
        if !self.invisible.get() {
            NSAnimationContext::beginGrouping();
            NSAnimationContext::currentContext().setDuration(FADE_SECONDS);
            self.satellite.window().animator().setAlphaValue(1.0);
            NSAnimationContext::endGrouping();
        }
        self.follow_button();
        self.watch(
            NSEventMask::MouseMoved | NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseDown,
            |feed, event| {
                let click = event.r#type() == NSEventType::LeftMouseDown;
                feed.track_pointer(NSEvent::mouseLocation(), click);
            },
        );
        self.start_poll();
    }

    /// Circles the button while the pointer is on it. Off the button, or
    /// under Reduce Motion, the orb rests where it is, so the pointer can
    /// catch it.
    fn follow_button(&self) {
        if self.stage() != Stage::Mini {
            return;
        }
        let held = self.activity.borrow().scene().held;
        // While the user listens the orb stays parked, so a spark can reach it.
        if self.on_button.get() && !self.reduce_motion() && !held {
            self.satellite.start_orbit();
        } else {
            self.satellite.freeze();
        }
    }

    /// Tells the reveal when the pointer comes onto the orb or leaves it,
    /// and opens the feed on a click on the orb. `point` is on the screen.
    pub(crate) fn track_pointer(self: &Rc<Self>, point: NSPoint, click: bool) {
        if self.stage() != Stage::Mini {
            return;
        }
        let orb = self.satellite.orb_frame();
        let hit = !self.on_button.get() && on_orb(orb, point.x, point.y, ORB_SLOP);
        if hit != self.on_orb.get() {
            self.on_orb.set(hit);
            // On the orb, the window takes the click and shows the tooltip.
            self.satellite.accept_mouse(hit);
            self.send(if hit { Event::MiniIn } else { Event::MiniOut });
        }
        if hit && click {
            self.send(Event::Open);
        }
    }

    /// Collapses the full feed on a click in another window or app.
    pub(crate) fn click_elsewhere(self: &Rc<Self>, window: Option<&NSWindow>) {
        if self.stage() != Stage::Full {
            return;
        }
        let feed_window: &NSWindow = &self.window;
        let satellite: &NSWindow = self.satellite.window();
        let ours = window.is_some_and(|window| {
            core::ptr::eq(window, feed_window) || core::ptr::eq(window, satellite)
        });
        if !ours {
            self.send(Event::Collapse);
        }
    }

    /// Runs `on_event` for each event of `mask`, in this app and in others.
    /// [`Self::unwatch`] removes the monitors.
    fn watch(self: &Rc<Self>, mask: NSEventMask, on_event: fn(&Rc<Self>, &NSEvent)) {
        let weak = Rc::downgrade(self);
        let others = Weak::clone(&weak);
        let global = RcBlock::new(move |event: core::ptr::NonNull<NSEvent>| {
            if let Some(feed) = others.upgrade() {
                // SAFETY: AppKit passes a valid event for the call.
                on_event(&feed, unsafe { event.as_ref() });
            }
        });
        let local = RcBlock::new(move |event: core::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            if let Some(feed) = weak.upgrade() {
                // SAFETY: AppKit passes a valid event for the call.
                on_event(&feed, unsafe { event.as_ref() });
            }
            event.as_ptr()
        });
        let mut monitors = self.monitors.borrow_mut();
        monitors.extend(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
            mask, &global,
        ));
        // SAFETY: the block returns the event that it got, so AppKit
        // delivers it as usual.
        monitors
            .extend(unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local) });
    }

    /// Removes the event monitors.
    fn unwatch(&self) {
        let monitors = self.monitors.take();
        for monitor in monitors {
            // SAFETY: the monitor came from `watch`, and it is removed once.
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
    }

    pub(crate) fn watching(&self) -> usize {
        self.monitors.borrow().len()
    }

    fn show_full(self: &Rc<Self>, from: Stage) {
        self.unwatch();
        let size = self.full_size();
        let frame = self.frame_for(size);
        self.placed.set(frame);
        self.full
            .view
            .setFrame(NSRect::new(NSPoint::ZERO, frame.size));
        self.full.view.layoutSubtreeIfNeeded();
        self.render_full();
        self.render_mini();
        self.full.view.setHidden(false);
        self.set_radius(FULL_RADIUS);
        let morph = from == Stage::Mini && !self.reduce_motion() && !self.invisible.get();
        self.full.view.setAlphaValue(0.0);
        if morph {
            // The panel grows out of the orb, where the orb is now.
            self.satellite.freeze();
            let start = ns_rect(self.satellite.orb_frame());
            self.window.setFrame_display(start, false);
        }
        self.window
            .setAlphaValue(if self.invisible.get() { 0.0 } else { 1.0 });
        self.window.orderFrontRegardless();
        self.satellite.hide();
        self.on_orb.set(false);
        self.fade(&self.full.view, 1.0);
        self.morphing.set(true);
        self.window.setFrame_display_animate(frame, true, morph);
        self.morphing.set(false);
        self.window
            .setStyleMask(self.window.styleMask() | NSWindowStyleMask::Resizable);
        self.fit_full();
        self.window.makeKeyAndOrderFront(None);
        self.window.makeFirstResponder(Some(&self.full.search));
        self.watch(
            NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown,
            |feed, event| feed.click_elsewhere(event.window(feed.mtm).as_deref()),
        );
        self.start_poll();
    }

    fn hide(self: &Rc<Self>, from: Stage) {
        self.unwatch();
        self.stop_poll();
        self.stop_speech();
        for slot in [&self.grace, &self.dwell] {
            if let Some(timer) = slot.take() {
                timer.invalidate();
            }
        }
        if from == Stage::Full {
            self.save_size();
            if !self.reduce_motion() && !self.invisible.get() {
                // The panel shrinks back into the orb's place by the button.
                self.fade(&self.full.view, 0.0);
                self.morphing.set(true);
                self.window
                    .setStyleMask(self.window.styleMask() & !NSWindowStyleMask::Resizable);
                self.window
                    .setFrame_display_animate(ns_rect(self.park_frame()), true, true);
                self.morphing.set(false);
            }
        }
        self.window.orderOut(None);
        self.window
            .setStyleMask(self.window.styleMask() & !NSWindowStyleMask::Resizable);
        self.full.view.setHidden(true);
        self.on_orb.set(false);
        if self.activity.borrow().scene().held {
            self.park_satellite();
        } else {
            self.satellite.hide();
        }
    }

    /// The button moved to `button`: the satellite and the full feed
    /// follow it at once, and park on the side with more free space there.
    pub(crate) fn button_moved(&self, button: Rect) {
        if self.state.borrow().button == button {
            return;
        }
        self.state.borrow_mut().button = button;
        if self.satellite.is_shown() {
            let orbit = Orbit::around(button);
            self.satellite
                .follow(button, orbit.park_angle(self.visible()));
        }
        if self.stage() == Stage::Full && !self.morphing.get() {
            let frame = self.frame_for(self.window.frame().size);
            self.placed.set(frame);
            self.window.setFrame_display(frame, true);
        }
    }

    /// Applies what the app did, and shows it on the satellite.
    pub(crate) fn tell(self: &Rc<Self>, happening: &Happening) -> Change {
        let change = self.activity.borrow_mut().on(happening);
        self.show_scene(change.scene, !change.cues.is_empty());
        for cue in &change.cues {
            self.play_cue(cue);
        }
        change
    }

    fn show_scene(self: &Rc<Self>, scene: Scene, cued: bool) {
        let art = self.satellite.art();
        art.set_mood(scene.mood, self.reduce_motion());
        art.set_trouble(scene.trouble);
        if self.stage() != Stage::Hidden {
            // The hover or the full feed owns the satellite now.
            return;
        }
        if scene.held {
            if let Some(timer) = self.linger.take() {
                timer.invalidate();
            }
            if !self.satellite.is_shown() {
                self.park_satellite();
            }
        } else if self.satellite.is_shown() && self.linger.borrow().is_none() {
            if cued {
                self.start_linger();
            } else {
                self.satellite.hide();
            }
        }
    }

    /// Shows the satellite by itself, parked on the side with free space.
    fn park_satellite(&self) {
        self.render_mini();
        let button = self.state.borrow().button;
        let orbit = Orbit::around(button);
        self.satellite
            .place(button, orbit.park_angle(self.visible()));
        if self.satellite.is_shown() {
            return;
        }
        self.satellite.show(0.0);
        if !self.invisible.get() {
            NSAnimationContext::beginGrouping();
            NSAnimationContext::currentContext().setDuration(FADE_SECONDS);
            self.satellite.window().animator().setAlphaValue(1.0);
            NSAnimationContext::endGrouping();
        }
    }

    /// Hides the satellite after the last motion plays.
    fn start_linger(self: &Rc<Self>) {
        let feed = Rc::downgrade(self);
        let block = RcBlock::new(move |_timer: core::ptr::NonNull<NSTimer>| {
            if let Some(feed) = feed.upgrade() {
                feed.linger.take();
                feed.end_linger();
            }
        });
        // SAFETY: as in `start_timer`.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(LINGER_SECONDS, false, &block)
        };
        self.linger.replace(Some(timer));
    }

    fn end_linger(&self) {
        if self.stage() == Stage::Hidden && !self.activity.borrow().scene().held {
            self.satellite.hide();
        }
    }

    /// Fires the linger timer now, for tests.
    pub(crate) fn finish_linger(&self) {
        if let Some(timer) = self.linger.take() {
            timer.invalidate();
            self.end_linger();
        }
    }

    /// Plays one motion, if the satellite shows.
    fn play_cue(&self, cue: &Cue) {
        if !self.satellite.is_shown() {
            return;
        }
        let art = self.satellite.art();
        let (button, orb) = (self.satellite.button_rect(), self.satellite.orb_rect());
        match cue {
            Cue::Ripple => art.ripple(button),
            Cue::Spark => art.spark(button, orb),
            Cue::Bloom { notes } => {
                self.render_mini();
                art.bloom(&self.note_color(notes));
            }
            Cue::Settle => art.settle(),
        }
    }

    /// The color of the kind of the first of `notes` that the feed finds.
    fn note_color(&self, notes: &[String]) -> Retained<NSColor> {
        let found = self.read(&Filter::default());
        notes
            .iter()
            .find_map(|id| found.iter().find(|note| &note.id == id))
            .map_or_else(NSColor::controlAccentColor, |note| {
                tint_color(kind_style(&note.kind).tint)
            })
    }

    /// Draws one frame of a motion as still values, for snapshots.
    pub(crate) fn pose(&self, pose: Pose) {
        let (button, orb) = (self.satellite.button_rect(), self.satellite.orb_rect());
        let art = self.satellite.art();
        art.clear_poses();
        art.pose(pose, button, orb);
    }

    /// Keeps the full view as large as the window, and the wrapping labels
    /// as wide as the cards.
    fn fit_full(&self) {
        if self.morphing.get() {
            return;
        }
        // The glass sets the frame of its content view only while it shows.
        self.stage.setFrame(self.root.bounds());
        if self.stage() != Stage::Full {
            return;
        }
        self.full.view.setFrame(self.stage.bounds());
        let width = self.full.view.frame().size.width;
        for (label, taken) in self.wrapped.borrow().iter() {
            label.setPreferredMaxLayoutWidth((width - taken).max(60.0));
        }
        self.full.view.setNeedsLayout(true);
        self.full.view.layoutSubtreeIfNeeded();
    }

    /// The width that the wrapping labels of a card can use.
    pub(crate) fn text_width(&self) -> f64 {
        self.full.view.frame().size.width
    }

    pub(crate) const fn mtm(&self) -> MainThreadMarker {
        self.mtm
    }

    fn read(&self, filter: &Filter) -> Vec<FeedNote> {
        match self.parts.store.notes(filter, LIMIT) {
            Ok(notes) => {
                self.state.borrow_mut().error = None;
                notes
            }
            Err(error) => {
                self.state.borrow_mut().error = Some(error.to_string());
                Vec::new()
            }
        }
    }

    fn render_mini(&self) {
        let revision = self.parts.store.revision().ok();
        self.state.borrow_mut().revision = revision;
        let notes = self.read(&Filter::default());
        let taker_on = (self.parts.taker_on)();
        let text = mini_text(&notes, self.now(), card::feed_offset(), taker_on);
        let label = format!("{}. {}", text.count, text.newest);
        self.satellite
            .set_text(&badge(text.today), &text.newest, &label);
        self.root.setAccessibilityLabel(Some(&ns(&label)));
        self.mini_lines.replace((text.count, text.newest));
    }

    /// Builds the cards of the full panel again from the store.
    pub(crate) fn render_full(self: &Rc<Self>) {
        let filter = self.state.borrow().filter.clone();
        let notes = self.read(&filter);
        let taker_on = (self.parts.taker_on)();
        let list = &self.full.list;
        for old in &list.arrangedSubviews() {
            list.removeArrangedSubview(&old);
            old.removeFromSuperview();
        }
        self.cards.borrow_mut().clear();
        self.wrapped.borrow_mut().clear();
        self.full.banner.setHidden(taker_on);
        if let Some(line) = taker_off_line(taker_on) {
            self.full.banner.setStringValue(&ns(line));
        }
        let error = self.state.borrow().error.clone();
        let empty = empty_state(&filter, taker_on);
        let (title, detail) = error.map_or_else(
            || (empty.title.to_owned(), empty.detail.to_owned()),
            |error| ("Не удалось прочитать заметки".to_owned(), error),
        );
        self.full.empty_title.setStringValue(&ns(&title));
        self.full.empty_detail.setStringValue(&ns(&detail));
        self.full.empty.setHidden(!notes.is_empty());
        let offset = card::feed_offset();
        let groups = days(notes.clone(), self.now(), offset);
        let mut cards = Vec::new();
        for day in groups {
            let heading = label(self.mtm, &day.label, Text::Heading, 1);
            heading.setAccessibilityRole(Some(
                // SAFETY: the constant is a valid role, which AppKit defines.
                unsafe { objc2_app_kit::NSAccessibilityStaticTextRole },
            ));
            list.addArrangedSubview(&heading);
            if let Some(previous) = cards.last().map(|card: &Card| Retained::clone(&card.view)) {
                list.setCustomSpacing_afterView(16.0, &previous.into_super().into_super());
            }
            for note in &day.notes {
                let card = card::build(self, note, offset);
                list.addArrangedSubview(&card.view);
                card.view
                    .widthAnchor()
                    .constraintEqualToAnchor(&list.widthAnchor())
                    .setActive(true);
                cards.push(card);
            }
        }
        self.state.borrow_mut().notes = notes;
        self.cards.replace(cards);
        self.show_play();
        self.show_selection();
        self.fit_full();
    }

    /// The card of note `id`, as its index.
    fn index_of(&self, id: &str) -> Option<usize> {
        self.cards.borrow().iter().position(|card| card.id == id)
    }

    pub(crate) fn note(&self, id: &str) -> Option<FeedNote> {
        self.state
            .borrow()
            .notes
            .iter()
            .find(|note| note.id == id)
            .cloned()
    }

    pub(crate) fn is_expanded(&self, id: &str) -> bool {
        self.state.borrow().expanded.contains(id)
    }

    pub(crate) fn is_source_open(&self, id: &str) -> bool {
        self.state.borrow().sources_open.contains(id)
    }

    /// Expands or folds note `id`, and selects it.
    pub(crate) fn toggle(&self, id: &str) {
        let expanded = {
            let mut state = self.state.borrow_mut();
            state.selected = Some(id.to_owned());
            if state.expanded.remove(id) {
                false
            } else {
                state.expanded.insert(id.to_owned());
                true
            }
        };
        if let Some(card) = self.cards.borrow().iter().find(|card| card.id == id) {
            if let Some(image) = super::widgets::symbol_image(
                card::chevron_symbol(expanded),
                if expanded {
                    "Свернуть"
                } else {
                    "Развернуть"
                },
            ) {
                card.chevron.setImage(Some(&image));
            }
            self.animate(|| card.detail.setHidden(!expanded));
        }
        self.show_selection();
    }

    /// Runs `change` in an animation group, or at once under Reduce Motion.
    fn animate(&self, change: impl FnOnce()) {
        if self.reduce_motion() || self.invisible.get() {
            change();
            self.full.view.layoutSubtreeIfNeeded();
            return;
        }
        NSAnimationContext::beginGrouping();
        let context = NSAnimationContext::currentContext();
        context.setDuration(FADE_SECONDS);
        context.setAllowsImplicitAnimation(true);
        change();
        self.full.view.layoutSubtreeIfNeeded();
        NSAnimationContext::endGrouping();
    }

    fn show_selection(&self) {
        let selected = self.state.borrow().selected.clone();
        for card in self.cards.borrow().iter() {
            let on = selected.as_deref() == Some(card.id.as_str());
            card.view.setBorderWidth(if on { 2.0 } else { 0.0 });
            if on {
                card.view.scrollRectToVisible(card.view.bounds());
            }
        }
    }

    /// Moves the selection `by` cards, from the top if nothing is selected.
    fn move_selection(&self, by: isize) {
        let count = self.cards.borrow().len();
        if count == 0 {
            return;
        }
        let selected = self.state.borrow().selected.clone();
        let next = selected
            .as_deref()
            .and_then(|id| self.index_of(id))
            .map_or(0, |index| {
                index.saturating_add_signed(by).min(count.saturating_sub(1))
            });
        let id = self.cards.borrow().get(next).map(|card| card.id.clone());
        self.state.borrow_mut().selected = id;
        self.show_selection();
    }

    fn command(self: &Rc<Self>, command: Command) -> bool {
        match command {
            Command::Down => self.move_selection(1),
            Command::Up => self.move_selection(-1),
            Command::Enter => {
                let selected = self.state.borrow().selected.clone();
                match selected {
                    Some(id) => self.toggle(&id),
                    None => return false,
                }
            }
            Command::Escape => {
                if self.full.search.stringValue().length() > 0 {
                    self.full.search.setStringValue(&ns(""));
                    self.state.borrow_mut().filter.text.clear();
                    self.render_full();
                } else {
                    self.send(Event::Collapse);
                }
            }
        }
        true
    }

    pub(crate) fn has_speaker(&self) -> bool {
        self.parts.speaker.is_some()
    }

    /// Reads note `id` aloud, or stops it if it plays. Only one note plays
    /// at a time: a new one stops the old one.
    pub(crate) fn play(self: &Rc<Self>, id: &str) {
        let Some(speaker) = &self.parts.speaker else {
            return;
        };
        if self.speech.borrow().playing.as_deref() == Some(id) {
            self.stop_speech();
            return;
        }
        let Some(note) = self.note(id) else {
            return;
        };
        speaker.stop();
        let token = {
            let mut speech = self.speech.borrow_mut();
            speech.token += 1;
            speech.playing = Some(id.to_owned());
            speech.share = 0.0;
            speech.token
        };
        let queue = Arc::clone(&self.speech_queue);
        let events = Box::new(move |event| {
            queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((token, event));
        });
        if let Err(error) = speaker.speak(&speech_text(&note), &note.language, events) {
            self.speech.borrow_mut().playing = None;
            let reason = match error {
                SpeechError::NotAvailable => "нет голоса для этого языка".to_owned(),
                SpeechError::Failed(reason) => reason,
            };
            self.show_line(&format!("Не удалось прочитать вслух: {reason}"));
        } else {
            self.start_speech_timer();
        }
        self.show_play();
    }

    /// Stops the voice, if a note plays.
    fn stop_speech(&self) {
        if self.speech.borrow_mut().playing.take().is_none() {
            return;
        }
        if let Some(speaker) = &self.parts.speaker {
            speaker.stop();
        }
        if let Some(timer) = self.speech_timer.take() {
            timer.invalidate();
        }
        self.show_play();
    }

    fn start_speech_timer(self: &Rc<Self>) {
        if self.speech_timer.borrow().is_some() {
            return;
        }
        let feed = Rc::downgrade(self);
        let block = RcBlock::new(move |_timer: core::ptr::NonNull<NSTimer>| {
            if let Some(feed) = feed.upgrade() {
                feed.drain_speech();
            }
        });
        // SAFETY: as in `start_timer`.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(SPEECH_SECONDS, true, &block)
        };
        self.speech_timer.replace(Some(timer));
    }

    /// Applies the speech events that came since the last read.
    pub(crate) fn drain_speech(&self) {
        let events: Vec<(u64, SpeechEvent)> = std::mem::take(
            &mut *self
                .speech_queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        let token = self.speech.borrow().token;
        for (_, event) in events.into_iter().filter(|(from, _)| *from == token) {
            match event {
                SpeechEvent::Started => {}
                SpeechEvent::Sentence { index, count } => {
                    self.speech.borrow_mut().share = spoken_share(index, count);
                }
                SpeechEvent::Finished => {
                    self.speech.borrow_mut().share = 1.0;
                    self.stop_speech();
                }
                SpeechEvent::Failed(reason) => {
                    self.stop_speech();
                    self.show_line(&format!("Не удалось прочитать вслух: {reason}"));
                }
            }
        }
        self.show_play();
    }

    /// Shows the play button of each card: a stop button with a ring for the
    /// note that plays, and a play button for the others. Under Reduce
    /// Motion the ring stays hidden: the stop symbol alone shows the state.
    fn show_play(&self) {
        let (playing, share) = {
            let speech = self.speech.borrow();
            (speech.playing.clone(), speech.share)
        };
        let reduce = self.reduce_motion();
        for card in self.cards.borrow().iter() {
            let Some(play) = &card.play else {
                continue;
            };
            let on = playing.as_deref() == Some(card.id.as_str());
            let (name, help) = if on {
                ("stop.fill", "Остановить")
            } else {
                ("play.fill", "Прочитать вслух")
            };
            if let Some(image) = super::widgets::symbol_image(name, help) {
                play.button.setImage(Some(&image));
            }
            play.button.setToolTip(Some(&ns(help)));
            play.button.setAccessibilityLabel(Some(&ns(help)));
            play.ring.view.setHidden(!on || reduce);
            play.ring.paint();
            play.ring.set_share(if on { share } else { 0.0 });
        }
    }

    /// The id of the note that plays and the share that the voice has read.
    pub(crate) fn playing(&self) -> Option<(String, f64)> {
        let speech = self.speech.borrow();
        speech.playing.clone().map(|id| (id, speech.share))
    }

    pub(crate) fn set_pinned(self: &Rc<Self>, id: &str) {
        if let Some(note) = self.note(id) {
            if let Err(error) = self.parts.store.set_pinned(id, !note.pinned) {
                return self.show_failure(&error.to_string());
            }
            self.render_full();
            self.render_mini();
        }
    }

    pub(crate) fn set_done(self: &Rc<Self>, id: &str) {
        if let Some(note) = self.note(id) {
            if let Err(error) = self.parts.store.set_done(id, !note.done) {
                return self.show_failure(&error.to_string());
            }
            self.render_full();
            self.render_mini();
        }
    }

    /// Shows why a change failed, in the line above the feed.
    fn show_failure(&self, reason: &str) {
        self.show_line(&format!("Не удалось изменить заметку: {reason}"));
    }

    /// Shows `text` in the line above the feed until the next render.
    fn show_line(&self, text: &str) {
        self.full.banner.setStringValue(&ns(text));
        self.full.banner.setHidden(false);
    }

    pub(crate) fn copy(&self, id: &str) {
        if let Some(note) = self.note(id) {
            let pasteboard = self.pasteboard.borrow();
            pasteboard.clearContents();
            // SAFETY: the constant is the plain text type, which AppKit defines.
            let kind = unsafe { NSPasteboardTypeString };
            pasteboard.setString_forType(&ns(&copy_text(&note)), kind);
        }
    }

    pub(crate) fn copied(&self) -> Option<String> {
        // SAFETY: as in `copy`.
        let kind = unsafe { NSPasteboardTypeString };
        self.pasteboard
            .borrow()
            .stringForType(kind)
            .map(|text| text.to_string())
    }

    /// Shows or hides the source turns of note `id`.
    pub(crate) fn toggle_source(&self, id: &str) {
        let open = {
            let mut state = self.state.borrow_mut();
            if state.sources_open.remove(id) {
                false
            } else {
                state.sources_open.insert(id.to_owned());
                true
            }
        };
        if let Some(card) = self.cards.borrow().iter().find(|card| card.id == id) {
            if open {
                card::fill_turns(self, card);
            }
            self.animate(|| card.turns.setHidden(!open));
        }
    }

    pub(crate) fn turns(&self, id: &str) -> Result<Vec<notes_feed_contract::Turn>, String> {
        self.parts
            .store
            .turns(id)
            .map_err(|error| error.to_string())
    }

    /// Jumps to note `id`: it clears the filters if they hide it, then
    /// expands, selects and shows it.
    pub(crate) fn jump(self: &Rc<Self>, id: &str) {
        if self.index_of(id).is_none() {
            self.state.borrow_mut().filter = Filter::default();
            self.full.search.setStringValue(&ns(""));
            self.show_chips();
            self.render_full();
        }
        if self.index_of(id).is_some() {
            if !self.is_expanded(id) {
                self.toggle(id);
            }
            self.state.borrow_mut().selected = Some(id.to_owned());
            self.show_selection();
        }
    }

    fn flip_kind(self: &Rc<Self>, kind: &str) {
        let mut state = self.state.borrow_mut();
        let filter = &mut state.filter;
        filter.kind = (filter.kind.as_deref() != Some(kind)).then(|| kind.to_owned());
        drop(state);
        self.show_chips();
        self.render_full();
    }

    fn flip_source(self: &Rc<Self>, source: &str) {
        let mut state = self.state.borrow_mut();
        let filter = &mut state.filter;
        filter.source = (filter.source.as_deref() != Some(source)).then(|| source.to_owned());
        drop(state);
        self.show_chips();
        self.render_full();
    }

    fn flip_pinned(self: &Rc<Self>) {
        let mut state = self.state.borrow_mut();
        state.filter.pinned_only = !state.filter.pinned_only;
        drop(state);
        self.show_chips();
        self.render_full();
    }

    fn show_chips(&self) {
        let filter = self.state.borrow().filter.clone();
        self.full.pinned.show(filter.pinned_only);
        for (word, chip) in &self.full.sources {
            chip.show(filter.source.as_deref() == Some(*word));
        }
        for (word, chip) in &self.full.kinds {
            chip.show(filter.kind.as_deref() == Some(*word));
        }
    }
}

/// The dash that collapses the panel: a small, bold glyph in a large hit
/// target, with a soft circle under the pointer.
fn build_dash(mtm: MainThreadMarker, collapse: &Retained<ActionTarget>) -> Retained<DashButton> {
    let help = "Свернуть ленту (Esc)";
    let config = NSImageSymbolConfiguration::configurationWithPointSize_weight(
        13.0,
        // SAFETY: the weight is a constant that AppKit defines.
        unsafe { NSFontWeightBold },
    );
    let image = super::widgets::symbol_image("minus", help)
        .and_then(|image| image.imageWithSymbolConfiguration(&config));
    let target = Retained::clone(collapse);
    DashButton::new(mtm, image.as_deref(), help, Box::new(move || target.run()))
}

/// Builds the full panel and the targets of its fixed controls.
fn build_full(mtm: MainThreadMarker, weak: &Weak<Feed>) -> Full {
    let view = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, FULL));
    let search = NSSearchField::new(mtm);
    search.setPlaceholderString(Some(&ns("Поиск по заметкам")));
    let delegate = SearchDelegate::new(mtm);
    // SAFETY: the feed keeps the delegate, and the field holds it weakly.
    unsafe { search.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*delegate))) };
    let collapse = on_feed(mtm, weak, |feed| feed.send(Event::Collapse));
    let dash_view = build_dash(mtm, &collapse);
    let top = stack(
        mtm,
        NSUserInterfaceLayoutOrientation::Horizontal,
        8.0,
        &[&search, &dash_view],
    );
    let banner = label(mtm, "", Text::Meta, 0);
    banner.setTextColor(Some(&NSColor::systemOrangeColor()));
    let Chips {
        pinned,
        source_strip,
        sources,
        kind_strip,
        kinds,
    } = build_chips(mtm, weak);
    let header = stack(
        mtm,
        NSUserInterfaceLayoutOrientation::Vertical,
        8.0,
        &[&top, &banner, &source_strip, &kind_strip],
    );
    header.setAlignment(NSLayoutAttribute::Leading);
    let wides: [&NSView; 3] = [&top, &source_strip, &kind_strip];
    for wide in wides {
        wide.widthAnchor()
            .constraintEqualToAnchor(&header.widthAnchor())
            .setActive(true);
    }
    view.addSubview(&header);
    header.setTranslatesAutoresizingMaskIntoConstraints(false);
    header
        .leadingAnchor()
        .constraintEqualToAnchor_constant(&view.leadingAnchor(), INSET)
        .setActive(true);
    header
        .trailingAnchor()
        .constraintEqualToAnchor_constant(&view.trailingAnchor(), -INSET)
        .setActive(true);
    header
        .topAnchor()
        .constraintEqualToAnchor_constant(&view.topAnchor(), INSET)
        .setActive(true);
    let (list, scroll) = build_list(mtm, &view, &header);
    let (empty, empty_title, empty_detail) = build_empty(mtm, &view, &scroll);
    Full {
        view,
        search,
        delegate,
        banner,
        dash_view,
        pinned,
        sources,
        kinds,
        list,
        empty,
        empty_title,
        empty_detail,
    }
}

/// The filter chips: pinned and the sources in the first strip, the kinds
/// in the second.
struct Chips {
    pinned: Control,
    source_strip: Retained<NSScrollView>,
    sources: Vec<(&'static str, Control)>,
    kind_strip: Retained<NSScrollView>,
    kinds: Vec<(&'static str, Control)>,
}

fn build_chips(mtm: MainThreadMarker, weak: &Weak<Feed>) -> Chips {
    let pinned_target = on_feed(mtm, weak, Feed::flip_pinned);
    let (pinned_capsule, pinned) = chip(mtm, "Закреплённые", "pin", None, &pinned_target);
    let mut sources = Vec::new();
    let mut strip: Vec<Retained<NSView>> = vec![Retained::clone(&pinned_capsule).into_super()];
    for source in SOURCE_CHIPS {
        let target = on_feed(mtm, weak, move |owner| owner.flip_source(source.word));
        let (capsule, button) = chip(mtm, source.label, source.symbol, None, &target);
        strip.push(Retained::clone(&capsule).into_super());
        sources.push((
            source.word,
            Control {
                button,
                target,
                capsule,
                tint: None,
            },
        ));
    }
    let first: Vec<&NSView> = strip.iter().map(|part| &**part).collect();
    let source_strip = chip_strip(mtm, &first);
    let mut kinds = Vec::new();
    let mut kind_row: Vec<Retained<NSView>> = Vec::new();
    for kind in KINDS {
        let target = on_feed(mtm, weak, move |owner| owner.flip_kind(kind.word));
        let (capsule, button) = chip(mtm, kind.label, kind.symbol, Some(kind.tint), &target);
        kind_row.push(Retained::clone(&capsule).into_super());
        kinds.push((
            kind.word,
            Control {
                button,
                target,
                capsule,
                tint: Some(kind.tint),
            },
        ));
    }
    let second: Vec<&NSView> = kind_row.iter().map(|part| &**part).collect();
    let kind_strip = chip_strip(mtm, &second);
    Chips {
        pinned: Control {
            button: pinned,
            target: pinned_target,
            capsule: pinned_capsule,
            tint: None,
        },
        source_strip,
        sources,
        kind_strip,
        kinds,
    }
}

/// The scrolling list of cards under `header`.
fn build_list(
    mtm: MainThreadMarker,
    view: &NSView,
    header: &NSView,
) -> (Retained<NSStackView>, Retained<NSScrollView>) {
    let list = stack(mtm, NSUserInterfaceLayoutOrientation::Vertical, 8.0, &[]);
    list.setAlignment(NSLayoutAttribute::Leading);
    let document = FlippedView::new(mtm);
    document.addSubview(&list);
    list.setTranslatesAutoresizingMaskIntoConstraints(false);
    let scroll = NSScrollView::new(mtm);
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setDocumentView(Some(&document));
    document.setTranslatesAutoresizingMaskIntoConstraints(false);
    let clip = scroll.contentView();
    document
        .leadingAnchor()
        .constraintEqualToAnchor(&clip.leadingAnchor())
        .setActive(true);
    document
        .topAnchor()
        .constraintEqualToAnchor(&clip.topAnchor())
        .setActive(true);
    document
        .widthAnchor()
        .constraintEqualToAnchor(&clip.widthAnchor())
        .setActive(true);
    fill(&list, &document, INSET);
    view.addSubview(&scroll);
    scroll.setTranslatesAutoresizingMaskIntoConstraints(false);
    scroll
        .topAnchor()
        .constraintEqualToAnchor_constant(&header.bottomAnchor(), 2.0)
        .setActive(true);
    for (edge, parent) in [
        (scroll.leadingAnchor(), view.leadingAnchor()),
        (scroll.trailingAnchor(), view.trailingAnchor()),
    ] {
        edge.constraintEqualToAnchor(&parent).setActive(true);
    }
    scroll
        .bottomAnchor()
        .constraintEqualToAnchor(&view.bottomAnchor())
        .setActive(true);
    (list, scroll)
}

/// The empty state in the middle of `scroll`.
fn build_empty(
    mtm: MainThreadMarker,
    view: &NSView,
    scroll: &NSScrollView,
) -> (
    Retained<NSStackView>,
    Retained<NSTextField>,
    Retained<NSTextField>,
) {
    let empty_icon = symbol(mtm, "tray", "", &NSColor::tertiaryLabelColor(), 30.0);
    let empty_title = label(mtm, "", Text::Big, 1);
    empty_title.setAlignment(objc2_app_kit::NSTextAlignment::Center);
    let empty_detail = label(mtm, "", Text::Body, 0);
    empty_detail.setAlignment(objc2_app_kit::NSTextAlignment::Center);
    empty_detail.setPreferredMaxLayoutWidth(260.0);
    let empty = stack(
        mtm,
        NSUserInterfaceLayoutOrientation::Vertical,
        6.0,
        &[&empty_icon, &empty_title, &empty_detail],
    );
    view.addSubview(&empty);
    empty.setTranslatesAutoresizingMaskIntoConstraints(false);
    empty
        .centerXAnchor()
        .constraintEqualToAnchor(&scroll.centerXAnchor())
        .setActive(true);
    empty
        .centerYAnchor()
        .constraintEqualToAnchor(&scroll.centerYAnchor())
        .setActive(true);
    empty.setHidden(true);
    (empty, empty_title, empty_detail)
}

/// The feed panel beside the floating button.
///
/// It starts hidden. Hover on the button shows the satellite; a rest or a
/// click on the orb, the menu item or the shortcut shows the full feed; the
/// dash, Escape or a click outside hides it again.
#[derive(Debug)]
pub struct FeedPanel {
    feed: Rc<Feed>,
}

impl FeedPanel {
    /// Builds the hidden panel.
    #[must_use]
    pub fn new(mtm: MainThreadMarker, parts: FeedParts) -> Self {
        let feed = Feed::new(mtm, parts);
        feed.wire();
        Self { feed }
    }

    /// The pointer came onto the button (`true`) or left it. `button` is the
    /// button's frame on the screen.
    pub fn button_hover(&self, hovered: bool, button: NSRect) {
        let feed = &self.feed;
        feed.state.borrow_mut().button = core_rect(button);
        feed.on_button.set(hovered);
        if hovered && feed.on_orb.get() {
            feed.on_orb.set(false);
            feed.satellite.accept_mouse(false);
            feed.send(Event::MiniOut);
        }
        feed.send(if hovered {
            Event::ButtonIn
        } else {
            Event::ButtonOut
        });
        feed.follow_button();
    }

    /// The button moved to `button`, the frame of its glass circle on the
    /// screen: the satellite and the full feed follow it at once.
    pub fn button_moved(&self, button: NSRect) {
        self.feed.button_moved(core_rect(button));
    }

    /// Keeps `button` as the frame of the button on the screen. Each hover
    /// updates it too.
    pub fn set_button(&self, button: NSRect) {
        self.feed.state.borrow_mut().button = core_rect(button);
    }

    /// Opens the full feed beside the button.
    pub fn open(&self) {
        self.feed.send(Event::Open);
    }

    /// Hides the panel.
    pub fn collapse(&self) {
        self.feed.send(Event::Collapse);
    }

    /// What the panel shows now.
    #[must_use]
    pub fn stage(&self) -> Stage {
        self.feed.stage()
    }

    /// Tells if the panel is on the screen.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.feed.window.isVisible()
    }

    /// The frame of the panel on the screen.
    #[must_use]
    pub fn frame(&self) -> NSRect {
        self.feed.window.frame()
    }

    /// The frame that the full feed last asked for beside the button. It
    /// needs no window server, so tests in a session with no screen read it.
    #[must_use]
    pub fn placed_frame(&self) -> NSRect {
        self.feed.placed.get()
    }

    /// The pointer came onto the satellite (`true`) or left it.
    pub fn pointer_on_panel(&self, inside: bool) {
        let feed = &self.feed;
        let orb = feed.satellite.orb_frame();
        let point = if inside {
            NSPoint::new(orb.x + orb.width / 2.0, orb.y + orb.height / 2.0)
        } else {
            NSPoint::new(orb.x - 200.0, orb.y - 200.0)
        };
        feed.track_pointer(point, false);
    }

    /// The pointer moved to `point` on the screen, as the event monitor
    /// tells it; `click` is a click there.
    pub fn pointer_at(&self, point: NSPoint, click: bool) {
        self.feed.track_pointer(point, click);
    }

    /// A click landed in another app, as the event monitor tells it.
    pub fn click_outside(&self) {
        self.feed.click_elsewhere(None);
    }

    /// The orb's frame on the screen, where it rests.
    #[must_use]
    pub fn orb_frame(&self) -> NSRect {
        ns_rect(self.feed.satellite.orb_frame())
    }

    /// The satellite window's frame on the screen.
    #[must_use]
    pub fn satellite_frame(&self) -> NSRect {
        self.feed.satellite.window().frame()
    }

    /// Tells if the orb circles the button now.
    #[must_use]
    pub fn is_orbiting(&self) -> bool {
        self.feed.satellite.is_orbiting()
    }

    /// The count inside the orb.
    #[must_use]
    pub fn badge(&self) -> String {
        self.feed.satellite.badge()
    }

    /// Tells if the satellite is on the screen.
    #[must_use]
    pub fn satellite_shows(&self) -> bool {
        self.feed.satellite.window().isVisible()
    }

    /// Tells what the app did, on the main thread, and gives what changed.
    #[must_use = "the change says what the satellite shows"]
    pub fn tell(&self, happening: &Happening) -> Change {
        self.feed.tell(happening)
    }

    /// A port that any thread can call: each happening goes to the main
    /// thread, the panel shows it, and then `on_change` hears it there.
    #[must_use]
    pub fn sink(&self, on_change: super::signals::OnChange) -> Arc<dyn ActivitySink> {
        super::signals::register(&self.feed, on_change)
    }

    /// Draws the moon of the button's look in the orb.
    pub fn set_moon(&self, figure: MoonFigure) {
        self.feed.satellite.art().set_shapes(figure);
    }

    /// The figure's mood now.
    #[must_use]
    pub fn moon_mood(&self) -> Mood {
        self.feed.satellite.art().mood()
    }

    /// Tells if the figure drifts now.
    #[must_use]
    pub fn moon_drifts(&self) -> bool {
        self.feed.satellite.art().drifts()
    }

    /// Tells if the amber dot shows.
    #[must_use]
    pub fn moon_trouble(&self) -> bool {
        self.feed.satellite.art().has_trouble()
    }

    /// The ripples and sparks that still play.
    #[must_use]
    pub fn motions(&self) -> usize {
        self.feed.satellite.art().motions()
    }

    /// Draws one frame of a motion as still values, for snapshots.
    pub(crate) fn pose(&self, pose: Pose) {
        self.feed.pose(pose);
    }

    /// Ends the poses, so the figure rests again.
    pub(crate) fn clear_poses(&self) {
        self.feed.satellite.art().clear_poses();
    }

    /// Fires the timer that hides the satellite after its last motion.
    pub fn finish_linger(&self) {
        self.feed.finish_linger();
    }

    /// The number of event monitors that run now.
    #[must_use]
    pub fn monitors(&self) -> usize {
        self.feed.watching()
    }

    /// The size of the dash's hit target, after layout.
    #[must_use]
    pub fn dash_size(&self) -> NSSize {
        self.feed.full.view.layoutSubtreeIfNeeded();
        self.feed.full.dash_view.frame().size
    }

    /// Moves the pointer onto the dash (`true`) or off it.
    pub fn hover_dash(&self, on: bool) {
        self.feed.full.dash_view.light(on);
    }

    /// Tells if the soft circle shows behind the dash.
    #[must_use]
    pub fn dash_lit(&self) -> bool {
        self.feed.full.dash_view.is_lit()
    }

    /// Fires the grace and dwell timers now, for tests.
    pub fn finish_timers(&self) {
        self.feed.finish_timers();
    }

    /// Tells if the panel reads the store once a second.
    #[must_use]
    pub fn is_polling(&self) -> bool {
        self.feed.is_polling()
    }

    /// Reads the store now if it changed, as the timer does.
    pub fn poll_now(&self) {
        self.feed.poll_now();
    }

    /// Keeps the panel transparent, for tests.
    pub fn set_invisible(&self) {
        self.feed.invisible.set(true);
        self.feed.window.setAlphaValue(0.0);
        self.feed.satellite.window().setAlphaValue(0.0);
    }

    /// Fixes the visible area of the screen, for tests: a session with no
    /// screen, such as the CI runner, has no real one to place by.
    pub fn set_screen(&self, visible: NSRect) {
        self.feed.screen.set(Some(core_rect(visible)));
    }

    /// Overrides the system Reduce Motion setting, for tests.
    pub fn set_reduce_motion(&self, reduce: Option<bool>) {
        self.feed.reduce_motion.set(reduce);
    }

    /// Uses a fixed time as now, for snapshots and tests.
    pub fn set_now(&self, now_ms: i64) {
        self.feed.now.set(Some(now_ms));
    }

    /// Draws the panel in dark mode, light mode or the system mode.
    pub fn set_dark(&self, dark: Option<bool>) {
        let appearance = dark.and_then(|dark| {
            // SAFETY: the constants are appearance names, which AppKit defines.
            let name = unsafe {
                if dark {
                    NSAppearanceNameDarkAqua
                } else {
                    NSAppearanceNameAqua
                }
            };
            NSAppearance::appearanceNamed(name)
        });
        self.feed.window.setAppearance(appearance.as_deref());
        self.feed
            .satellite
            .window()
            .setAppearance(appearance.as_deref());
    }

    /// Shows a solid backdrop in place of the glass: under Reduce
    /// Transparency, and for snapshots, since glass does not draw offscreen.
    pub fn use_solid_fill(&self, solid: bool) {
        let feed = &self.feed;
        // The stage lies on the fill, not in it: a custom box hosts its
        // content in an effect view, which does not draw offscreen either.
        if solid {
            feed.glass.setContentView(None);
            feed.root.addSubview(&feed.stage);
        } else {
            feed.stage.removeFromSuperview();
            feed.glass.setContentView(Some(&feed.stage));
        }
        feed.stage.setFrame(feed.root.bounds());
        feed.glass.setHidden(solid);
        feed.fill.setHidden(!solid);
        feed.satellite.use_solid(solid);
    }

    /// Copies to a private pasteboard, so tests leave the user's alone.
    pub fn use_private_pasteboard(&self) {
        self.feed
            .pasteboard
            .replace(NSPasteboard::pasteboardWithUniqueName());
    }

    /// The text that the last copy put on the pasteboard.
    #[must_use]
    pub fn copied(&self) -> Option<String> {
        self.feed.copied()
    }

    /// The count line and the newest title, as the satellite tells them
    /// to a screen reader and in its tooltip.
    #[must_use]
    pub fn mini_lines(&self) -> (String, String) {
        self.feed.mini_lines.borrow().clone()
    }

    /// The day headings and the note titles of the feed, top to bottom.
    #[must_use]
    pub fn rows(&self) -> Vec<String> {
        self.feed
            .full
            .list
            .arrangedSubviews()
            .iter()
            .map(|view| {
                view.downcast_ref::<NSTextField>().map_or_else(
                    || {
                        self.feed
                            .cards
                            .borrow()
                            .iter()
                            .find(|card| card.view.as_super().as_super() == &*view)
                            .map_or_else(String::new, |card| format!("  {}", card.title))
                    },
                    |heading| heading.stringValue().to_string(),
                )
            })
            .collect()
    }

    /// The heading and the line of the empty state, if it shows.
    #[must_use]
    pub fn empty_state(&self) -> Option<(String, String)> {
        let full = &self.feed.full;
        (!full.empty.isHidden()).then(|| {
            (
                full.empty_title.stringValue().to_string(),
                full.empty_detail.stringValue().to_string(),
            )
        })
    }

    /// The line about the note taker above the feed, if it shows.
    #[must_use]
    pub fn banner(&self) -> Option<String> {
        let banner = &self.feed.full.banner;
        (!banner.isHidden()).then(|| banner.stringValue().to_string())
    }

    /// Types `text` into the search field, as the user does.
    pub fn search(&self, text: &str) {
        self.feed.full.search.setStringValue(&ns(text));
        self.feed.full.delegate.ivars().changed_now();
    }

    /// Sends a key command to the search field, as the keyboard does.
    #[must_use]
    pub fn key(&self, command: KeyCommand) -> bool {
        self.feed.command(match command {
            KeyCommand::Up => Command::Up,
            KeyCommand::Down => Command::Down,
            KeyCommand::Enter => Command::Enter,
            KeyCommand::Escape => Command::Escape,
        })
    }

    /// Clicks the chip with `word`: a kind, a source, or `pinned`.
    pub fn click_chip(&self, word: &str) {
        let full = &self.feed.full;
        let chip = full
            .kinds
            .iter()
            .chain(&full.sources)
            .find(|(known, _)| *known == word)
            .map(|(_, chip)| chip)
            .or_else(|| (word == "pinned").then_some(&full.pinned));
        if let Some(chip) = chip {
            chip.target.run();
        }
    }

    /// Clicks the dash in the corner of the full panel.
    pub fn click_dash(&self) {
        self.feed.full.dash_view.press();
    }

    /// The id of the selected note.
    #[must_use]
    pub fn selected(&self) -> Option<String> {
        self.feed.state.borrow().selected.clone()
    }

    /// Clicks card `index`, counted from the top.
    pub fn click_card(&self, index: usize) {
        let card = self
            .feed
            .cards
            .borrow()
            .get(index)
            .map(|card| Retained::clone(&card.view));
        if let Some(card) = card {
            card.press();
        }
    }

    /// Tells if card `index` shows its details.
    #[must_use]
    pub fn is_expanded(&self, index: usize) -> bool {
        self.feed
            .cards
            .borrow()
            .get(index)
            .is_some_and(|card| !card.detail.isHidden())
    }

    /// Clicks the button `title` in the details of card `index`.
    #[must_use]
    pub fn click_in_card(&self, index: usize, title: &str) -> bool {
        let target = self.feed.cards.borrow().get(index).and_then(|card| {
            card.buttons
                .iter()
                .find(|(known, _)| known.contains(title))
                .map(|(_, target)| Retained::clone(target))
        });
        target.is_some_and(|target| {
            target.run();
            true
        })
    }

    /// The text of the source turns of card `index`, if they show.
    #[must_use]
    pub fn source_text(&self, index: usize) -> Option<String> {
        self.feed
            .cards
            .borrow()
            .get(index)
            .filter(|card| !card.turns.isHidden())
            .map(|card| card.turns.stringValue().to_string())
    }

    /// Clicks the play button of card `index`. Tells if the card has one.
    #[must_use]
    pub fn click_play(&self, index: usize) -> bool {
        let target = self
            .feed
            .cards
            .borrow()
            .get(index)
            .and_then(|card| card.play.as_ref().map(|play| Retained::clone(&play.target)));
        target.is_some_and(|target| {
            target.run();
            true
        })
    }

    /// The id of the note that plays and the share that the voice has read.
    #[must_use]
    pub fn playing(&self) -> Option<(String, f64)> {
        self.feed.playing()
    }

    /// Tells if the progress ring of card `index` shows.
    #[must_use]
    pub fn ring_shows(&self, index: usize) -> bool {
        self.feed
            .cards
            .borrow()
            .get(index)
            .and_then(|card| card.play.as_ref())
            .is_some_and(|play| !play.ring.view.isHidden())
    }

    /// The share of the ring of card `index` that shows, from 0 to 1.
    #[must_use]
    pub fn ring_share(&self, index: usize) -> Option<f64> {
        self.feed
            .cards
            .borrow()
            .get(index)
            .and_then(|card| card.play.as_ref())
            .map(|play| play.ring.share())
    }

    /// Reads the speech events now, as the timer does.
    pub fn drain_speech(&self) {
        self.feed.drain_speech();
    }

    /// Draws the panel to PNG data, or `None` if `AppKit` cannot draw it.
    #[must_use]
    pub fn render_png(&self) -> Option<Vec<u8>> {
        let satellite = self.feed.satellite.content();
        let shows = self.feed.satellite.is_shown();
        let root: &NSView = match (self.stage(), satellite.as_deref()) {
            (Stage::Mini, Some(content)) => content,
            (Stage::Hidden, Some(content)) if shows => content,
            _ => &self.feed.root,
        };
        root.layoutSubtreeIfNeeded();
        let bounds = root.bounds();
        let bitmap = root.bitmapImageRepForCachingDisplayInRect(bounds)?;
        root.cacheDisplayInRect_toBitmapImageRep(bounds, &bitmap);
        let properties = NSDictionary::new();
        // SAFETY: an empty property dictionary is valid for every file type.
        let data = unsafe {
            bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties)
        }?;
        Some(data.to_vec())
    }
}

/// A key that the search field passes on to the feed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCommand {
    /// The up arrow: select the note above.
    Up,
    /// The down arrow: select the note below.
    Down,
    /// Return: expand or fold the selected note.
    Enter,
    /// Escape: clear the search, or hide the panel.
    Escape,
}
