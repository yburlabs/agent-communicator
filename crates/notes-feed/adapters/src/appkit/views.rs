//! The `AppKit` subclasses of the feed: a closure target for buttons, the
//! search field delegate, the root view that tracks the pointer, the card,
//! a flipped document view and the panel window.
#![expect(
    unsafe_code,
    reason = "AppKit subclasses, targets and delegates are bound as unsafe"
)]

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityButtonRole, NSAppearanceCustomization, NSBackingStoreType,
    NSBox, NSColor, NSControl, NSControlTextEditingDelegate, NSCursor, NSEvent,
    NSEventModifierFlags, NSImage, NSImageView, NSPanel, NSResponder, NSSearchFieldDelegate,
    NSTextFieldDelegate, NSTextView, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow,
    NSWindowStyleMask,
};
use objc2_foundation::{
    NSArray, NSNotification, NSObject, NSObjectProtocol, NSRect, NSSize, NSString,
};

/// The seconds of the morph between the orb and the full panel: short,
/// since the panel is small and the content fades in after it.
pub(crate) const MORPH_SECONDS: f64 = 0.2;

/// A closure that a view or a target calls.
pub(crate) struct Hook<T: ?Sized>(RefCell<Option<Box<T>>>);

impl<T: ?Sized> Hook<T> {
    pub(crate) const fn new() -> Self {
        Self(RefCell::new(None))
    }

    pub(crate) fn set(&self, hook: Box<T>) {
        self.0.replace(Some(hook));
    }
}

impl Hook<dyn Fn()> {
    pub(crate) fn call(&self) {
        if let Some(hook) = self.0.borrow().as_ref() {
            hook();
        }
    }
}

impl Hook<dyn Fn(&Key)> {
    fn call(&self, key: &Key) {
        if let Some(hook) = self.0.borrow().as_ref() {
            hook(key);
        }
    }
}

impl Hook<dyn Fn(bool)> {
    fn call_with(&self, value: bool) {
        if let Some(hook) = self.0.borrow().as_ref() {
            hook(value);
        }
    }
}

impl<T: ?Sized> core::fmt::Debug for Hook<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Hook")
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing rules that this class breaks.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACFeedAction"]
    #[ivars = Hook<dyn Fn()>]
    #[derive(Debug)]
    pub(crate) struct ActionTarget;

    // SAFETY: the selector and its argument type match a control action.
    impl ActionTarget {
        #[unsafe(method(fire:))]
        fn fire(&self, _sender: Option<&AnyObject>) {
            // The action can rebuild the views and drop this target, so it
            // holds itself until the action ends.
            let _alive = self.retain();
            self.ivars().call();
        }
    }

    // SAFETY: NSObjectProtocol has no extra rules.
    unsafe impl NSObjectProtocol for ActionTarget {}
);

impl ActionTarget {
    /// A target that runs `action`.
    pub(crate) fn new(mtm: MainThreadMarker, action: Box<dyn Fn()>) -> Retained<Self> {
        let hook = Hook::new();
        hook.set(action);
        let this = Self::alloc(mtm).set_ivars(hook);
        // SAFETY: init is the designated initializer of NSObject.
        unsafe { msg_send![super(this), init] }
    }

    /// Makes `control` run the action of this target. The control holds the
    /// target weakly, so the caller keeps it.
    pub(crate) fn bind(&self, control: &NSControl) {
        // SAFETY: this target has the method fire:, and the caller keeps it alive.
        unsafe {
            control.setTarget(Some(self));
            control.setAction(Some(sel!(fire:)));
        }
    }

    /// Runs the action, as a click on the control does.
    pub(crate) fn run(&self) {
        let _alive = self.retain();
        self.ivars().call();
    }
}

/// A key command that the search field passes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Up,
    Down,
    Enter,
    Escape,
}

/// A key that reaches the panel window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    /// A command such as an arrow or Escape.
    Command(Command),
    /// Typed text.
    Text(String),
    /// Command-F.
    Find,
}

impl Command {
    fn of(selector: Sel) -> Option<Self> {
        [
            (sel!(moveUp:), Self::Up),
            (sel!(moveDown:), Self::Down),
            (sel!(insertNewline:), Self::Enter),
            (sel!(cancelOperation:), Self::Escape),
        ]
        .into_iter()
        .find_map(|(known, command)| (known == selector).then_some(command))
    }
}

/// The hooks of the search field.
#[derive(Debug)]
pub(crate) struct SearchHooks {
    /// The text changed.
    pub(crate) changed: Hook<dyn Fn()>,
    /// A key command came. The hook tells if it handled the command.
    pub(crate) command: Hook<dyn Fn(Command) -> bool>,
}

define_class!(
    // SAFETY: NSObject has no subclassing rules that this class breaks.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACFeedSearch"]
    #[ivars = SearchHooks]
    #[derive(Debug)]
    pub(crate) struct SearchDelegate;

    // SAFETY: NSObjectProtocol has no extra rules.
    unsafe impl NSObjectProtocol for SearchDelegate {}

    // SAFETY: the methods match the protocol's selectors and argument types.
    unsafe impl NSControlTextEditingDelegate for SearchDelegate {
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, _notification: &NSNotification) {
            let _alive = self.retain();
            self.ivars().changed.call();
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, _control: &NSControl, _view: &NSTextView, selector: Sel) -> Bool {
            let _alive = self.retain();
            let Some(command) = Command::of(selector) else {
                return Bool::NO;
            };
            let handled = self
                .ivars()
                .command
                .0
                .borrow()
                .as_ref()
                .is_some_and(|hook| hook(command));
            Bool::new(handled)
        }
    }

    // SAFETY: the protocol has only optional methods.
    unsafe impl NSTextFieldDelegate for SearchDelegate {}

    // SAFETY: the protocol has only optional methods.
    unsafe impl NSSearchFieldDelegate for SearchDelegate {}
);

impl SearchHooks {
    /// Runs the text hook, as a change of the text does.
    pub(crate) fn changed_now(&self) {
        self.changed.call();
    }
}

impl SearchDelegate {
    pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(SearchHooks {
            changed: Hook::new(),
            command: Hook::new(),
        });
        // SAFETY: init is the designated initializer of NSObject.
        unsafe { msg_send![super(this), init] }
    }
}

/// The hooks of the root view.
#[derive(Debug)]
pub(crate) struct RootHooks {
    /// The pointer came onto the view (`true`) or left it (`false`).
    pub(crate) hover: Hook<dyn Fn(bool)>,
    /// The user ended a resize of the window.
    pub(crate) resized: Hook<dyn Fn()>,
    /// The size of the view changed.
    pub(crate) sized: Hook<dyn Fn()>,
    /// The user clicked the view where no control is.
    pub(crate) clicked: Hook<dyn Fn()>,
}

define_class!(
    // SAFETY: NSView has no subclassing rules that this class breaks.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACFeedRootView"]
    #[ivars = RootHooks]
    #[derive(Debug)]
    pub(crate) struct RootView;

    // SAFETY: the selectors and their argument types match NSView and NSResponder.
    impl RootView {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.ivars().hover.call_with(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().hover.call_with(false);
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            let _alive = self.retain();
            self.ivars().clicked.call();
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            // SAFETY: the superclass implements this method.
            let () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.ivars().sized.call();
        }

        #[unsafe(method(viewDidEndLiveResize))]
        fn view_did_end_live_resize(&self) {
            // SAFETY: the superclass implements this method.
            let () = unsafe { msg_send![super(self), viewDidEndLiveResize] };
            self.ivars().resized.call();
        }
    }
);

impl RootView {
    /// A view that tells when the pointer comes and goes, even while the
    /// app is not active.
    pub(crate) fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RootHooks {
            hover: Hook::new(),
            resized: Hook::new(),
            sized: Hook::new(),
            clicked: Hook::new(),
        });
        // SAFETY: initWithFrame: is the designated initializer of NSView.
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        let options = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the view owns the area, and the area holds it weakly.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                options,
                Some(&view),
                None,
            )
        };
        view.addTrackingArea(&area);
        view
    }
}

define_class!(
    // SAFETY: NSView has no subclassing rules that this class breaks.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACFeedFlippedView"]
    #[derive(Debug)]
    pub(crate) struct FlippedView;

    // SAFETY: the selector and its return type match NSView.
    impl FlippedView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl FlippedView {
    /// A view whose origin is at the top left, so a scroll view starts at
    /// the top of its document.
    pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: init is the designated initializer chain of NSView.
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    // SAFETY: NSBox has no subclassing rules that this class breaks.
    #[unsafe(super(NSBox, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACFeedCard"]
    #[ivars = Hook<dyn Fn()>]
    #[derive(Debug)]
    pub(crate) struct CardView;

    // SAFETY: the selectors and their argument types match NSView,
    // NSResponder and NSAccessibility.
    impl CardView {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            self.press();
        }

        #[unsafe(method(accessibilityPerformPress))]
        fn accessibility_perform_press(&self) -> bool {
            self.press();
            true
        }
    }
);

impl CardView {
    /// A card that runs `on_click` when the user clicks it.
    pub(crate) fn new(mtm: MainThreadMarker, on_click: Box<dyn Fn()>) -> Retained<Self> {
        let hook = Hook::new();
        hook.set(on_click);
        let this = Self::alloc(mtm).set_ivars(hook);
        // SAFETY: init is the designated initializer chain of NSBox.
        unsafe { msg_send![super(this), init] }
    }

    /// Runs the click action.
    pub(crate) fn press(&self) {
        let _alive = self.retain();
        self.ivars().call();
    }
}

/// The side of the dash's hit target: large enough to hit with ease.
pub(crate) const DASH_SIDE: f64 = 28.0;

/// The state of the dash: its action and whether the pointer is on it.
#[derive(Debug)]
pub(crate) struct DashState {
    action: Hook<dyn Fn()>,
    lit: Cell<bool>,
}

define_class!(
    // SAFETY: NSView has no subclassing rules that this class breaks.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACFeedDash"]
    #[ivars = DashState]
    #[derive(Debug)]
    pub(crate) struct DashButton;

    // SAFETY: the selectors and their argument types match NSView,
    // NSResponder and NSAccessibility.
    impl DashButton {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.light(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.light(false);
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            self.press();
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            self.addCursorRect_cursor(self.bounds(), &NSCursor::pointingHandCursor());
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn view_did_change_effective_appearance(&self) {
            // SAFETY: the superclass implements this method.
            let () = unsafe { msg_send![super(self), viewDidChangeEffectiveAppearance] };
            self.light(self.ivars().lit.get());
        }

        #[unsafe(method(accessibilityPerformPress))]
        fn accessibility_perform_press(&self) -> bool {
            self.press();
            true
        }
    }
);

impl DashButton {
    /// A [`DASH_SIDE`] square button that shows `image` in its middle and
    /// runs `action` on a click. A soft circle shows behind it while the
    /// pointer is on it, and the pointer turns into a hand.
    pub(crate) fn new(
        mtm: MainThreadMarker,
        image: Option<&NSImage>,
        help: &str,
        action: Box<dyn Fn()>,
    ) -> Retained<Self> {
        let hook = Hook::new();
        hook.set(action);
        let this = Self::alloc(mtm).set_ivars(DashState {
            action: hook,
            lit: Cell::new(false),
        });
        // SAFETY: init is the designated initializer chain of NSView.
        let dash: Retained<Self> = unsafe { msg_send![super(this), init] };
        dash.setWantsLayer(true);
        dash.setTranslatesAutoresizingMaskIntoConstraints(false);
        for side in [dash.widthAnchor(), dash.heightAnchor()] {
            side.constraintEqualToConstant(DASH_SIDE).setActive(true);
        }
        let glyph = NSImageView::new(mtm);
        glyph.setImage(image);
        glyph.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        dash.addSubview(&glyph);
        glyph.setTranslatesAutoresizingMaskIntoConstraints(false);
        glyph
            .centerXAnchor()
            .constraintEqualToAnchor(&dash.centerXAnchor())
            .setActive(true);
        glyph
            .centerYAnchor()
            .constraintEqualToAnchor(&dash.centerYAnchor())
            .setActive(true);
        let label = NSString::from_str(help);
        dash.setToolTip(Some(&label));
        dash.setAccessibilityElement(true);
        // SAFETY: the constant is a role name, which AppKit defines.
        dash.setAccessibilityRole(Some(unsafe { NSAccessibilityButtonRole }));
        dash.setAccessibilityLabel(Some(&label));
        let options = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the view owns the area, and the area holds it weakly.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                options,
                Some(&dash),
                None,
            )
        };
        dash.addTrackingArea(&area);
        dash
    }

    /// Runs the action, as a click does.
    pub(crate) fn press(&self) {
        let _alive = self.retain();
        self.ivars().action.call();
    }

    /// Shows the soft circle behind the dash (`true`) or hides it.
    pub(crate) fn light(&self, on: bool) {
        self.ivars().lit.set(on);
        let Some(layer) = self.layer() else {
            return;
        };
        layer.setCornerRadius(DASH_SIDE / 2.0);
        // A soft circle stays under the glyph, so the control reads as one
        // at a glance, and grows stronger under the pointer.
        let color = Cell::new(None);
        let block = block2::StackBlock::new(|| {
            let fill = if on {
                NSColor::tertiaryLabelColor()
            } else {
                NSColor::quaternaryLabelColor()
            };
            color.set(Some(fill.CGColor()));
        });
        // The color follows the panel's light or dark mode.
        self.effectiveAppearance()
            .performAsCurrentDrawingAppearance(&block);
        layer.setBackgroundColor(color.take().as_deref());
    }

    /// Tells if the soft circle shows.
    pub(crate) fn is_lit(&self) -> bool {
        self.ivars().lit.get()
    }
}

define_class!(
    // SAFETY: NSPanel has no subclassing rules that this class breaks.
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ACFeedWindow"]
    #[ivars = Hook<dyn Fn(&Key)>]
    #[derive(Debug)]
    pub(crate) struct FeedWindow;

    // SAFETY: the selectors and their argument types match NSWindow and NSResponder.
    impl FeedWindow {
        /// The panel has no title bar, but the search field needs the keys.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        /// Keys that reach the window while no field has the focus: text
        /// opens the search with it, and the arrows, Return and Escape act
        /// on the feed.
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            let _alive = self.retain();
            let find = event
                .modifierFlags()
                .contains(NSEventModifierFlags::Command)
                && event
                    .charactersIgnoringModifiers()
                    .is_some_and(|keys| keys.to_string().eq_ignore_ascii_case("f"));
            if find {
                self.ivars().call(&Key::Find);
            } else {
                self.interpretKeyEvents(&NSArray::from_slice(&[event]));
            }
        }

        #[unsafe(method(insertText:))]
        fn insert_text(&self, text: &AnyObject) {
            let _alive = self.retain();
            let text = text
                .downcast_ref::<NSString>()
                .map_or_default(NSString::to_string);
            if !text.trim().is_empty() {
                self.ivars().call(&Key::Text(text));
            }
        }

        #[unsafe(method(doCommandBySelector:))]
        fn do_command_by_selector(&self, selector: Sel) {
            let _alive = self.retain();
            if let Some(command) = Command::of(selector) {
                self.ivars().call(&Key::Command(command));
            }
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            let _alive = self.retain();
            self.ivars().call(&Key::Command(Command::Escape));
        }
    }
);

impl FeedWindow {
    /// A panel with `style`. Keys do nothing until [`Self::on_key`].
    pub(crate) fn new(
        mtm: MainThreadMarker,
        frame: NSRect,
        style: NSWindowStyleMask,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Hook::new());
        // SAFETY: this is the designated initializer of NSWindow, with valid arguments.
        unsafe {
            msg_send![super(this), initWithContentRect: frame, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false]
        }
    }

    /// Sets what the keys do.
    pub(crate) fn on_key(&self, hook: Box<dyn Fn(&Key)>) {
        self.ivars().set(hook);
    }
}

#[cfg(test)]
mod tests {
    use objc2::sel;

    use super::Command;

    #[test]
    fn the_search_field_passes_on_the_arrows_return_and_escape() {
        assert_eq!(Command::of(sel!(moveDown:)), Some(Command::Down));
        assert_eq!(Command::of(sel!(cancelOperation:)), Some(Command::Escape));
        assert_eq!(Command::of(sel!(insertTab:)), None);
    }
}
