//! One note card. Folded, it shows the kind symbol, the title, the source
//! line, the play button and the chevron. A click or the chevron expands
//! the summary and the body.

use std::rc::Rc;

use objc2::rc::Retained;
use objc2_app_kit::{
    NSAccessibility, NSBoxType, NSButton, NSColor, NSLayoutAttribute, NSStackView, NSTextField,
    NSTitlePosition, NSUserInterfaceLayoutOrientation, NSView,
};
use objc2_foundation::NSSize;

use notes_feed::{kind_style, source_line};
use notes_feed_contract::FeedNote;

use super::panel::{Feed, INSET, on_feed};
use super::ring::Ring;
use super::views::{ActionTarget, CardView};
use super::widgets::{Text, icon_button, label, ns, stack, symbol, tint_color};

/// The points between the card edge and its content.
const PAD: f64 = 12.0;
/// The side of the kind symbol.
const ICON: f64 = 16.0;

/// The views of one card.
#[derive(Debug)]
pub(crate) struct Card {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) view: Retained<CardView>,
    pub(crate) detail: Retained<NSStackView>,
    /// The chevron that expands and folds the card.
    pub(crate) chevron: Retained<NSButton>,
    /// The target of the chevron. The button holds it weakly, so the card
    /// keeps it.
    pub(crate) fold: Retained<ActionTarget>,
    /// The play button, if a speaker is there.
    pub(crate) play: Option<Play>,
}

/// The play button and its progress ring.
#[derive(Debug)]
pub(crate) struct Play {
    pub(crate) button: Retained<NSButton>,
    pub(crate) ring: Ring,
    /// The button holds its target weakly, so the card keeps it.
    pub(crate) target: Retained<ActionTarget>,
}

/// The side of the play button and its ring.
const PLAY: f64 = 24.0;

/// Builds the play button of note `id`: a symbol inside a thin ring.
fn play_button(feed: &Rc<Feed>, id: &str) -> (Retained<NSView>, Play) {
    let mtm = feed.mtm();
    let to_play = id.to_owned();
    let target = on_feed(mtm, &Rc::downgrade(feed), move |owner| owner.play(&to_play));
    let button = icon_button(mtm, "play.fill", "Прочитать вслух", &target);
    let ring = Ring::new(mtm, PLAY);
    ring.view.setHidden(true);
    ring.view
        .widthAnchor()
        .constraintEqualToConstant(PLAY)
        .setActive(true);
    ring.view
        .heightAnchor()
        .constraintEqualToConstant(PLAY)
        .setActive(true);
    let holder = NSView::new(mtm);
    holder.setTranslatesAutoresizingMaskIntoConstraints(false);
    holder
        .widthAnchor()
        .constraintEqualToConstant(PLAY)
        .setActive(true);
    holder
        .heightAnchor()
        .constraintEqualToConstant(PLAY)
        .setActive(true);
    let parts: [&NSView; 2] = [&ring.view, &button];
    for part in parts {
        holder.addSubview(part);
        part.setTranslatesAutoresizingMaskIntoConstraints(false);
        part.centerXAnchor()
            .constraintEqualToAnchor(&holder.centerXAnchor())
            .setActive(true);
        part.centerYAnchor()
            .constraintEqualToAnchor(&holder.centerYAnchor())
            .setActive(true);
    }
    (
        holder,
        Play {
            button,
            ring,
            target,
        },
    )
}

/// The width that the card's insets take from a full-width label.
const CARD_TAKES: f64 = 2.0f64.mul_add(PAD, 2.0 * INSET);

/// The header row of a card and the parts that the card keeps.
struct Header {
    row: Retained<NSStackView>,
    title: Retained<NSTextField>,
    /// The width that the other header parts take from the title.
    title_takes: f64,
    chevron: Retained<NSButton>,
    fold: Retained<ActionTarget>,
    play: Option<Play>,
}

/// The card's box, which expands the card on a click.
fn card_view(feed: &Rc<Feed>, id: &str) -> Retained<CardView> {
    let weak = Rc::downgrade(feed);
    let click_id = id.to_owned();
    let view = CardView::new(
        feed.mtm(),
        Box::new(move || {
            if let Some(owner) = weak.upgrade() {
                owner.toggle(&click_id);
            }
        }),
    );
    view.setBoxType(NSBoxType::Custom);
    view.setTitlePosition(NSTitlePosition::NoTitle);
    view.setCornerRadius(12.0);
    view.setBorderWidth(0.0);
    view.setBorderColor(&NSColor::controlAccentColor());
    view.setFillColor(&NSColor::quaternarySystemFillColor());
    view.setContentViewMargins(NSSize::ZERO);
    view
}

/// The header: the kind symbol, the title, the play button and the chevron.
fn header(feed: &Rc<Feed>, note: &FeedNote, expanded: bool) -> Header {
    let mtm = feed.mtm();
    let style = kind_style(&note.kind);
    let icon = symbol(
        mtm,
        style.symbol,
        style.label,
        &tint_color(style.tint),
        ICON,
    );
    let title = label(mtm, &note.title, Text::Title, 2);
    let mut header_views: Vec<Retained<NSView>> = vec![
        Retained::clone(&icon).into_super().into_super(),
        Retained::clone(&title).into_super().into_super(),
    ];
    let mut title_takes = CARD_TAKES + ICON + 8.0;
    let play = feed.has_speaker().then(|| {
        let (holder, play) = play_button(feed, &note.id);
        header_views.push(holder);
        title_takes += PLAY + 8.0;
        play
    });
    let fold_id = note.id.clone();
    let fold = on_feed(mtm, &Rc::downgrade(feed), move |owner| {
        owner.toggle(&fold_id);
    });
    let chevron = icon_button(mtm, chevron_symbol(expanded), "Развернуть", &fold);
    header_views.push(Retained::clone(&chevron).into_super().into_super());
    title_takes += 16.0 + 8.0;
    let header_refs: Vec<&NSView> = header_views.iter().map(|part| &**part).collect();
    let row = stack(
        mtm,
        NSUserInterfaceLayoutOrientation::Horizontal,
        8.0,
        &header_refs,
    );
    row.setAlignment(NSLayoutAttribute::CenterY);
    Header {
        row,
        title,
        title_takes,
        chevron,
        fold,
        play,
    }
}

/// Builds the card of `note`.
pub(crate) fn build(feed: &Rc<Feed>, note: &FeedNote, offset_s: i32) -> Card {
    let mtm = feed.mtm();
    let style = kind_style(&note.kind);
    let id = note.id.clone();
    let view = card_view(feed, &id);
    let expanded = feed.is_expanded(&id);
    let Header {
        row: header,
        title,
        title_takes,
        chevron,
        fold,
        play,
    } = header(feed, note, expanded);
    let meta = label(
        mtm,
        &format!("{} · {}", style.label, source_line(note, offset_s)),
        Text::Meta,
        1,
    );

    let detail = details(feed, note);
    detail.setHidden(!expanded);

    let content = stack(
        mtm,
        NSUserInterfaceLayoutOrientation::Vertical,
        4.0,
        &[&header, &meta, &detail],
    );
    content.setAlignment(NSLayoutAttribute::Leading);
    for wide in [&*header, &*detail] {
        wide.widthAnchor()
            .constraintEqualToAnchor(&content.widthAnchor())
            .setActive(true);
    }
    if let Some(inner) = view.contentView() {
        inner.addSubview(&content);
        super::widgets::fill(&content, &inner, PAD);
    }

    wrap_labels(feed, &title, title_takes, &detail);

    view.setAccessibilityElement(true);
    view.setAccessibilityLabel(Some(&ns(&format!(
        "{}: {}. {} {}",
        style.label,
        note.title,
        note.summary,
        source_line(note, offset_s)
    ))));
    view.setAccessibilityHelp(Some(&ns("Нажмите, чтобы раскрыть заметку")));

    Card {
        id,
        title: note.title.clone(),
        view,
        detail,
        chevron,
        fold,
        play,
    }
}

/// Sets the wrap width of the card's labels, and keeps them for a resize.
fn wrap_labels(feed: &Feed, title: &Retained<NSTextField>, takes: f64, detail: &NSStackView) {
    let width = feed.text_width();
    let mut wrapped = feed.wrapped.borrow_mut();
    title.setPreferredMaxLayoutWidth((width - takes).max(60.0));
    wrapped.push((Retained::clone(title), takes));
    for field in detail_labels(detail) {
        field.setPreferredMaxLayoutWidth((width - CARD_TAKES).max(60.0));
        wrapped.push((field, CARD_TAKES));
    }
}

/// The wrapping labels directly in the detail stack.
fn detail_labels(detail: &NSStackView) -> Vec<Retained<NSTextField>> {
    detail
        .arrangedSubviews()
        .iter()
        .filter_map(|part| part.downcast::<NSTextField>().ok())
        .collect()
}

/// The details of `note`: the summary and the body.
fn details(feed: &Rc<Feed>, note: &FeedNote) -> Retained<NSStackView> {
    let mtm = feed.mtm();
    let detail = stack(mtm, NSUserInterfaceLayoutOrientation::Vertical, 6.0, &[]);
    detail.setAlignment(NSLayoutAttribute::Leading);
    if !note.summary.trim().is_empty() {
        detail.addArrangedSubview(&label(mtm, &note.summary, Text::Body, 0));
    }
    if !note.body.trim().is_empty() && note.body.trim() != note.summary.trim() {
        let body = label(mtm, &note.body, Text::Body, 0);
        body.setTextColor(Some(&NSColor::labelColor()));
        detail.addArrangedSubview(&body);
    }
    detail
}

/// The symbol of the chevron: down to expand, up to fold.
pub(crate) const fn chevron_symbol(expanded: bool) -> &'static str {
    if expanded {
        "chevron.up"
    } else {
        "chevron.down"
    }
}

/// The local time zone offset, as the feed uses it.
pub(crate) fn feed_offset() -> i32 {
    i32::try_from(objc2_foundation::NSTimeZone::localTimeZone().secondsFromGMT()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::CARD_TAKES;

    #[test]
    fn a_full_width_label_loses_the_panel_and_card_insets() {
        assert!((CARD_TAKES - 52.0).abs() < 1e-9);
    }
}
