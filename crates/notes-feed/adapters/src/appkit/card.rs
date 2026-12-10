//! One note card. Folded, it shows the kind symbol, the title, the source
//! line, the play button and the chevron. A click or the chevron expands
//! the details: the summary, the body, the entities, the tags, the links,
//! «Источник» and the actions.

use std::rc::Rc;

use objc2::rc::Retained;
use objc2_app_kit::{
    NSAccessibility, NSBoxType, NSButton, NSColor, NSLayoutAttribute, NSStackView, NSTextField,
    NSTitlePosition, NSUserInterfaceLayoutOrientation, NSView,
};
use objc2_foundation::NSSize;

use notes_feed::{kind_style, relation_label, source_line, turn_line};
use notes_feed_contract::FeedNote;

use super::panel::{Feed, INSET, on_feed};
use super::ring::Ring;
use super::views::{ActionTarget, CardView};
use super::widgets::{Text, icon_button, label, ns, stack, symbol, text_button, tint_color};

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
    pub(crate) turns: Retained<NSTextField>,
    /// The chevron that expands and folds the card.
    pub(crate) chevron: Retained<NSButton>,
    /// The play button, if a speaker is there.
    pub(crate) play: Option<Play>,
    /// The titles of the detail buttons and their targets. The buttons hold
    /// the targets weakly, so the card keeps them.
    pub(crate) buttons: Vec<(String, Retained<ActionTarget>)>,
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

/// The header: the kind symbol, the title, the pin, the play button and the
/// chevron.
fn header(feed: &Rc<Feed>, note: &FeedNote, expanded: bool) -> Header {
    let mtm = feed.mtm();
    let style = kind_style(&note.kind);
    let (icon_name, icon_color) = if note.done {
        ("checkmark.circle.fill", NSColor::systemGreenColor())
    } else {
        (style.symbol, tint_color(style.tint))
    };
    let icon = symbol(mtm, icon_name, style.label, &icon_color, ICON);
    let title = label(mtm, &note.title, Text::Title, 2);
    if note.done {
        title.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    let mut header_views: Vec<Retained<NSView>> = vec![
        Retained::clone(&icon).into_super().into_super(),
        Retained::clone(&title).into_super().into_super(),
    ];
    let mut title_takes = CARD_TAKES + ICON + 8.0;
    if note.pinned {
        let pin = symbol(
            mtm,
            "pin.fill",
            "Закреплена",
            &NSColor::systemOrangeColor(),
            12.0,
        );
        header_views.push(pin.into_super().into_super());
        title_takes += 12.0 + 8.0;
    }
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
    let state = if note.done { " · Сделано" } else { "" };
    let meta = label(
        mtm,
        &format!("{}{state} · {}", style.label, source_line(note, offset_s)),
        Text::Meta,
        1,
    );

    let mut buttons = vec![("Развернуть".to_owned(), fold)];
    let detail = details(feed, note, &mut buttons);
    let turns = label(mtm, "", Text::Meta, 0);
    turns.setTextColor(Some(&NSColor::secondaryLabelColor()));
    turns.setHidden(true);
    let before_actions = isize::try_from(detail.arrangedSubviews().count()).unwrap_or(1) - 1;
    detail.insertArrangedSubview_atIndex(&turns, before_actions.max(0));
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

    wrap_labels(feed, [(&title, title_takes), (&turns, CARD_TAKES)], &detail);

    view.setAccessibilityElement(true);
    view.setAccessibilityLabel(Some(&ns(&format!(
        "{}: {}. {} {}",
        style.label,
        note.title,
        note.summary,
        source_line(note, offset_s)
    ))));
    view.setAccessibilityHelp(Some(&ns("Нажмите, чтобы раскрыть заметку")));

    let card = Card {
        id,
        title: note.title.clone(),
        view,
        detail,
        turns,
        chevron,
        play,
        buttons,
    };
    if feed.is_source_open(&card.id) {
        fill_turns(feed, &card);
        card.turns.setHidden(false);
    }
    card
}

/// Sets the wrap width of the card's labels, and keeps them for a resize.
fn wrap_labels(feed: &Feed, fields: [(&Retained<NSTextField>, f64); 2], detail: &NSStackView) {
    let width = feed.text_width();
    let mut wrapped = feed.wrapped.borrow_mut();
    for (field, takes) in fields {
        field.setPreferredMaxLayoutWidth((width - takes).max(60.0));
        wrapped.push((Retained::clone(field), takes));
    }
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

/// The details of `note`: the body, the entities, the tags, the links,
/// «Источник» and the actions.
fn details(
    feed: &Rc<Feed>,
    note: &FeedNote,
    buttons: &mut Vec<(String, Retained<ActionTarget>)>,
) -> Retained<NSStackView> {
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
    if !note.entities.is_empty() {
        let line = format!("Про: {}", note.entities.join(", "));
        detail.addArrangedSubview(&label(mtm, &line, Text::Meta, 0));
    }
    if !note.tags.is_empty() {
        let tags: Vec<String> = note.tags.iter().map(|tag| format!("#{tag}")).collect();
        detail.addArrangedSubview(&label(mtm, &tags.join(" "), Text::Meta, 0));
    }
    add_links(feed, note, &detail, buttons);
    detail.addArrangedSubview(&actions(feed, note, buttons));
    detail
}

/// The buttons that open the linked notes.
fn add_links(
    feed: &Rc<Feed>,
    note: &FeedNote,
    detail: &NSStackView,
    buttons: &mut Vec<(String, Retained<ActionTarget>)>,
) {
    let mtm = feed.mtm();
    let weak = Rc::downgrade(feed);
    for link in &note.links {
        let arrow = if link.incoming { "←" } else { "→" };
        let relation = relation_label(&link.relation);
        let title = if link.relation == "about" {
            format!("{arrow} {}", link.title)
        } else {
            format!("{arrow} {} · {relation}", link.title)
        };
        let to = link.note_id.clone();
        let target = on_feed(mtm, &weak, move |owner| owner.jump(&to));
        let button = text_button(mtm, &title, "", &target);
        button.setBordered(false);
        button.setContentTintColor(Some(&NSColor::linkColor()));
        button.setToolTip(Some(&ns("Перейти к заметке")));
        detail.addArrangedSubview(&button);
        buttons.push((title, target));
    }
}

/// What an action button does to the feed.
type Run = Box<dyn Fn(&Rc<Feed>)>;

/// The row of actions: «Источник», pin, done and copy.
fn actions(
    feed: &Rc<Feed>,
    note: &FeedNote,
    buttons: &mut Vec<(String, Retained<ActionTarget>)>,
) -> Retained<NSStackView> {
    let mtm = feed.mtm();
    let weak = Rc::downgrade(feed);
    let style = kind_style(&note.kind);
    let mut actions: Vec<Retained<NSView>> = Vec::new();
    let mut action = |title: &str, name: &str, run: Run| {
        let target = on_feed(mtm, &weak, move |owner| run(owner));
        let button = text_button(mtm, title, name, &target);
        actions.push(button.into_super().into_super());
        buttons.push((title.to_owned(), target));
    };
    let source_id = note.id.clone();
    action(
        "Источник",
        "waveform",
        Box::new(move |owner| owner.toggle_source(&source_id)),
    );
    let (pin_title, pin_symbol) = if note.pinned {
        ("Открепить", "pin.slash")
    } else {
        ("Закрепить", "pin")
    };
    let pin_id = note.id.clone();
    action(
        pin_title,
        pin_symbol,
        Box::new(move |owner| owner.set_pinned(&pin_id)),
    );
    if style.can_be_done {
        let (done_title, done_symbol) = if note.done {
            ("Вернуть", "arrow.uturn.backward")
        } else {
            ("Сделано", "checkmark")
        };
        let done_id = note.id.clone();
        action(
            done_title,
            done_symbol,
            Box::new(move |owner| owner.set_done(&done_id)),
        );
    }
    let copy_id = note.id.clone();
    let copy = on_feed(mtm, &weak, move |owner| owner.copy(&copy_id));
    let copy_button = icon_button(mtm, "doc.on.doc", "Копировать", &copy);
    actions.push(copy_button.into_super().into_super());
    buttons.push(("Копировать".to_owned(), copy));
    let refs: Vec<&NSView> = actions.iter().map(|part| &**part).collect();
    stack(
        mtm,
        NSUserInterfaceLayoutOrientation::Horizontal,
        6.0,
        &refs,
    )
}

/// The symbol of the chevron: down to expand, up to fold.
pub(crate) const fn chevron_symbol(expanded: bool) -> &'static str {
    if expanded {
        "chevron.up"
    } else {
        "chevron.down"
    }
}

/// Reads the source turns of `card` into its turns label.
pub(crate) fn fill_turns(feed: &Feed, card: &Card) {
    let app = feed.note(&card.id).and_then(|note| note.source.app);
    let text = match feed.turns(&card.id) {
        Ok(turns) if turns.is_empty() => "Реплик не найдено.".to_owned(),
        Ok(turns) => turns
            .iter()
            .map(|turn| turn_line(turn, app.as_deref(), feed_offset()))
            .collect::<Vec<_>>()
            .join("\n"),
        Err(error) => format!("Не удалось прочитать реплики: {error}"),
    };
    card.turns.setStringValue(&ns(&text));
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
