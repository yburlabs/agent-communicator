//! Small builders for the views of the feed: labels, symbols, buttons,
//! chips and Auto Layout pins.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAccessibility, NSBox, NSBoxType, NSButton, NSButtonType, NSCellImagePosition, NSColor,
    NSControlSize, NSControlStateValueOff, NSControlStateValueOn, NSFont, NSImage, NSImageView,
    NSLayoutConstraintOrientation, NSLineBreakMode, NSStackView, NSTextField, NSTitlePosition,
    NSUserInterfaceLayoutOrientation, NSView,
};
use objc2_foundation::{NSSize, NSString};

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

/// A small borderless button with `title` on one line, and the SF Symbol
/// `name` in front if it is not empty. `target` runs on a click.
pub(crate) fn text_button(
    mtm: MainThreadMarker,
    title: &str,
    name: &str,
    target: &ActionTarget,
) -> Retained<NSButton> {
    let button = NSButton::new(mtm);
    button.setTitle(&ns(title));
    button.setBordered(false);
    button.setControlSize(NSControlSize::Small);
    button.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    button.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    button.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
    if let Some(image) = (!name.is_empty())
        .then(|| symbol_image(name, title))
        .flatten()
    {
        button.setImage(Some(&image));
        button.setImagePosition(NSCellImagePosition::ImageLeading);
    }
    button.setContentCompressionResistancePriority_forOrientation(
        750.0,
        NSLayoutConstraintOrientation::Horizontal,
    );
    target.bind(&button);
    button
}

/// The height of a filter chip.
const CHIP_HEIGHT: f64 = 24.0;

/// A filter chip: a capsule with a toggle button that `target` flips. The
/// capsule is a custom box, so it draws its fill in light and dark mode,
/// under Increase Contrast and offscreen.
pub(crate) fn chip(
    mtm: MainThreadMarker,
    title: &str,
    name: &str,
    tint: Option<Tint>,
    target: &ActionTarget,
) -> (Retained<NSBox>, Retained<NSButton>) {
    let button = text_button(mtm, title, name, target);
    button.setButtonType(NSButtonType::PushOnPushOff);
    let capsule = NSBox::new(mtm);
    capsule.setBoxType(NSBoxType::Custom);
    capsule.setTitlePosition(NSTitlePosition::NoTitle);
    capsule.setBorderWidth(0.0);
    capsule.setCornerRadius(CHIP_HEIGHT / 2.0);
    capsule.setContentViewMargins(NSSize::ZERO);
    if let Some(inner) = capsule.contentView() {
        inner.addSubview(&button);
        button.setTranslatesAutoresizingMaskIntoConstraints(false);
        button
            .leadingAnchor()
            .constraintEqualToAnchor_constant(&inner.leadingAnchor(), 10.0)
            .setActive(true);
        button
            .trailingAnchor()
            .constraintEqualToAnchor_constant(&inner.trailingAnchor(), -10.0)
            .setActive(true);
        button
            .centerYAnchor()
            .constraintEqualToAnchor(&inner.centerYAnchor())
            .setActive(true);
    }
    capsule.setTranslatesAutoresizingMaskIntoConstraints(false);
    capsule
        .heightAnchor()
        .constraintEqualToConstant(CHIP_HEIGHT)
        .setActive(true);
    set_chip(&capsule, &button, tint, false);
    (capsule, button)
}

/// Shows a chip as on or off. An on chip takes the accent color; an off
/// chip a soft fill of its tint, or gray without one. A borderless button tints its
/// title and its symbol with `contentTintColor`.
pub(crate) fn set_chip(capsule: &NSBox, button: &NSButton, tint: Option<Tint>, on: bool) {
    button.setState(if on {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    let (fill, text) = if on {
        (
            NSColor::controlAccentColor(),
            NSColor::alternateSelectedControlTextColor(),
        )
    } else {
        // A tinted text can be hard to read, such as yellow on light glass,
        // so the tint goes to a soft fill and the text stays a label color.
        (
            tint.map_or_else(NSColor::quaternarySystemFillColor, |tint| {
                tint_color(tint).colorWithAlphaComponent(0.16)
            }),
            NSColor::labelColor(),
        )
    };
    capsule.setFillColor(&fill);
    button.setContentTintColor(Some(&text));
    button.setAccessibilityValueDescription(Some(&ns(if on {
        "включён"
    } else {
        "выключен"
    })));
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
