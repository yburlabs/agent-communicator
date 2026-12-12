//! Small builders for the views of the feed: labels, symbols, buttons and
//! Auto Layout pins.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAccessibility, NSButton, NSCellImagePosition, NSColor, NSFont, NSImage, NSImageView,
    NSLayoutConstraintOrientation, NSLineBreakMode, NSStackView, NSTextField,
    NSUserInterfaceLayoutOrientation, NSView,
};
use objc2_foundation::NSString;

use notes_feed::Tint;

use super::views::ActionTarget;

/// An `NSString` from `text`.
pub(crate) fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

/// The text styles of the feed.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Text {
    /// A card title: 13 points, bold.
    Title,
    /// A summary or a body: 12 points.
    Body,
    /// A small gray line: 11 points.
    Meta,
    /// A day heading: 12 points, bold, gray.
    Heading,
    /// The empty state heading: 15 points, bold.
    Big,
}

/// A label of `style`. With `lines` > 1 it wraps to at most that many
/// lines; with 0 it wraps with no limit.
pub(crate) fn label(
    mtm: MainThreadMarker,
    text: &str,
    style: Text,
    lines: isize,
) -> Retained<NSTextField> {
    let field = if lines == 1 {
        NSTextField::labelWithString(&ns(text), mtm)
    } else {
        NSTextField::wrappingLabelWithString(&ns(text), mtm)
    };
    let (font, color) = match style {
        Text::Title => (NSFont::boldSystemFontOfSize(13.0), NSColor::labelColor()),
        Text::Body => (
            NSFont::systemFontOfSize(12.0),
            NSColor::secondaryLabelColor(),
        ),
        Text::Meta => (
            NSFont::systemFontOfSize(11.0),
            NSColor::tertiaryLabelColor(),
        ),
        Text::Heading => (
            NSFont::boldSystemFontOfSize(12.0),
            NSColor::secondaryLabelColor(),
        ),
        Text::Big => (NSFont::boldSystemFontOfSize(15.0), NSColor::labelColor()),
    };
    field.setFont(Some(&font));
    field.setTextColor(Some(&color));
    field.setSelectable(false);
    if lines == 1 {
        field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    } else {
        field.setMaximumNumberOfLines(lines);
    }
    // A long text wraps or truncates; it never widens the panel.
    field.setContentCompressionResistancePriority_forOrientation(
        250.0,
        NSLayoutConstraintOrientation::Horizontal,
    );
    field.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
    field
}

/// The system color of `tint`. It follows light and dark mode and
/// Increase Contrast.
pub(crate) fn tint_color(tint: Tint) -> Retained<NSColor> {
    match tint {
        Tint::Blue => NSColor::systemBlueColor(),
        Tint::Green => NSColor::systemGreenColor(),
        Tint::Orange => NSColor::systemOrangeColor(),
        Tint::Purple => NSColor::systemPurpleColor(),
        Tint::Pink => NSColor::systemPinkColor(),
        Tint::Teal => NSColor::systemTealColor(),
        Tint::Yellow => NSColor::systemYellowColor(),
        Tint::Red => NSColor::systemRedColor(),
        Tint::Indigo => NSColor::systemIndigoColor(),
        Tint::Mint => NSColor::systemMintColor(),
        Tint::Gray => NSColor::systemGrayColor(),
    }
}

/// The SF Symbol `name`, described as `description` for `VoiceOver`.
pub(crate) fn symbol_image(name: &str, description: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(name), Some(&ns(description)))
}

/// An image view of the SF Symbol `name` in `color`, `side` points square.
pub(crate) fn symbol(
    mtm: MainThreadMarker,
    name: &str,
    description: &str,
    color: &NSColor,
    side: f64,
) -> Retained<NSImageView> {
    let view = symbol_image(name, description).map_or_else(
        || NSImageView::new(mtm),
        |image| NSImageView::imageViewWithImage(&image, mtm),
    );
    view.setContentTintColor(Some(color));
    view.setTranslatesAutoresizingMaskIntoConstraints(false);
    view.widthAnchor()
        .constraintEqualToConstant(side)
        .setActive(true);
    view.heightAnchor()
        .constraintEqualToConstant(side)
        .setActive(true);
    view
}

/// A small borderless button with the SF Symbol `name` and `help` as its
/// tooltip and `VoiceOver` label. `target` runs on a click.
pub(crate) fn icon_button(
    mtm: MainThreadMarker,
    name: &str,
    help: &str,
    target: &ActionTarget,
) -> Retained<NSButton> {
    let button = NSButton::new(mtm);
    if let Some(image) = symbol_image(name, help) {
        button.setImage(Some(&image));
    }
    button.setImagePosition(NSCellImagePosition::ImageOnly);
    button.setBordered(false);
    button.setToolTip(Some(&ns(help)));
    button.setAccessibilityLabel(Some(&ns(help)));
    button.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
    target.bind(&button);
    button
}

/// A stack of `views` along `orientation`, `spacing` points apart.
pub(crate) fn stack(
    mtm: MainThreadMarker,
    orientation: NSUserInterfaceLayoutOrientation,
    spacing: f64,
    views: &[&NSView],
) -> Retained<NSStackView> {
    let stack = NSStackView::new(mtm);
    stack.setOrientation(orientation);
    stack.setSpacing(spacing);
    for view in views {
        stack.addArrangedSubview(view);
    }
    stack
}

/// Pins the four edges of `child` to `parent`, `inset` points inside.
pub(crate) fn fill(child: &NSView, parent: &NSView, inset: f64) {
    child.setTranslatesAutoresizingMaskIntoConstraints(false);
    child
        .leadingAnchor()
        .constraintEqualToAnchor_constant(&parent.leadingAnchor(), inset)
        .setActive(true);
    child
        .trailingAnchor()
        .constraintEqualToAnchor_constant(&parent.trailingAnchor(), -inset)
        .setActive(true);
    child
        .topAnchor()
        .constraintEqualToAnchor_constant(&parent.topAnchor(), inset)
        .setActive(true);
    child
        .bottomAnchor()
        .constraintEqualToAnchor_constant(&parent.bottomAnchor(), -inset)
        .setActive(true);
}
