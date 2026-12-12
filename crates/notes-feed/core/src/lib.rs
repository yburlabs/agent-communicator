//! The domain and use cases of the `notes-feed` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `notes-feed-adapters` implements.
//!
//! It turns feed notes into what the panel shows: day groups with their
//! headings, the label, symbol and tint of each kind, the source labels,
//! the times, the text to copy and the empty states. All texts are
//! Russian, as the rest of the app.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

mod activity;
mod mark;
mod orbit;
mod place;
mod reveal;
mod store;

pub use activity::{
    Activity, BLOOM_SECONDS, CROSS_SHARE, Change, Coalescer, Cue, Emit, HEARD_GAP_MS,
    LINGER_SECONDS, MARK_SHARE, MAX_BEAT_SECONDS, MIN_BEAT_SECONDS, Mood, Packet, SETTLE_SECONDS,
    SHED_SHARE, Scene, TAIL_DOTS, TAIL_LAG, TAIL_TAPER, THROB_END_SHARE, TRAVEL_SHARE,
    beat_seconds, bloom, bloom_pulse, breath, edge_flash, hue_shift, landing, packet, samples,
    settle, tail, throb,
};
pub use mark::{FEED_MARK, Mark};
pub use orbit::{ORBIT_SECONDS, Orbit, badge, bounce, on_orb};
pub use place::{GAP, Rect, place};
pub use reveal::{DWELL_SECONDS, Event, GRACE_SECONDS, PANEL_MARGIN, Reveal, Stage, Step};
pub use store::NotesFeed;

use notes_feed_contract::{Day, FeedNote, Filter, Turn};

/// A system tint. The panel draws each one with the matching system color,
/// which follows light and dark mode and Increase Contrast.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tint {
    /// `systemBlue`.
    Blue,
    /// `systemGreen`.
    Green,
    /// `systemOrange`.
    Orange,
    /// `systemPurple`.
    Purple,
    /// `systemPink`.
    Pink,
    /// `systemTeal`.
    Teal,
    /// `systemYellow`.
    Yellow,
    /// `systemRed`.
    Red,
    /// `systemIndigo`.
    Indigo,
    /// `systemMint`.
    Mint,
    /// `systemGray`.
    Gray,
}

/// How the feed draws one kind of note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KindStyle {
    /// The word of the kind in the `voice-notes` contract.
    pub word: &'static str,
    /// The label on the chip and the card, in Russian.
    pub label: &'static str,
    /// The SF Symbol of the card.
    pub symbol: &'static str,
    /// The tint of the symbol and the chip.
    pub tint: Tint,
    /// True if the user can mark a note of this kind as done.
    pub can_be_done: bool,
}

/// Every kind of the `voice-notes` contract, in chip order.
pub const KINDS: [KindStyle; 10] = [
    style("task", "Задача", "checkmark.circle", Tint::Orange, true),
    style("idea", "Идея", "lightbulb", Tint::Yellow, false),
    style("insight", "Инсайт", "sparkles", Tint::Purple, false),
    style("decision", "Решение", "signpost.right", Tint::Green, false),
    style(
        "question",
        "Вопрос",
        "questionmark.bubble",
        Tint::Pink,
        true,
    ),
    style("fact", "Факт", "text.book.closed", Tint::Blue, false),
    style("person", "Человек", "person", Tint::Teal, false),
    style("event", "Событие", "calendar", Tint::Red, false),
    style("quote", "Цитата", "quote.opening", Tint::Indigo, false),
    style("resource", "Ресурс", "link", Tint::Mint, false),
];

/// The style of a kind that the feed does not know.
const OTHER_KIND: KindStyle = style("note", "Заметка", "note.text", Tint::Gray, false);

const fn style(
    word: &'static str,
    label: &'static str,
    symbol: &'static str,
    tint: Tint,
    can_be_done: bool,
) -> KindStyle {
    KindStyle {
        word,
        label,
        symbol,
        tint,
        can_be_done,
    }
}

/// The style of the kind `word`, or a plain note style for a word that the
/// feed does not know.
#[must_use]
pub fn kind_style(word: &str) -> KindStyle {
    KINDS
        .iter()
        .copied()
        .find(|kind| kind.word == word)
        .unwrap_or(OTHER_KIND)
}

/// How the feed shows one kind of source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceStyle {
    /// The word of the source kind in the `voice-notes` contract.
    pub word: &'static str,
    /// The label in Russian.
    pub label: &'static str,
    /// The SF Symbol.
    pub symbol: &'static str,
}

/// The source kinds that have a filter chip, in chip order.
pub const SOURCE_CHIPS: [SourceStyle; 4] = [
    source("self", "Я", "person.wave.2"),
    source("call", "Звонок", "phone"),
    source("video", "Видео", "play.rectangle"),
    source("music", "Музыка", "music.note"),
];

/// The source kinds with no chip, the last one for any word the feed does
/// not know.
const OTHER_SOURCES: [SourceStyle; 2] = [
    source("podcast", "Подкаст", "mic"),
    source("other", "Другое", "waveform"),
];

const fn source(word: &'static str, label: &'static str, symbol: &'static str) -> SourceStyle {
    SourceStyle {
        word,
        label,
        symbol,
    }
}

/// The style of the source kind `word`. A word that the feed does not know
/// shows as «Другое».
#[must_use]
pub fn source_style(word: &str) -> SourceStyle {
    SOURCE_CHIPS
        .iter()
        .chain(&OTHER_SOURCES)
        .copied()
        .find(|source| source.word == word)
        .unwrap_or(OTHER_SOURCES[1])
}

/// Milliseconds in a day.
const DAY_MS: i64 = 86_400_000;

/// The Russian month names in the genitive, as a date needs them.
const MONTHS: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];

/// The local day number of `ms`: whole days since 1970-01-01 in a time
/// zone `offset_s` seconds east of UTC.
#[must_use]
pub fn local_day(ms: i64, offset_s: i32) -> i64 {
    (ms + i64::from(offset_s) * 1000).div_euclid(DAY_MS)
}

/// The civil date of a day number: (year, month 1 to 12, day 1 to 31). This
/// is the `civil_from_days` algorithm of Howard Hinnant.
const fn civil(day: i64) -> (i64, i64, i64) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let date = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    (year, month, date)
}

/// The heading of the local day of `ms`: «Сегодня», «Вчера», a date such as
/// «8 декабря», or a date with its year if the year is not this year.
#[must_use]
pub fn day_label(ms: i64, now_ms: i64, offset_s: i32) -> String {
    let day = local_day(ms, offset_s);
    let today = local_day(now_ms, offset_s);
    if day == today {
        return "Сегодня".to_owned();
    }
    if day == today - 1 {
        return "Вчера".to_owned();
    }
    let (year, month, date) = civil(day);
    let name = usize::try_from(month - 1)
        .ok()
        .and_then(|index| MONTHS.get(index))
        .copied()
        .unwrap_or_default();
    if year == civil(today).0 {
        format!("{date} {name}")
    } else {
        format!("{date} {name} {year}")
    }
}

/// The local time of `ms` as hours and minutes, such as «09:05».
#[must_use]
pub fn time_label(ms: i64, offset_s: i32) -> String {
    let minutes = (ms + i64::from(offset_s) * 1000).div_euclid(60_000);
    let of_day = minutes.rem_euclid(24 * 60);
    format!("{:02}:{:02}", of_day / 60, of_day % 60)
}

/// The notes in day groups, newest day first and newest note first in each
/// day. `now_ms` and `offset_s` set which day is today.
#[must_use]
pub fn days(mut notes: Vec<FeedNote>, now_ms: i64, offset_s: i32) -> Vec<Day> {
    notes.sort_by_key(|note| core::cmp::Reverse(note.created_at_ms));
    let mut groups: Vec<(i64, Day)> = Vec::new();
    for note in notes {
        let day = local_day(note.created_at_ms, offset_s);
        if let Some((last, group)) = groups.last_mut()
            && *last == day
        {
            group.notes.push(note);
            continue;
        }
        let label = day_label(note.created_at_ms, now_ms, offset_s);
        groups.push((
            day,
            Day {
                label,
                notes: vec![note],
            },
        ));
    }
    groups.into_iter().map(|(_, day)| day).collect()
}

/// The line under the title of a card: the source, its app and the time,
/// such as «Звонок · Zoom · 14:05».
#[must_use]
pub fn source_line(note: &FeedNote, offset_s: i32) -> String {
    let source = source_style(&note.source.kind);
    let time = time_label(note.created_at_ms, offset_s);
    note.source
        .app
        .as_deref()
        .filter(|app| !app.is_empty())
        .map_or_else(
            || format!("{} · {time}", source.label),
            |app| format!("{} · {app} · {time}", source.label),
        )
}

/// The text that «Копировать» puts on the clipboard: the title, the
/// summary and the body, with the tags at the end.
#[must_use]
pub fn copy_text(note: &FeedNote) -> String {
    let mut parts = vec![note.title.trim().to_owned()];
    for text in [&note.summary, &note.body] {
        let text = text.trim();
        if !text.is_empty() && !parts.iter().any(|part| part == text) {
            parts.push(text.to_owned());
        }
    }
    if !note.tags.is_empty() {
        let tags: Vec<String> = note.tags.iter().map(|tag| format!("#{tag}")).collect();
        parts.push(tags.join(" "));
    }
    parts.join("\n\n")
}

/// One line of «Источник»: the time, who spoke and what.
///
/// Such as «14:05 Я: купить молоко». A turn of the user's microphone is «Я»;
/// a turn of an app channel takes the note's `app` name, or «Звук» without one.
#[must_use]
pub fn turn_line(turn: &Turn, app: Option<&str>, offset_s: i32) -> String {
    let speaker = if turn.channel.starts_with("input:") {
        "Я"
    } else {
        app.filter(|name| !name.is_empty()).unwrap_or("Звук")
    };
    format!(
        "{} {speaker}: {}",
        time_label(turn.at_ms, offset_s),
        turn.text.trim()
    )
}

/// The Russian word for the relation of a link, such as «подтверждает»
/// for `supports`. An unknown relation shows as «связано».
#[must_use]
pub fn relation_label(word: &str) -> &'static str {
    match word {
        "extends" => "развивает",
        "supports" => "подтверждает",
        "contradicts" => "противоречит",
        "duplicates" => "повторяет",
        _ => "связано",
    }
}

/// The text that the play button reads aloud: the title, then the body,
/// or the summary if the body is empty. The title gets an end mark, so
/// the voice pauses after it.
#[must_use]
pub fn speech_text(note: &FeedNote) -> String {
    let title = note.title.trim();
    let body = Some(note.body.trim())
        .filter(|body| !body.is_empty())
        .unwrap_or_else(|| note.summary.trim());
    let ends = title.ends_with(['.', '!', '?', '…']);
    match (title.is_empty(), body.is_empty()) {
        (true, _) => body.to_owned(),
        (false, true) => title.to_owned(),
        (false, false) if ends => format!("{title} {body}"),
        (false, false) => format!("{title}. {body}"),
    }
}

/// The share of a note that the voice has read when sentence `index` of
/// `count` starts: from 0 to 1, for the progress ring.
#[must_use]
pub fn spoken_share(index: usize, count: usize) -> f64 {
    if count == 0 {
        return 0.0;
    }
    let index = u32::try_from(index.min(count)).unwrap_or(u32::MAX);
    let count = u32::try_from(count).unwrap_or(u32::MAX);
    f64::from(index) / f64::from(count)
}

/// What an empty feed says: a heading and a line under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmptyState {
    /// The heading.
    pub title: &'static str,
    /// The line under it.
    pub detail: &'static str,
}

/// What the feed says when it has no notes to show. `taker_on` tells if
/// the note taker runs.
#[must_use]
pub fn empty_state(filter: &Filter, taker_on: bool) -> EmptyState {
    let filtered = !filter.text.trim().is_empty()
        || filter.kind.is_some()
        || filter.source.is_some()
        || filter.pinned_only;
    if filtered {
        EmptyState {
            title: "Ничего не нашлось",
            detail: "Попробуйте другие слова или снимите фильтры.",
        }
    } else if taker_on {
        EmptyState {
            title: "Заметок пока нет",
            detail: "Говорите или включите звонок: Claude запишет главное сюда.",
        }
    } else {
        EmptyState {
            title: "Заметки Claude выключены",
            detail: "Включите «Заметки Claude» в меню кнопки, и новые заметки появятся здесь.",
        }
    }
}

/// The line that the feed shows above the notes when the note taker is
/// off, or `None` while it runs.
#[must_use]
pub const fn taker_off_line(taker_on: bool) -> Option<&'static str> {
    if taker_on {
        None
    } else {
        Some("Заметки Claude выключены: новые заметки не появятся.")
    }
}

/// What the satellite tells: the count of today's notes and the title of
/// the newest note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MiniText {
    /// The count line, such as «Сегодня 3 заметки».
    pub count: String,
    /// The title of the newest note, or a hint if there is none.
    pub newest: String,
    /// The number of today's notes.
    pub today: usize,
}

/// The word «заметка» in the form that `count` needs.
#[must_use]
pub const fn notes_word(count: usize) -> &'static str {
    let tens = count % 100;
    let ones = count % 10;
    if tens >= 11 && tens <= 14 {
        "заметок"
    } else if ones == 1 {
        "заметка"
    } else if ones >= 2 && ones <= 4 {
        "заметки"
    } else {
        "заметок"
    }
}

/// The text of the satellite for `notes`, newest first. `taker_on` tells if
/// the note taker runs.
#[must_use]
pub fn mini_text(notes: &[FeedNote], now_ms: i64, offset_s: i32, taker_on: bool) -> MiniText {
    let this_day = local_day(now_ms, offset_s);
    let count = notes
        .iter()
        .filter(|note| local_day(note.created_at_ms, offset_s) == this_day)
        .count();
    let today = count;
    let count = if count == 0 {
        "Сегодня заметок нет".to_owned()
    } else {
        format!("Сегодня {count} {}", notes_word(count))
    };
    let newest = notes.first().map_or_else(
        || {
            if taker_on {
                "Наведите, чтобы открыть ленту".to_owned()
            } else {
                "Заметки Claude выключены".to_owned()
            }
        },
        |note| note.title.clone(),
    );
    MiniText {
        count,
        newest,
        today,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        KINDS, SOURCE_CHIPS, Tint, copy_text, day_label, days, empty_state, kind_style, mini_text,
        notes_word, relation_label, source_line, source_style, speech_text, spoken_share,
        taker_off_line, time_label, turn_line,
    };
    use notes_feed_contract::{FeedNote, Filter, Source, Turn};
    use std::collections::HashSet;

    /// 2026-12-10 12:00 UTC.
    const NOW: i64 = 1_796_904_000_000;
    const HOUR: i64 = 3_600_000;
    /// Berlin in winter: UTC+1.
    const BERLIN: i32 = 3_600;

    fn note(id: &str, created_at_ms: i64) -> FeedNote {
        FeedNote {
            id: id.to_owned(),
            created_at_ms,
            kind: "task".to_owned(),
            title: "Купить молоко".to_owned(),
            summary: "Молоко закончилось.".to_owned(),
            body: "Молоко закончилось, нужно купить две бутылки.".to_owned(),
            language: "ru".to_owned(),
            source: Source {
                kind: "call".to_owned(),
                app: Some("Zoom".to_owned()),
                at_ms: created_at_ms,
            },
            entities: vec![],
            tags: vec!["shopping".to_owned()],
            done: false,
            pinned: false,
            links: vec![],
        }
    }

    #[test]
    fn days_are_named_in_the_local_time_zone() {
        assert_eq!(day_label(NOW, NOW, BERLIN), "Сегодня");
        assert_eq!(day_label(NOW - 24 * HOUR, NOW, BERLIN), "Вчера");
        assert_eq!(day_label(NOW - 2 * 24 * HOUR, NOW, BERLIN), "8 декабря");
        assert_eq!(
            day_label(NOW - 400 * 24 * HOUR, NOW, BERLIN),
            "5 ноября 2025"
        );
        // 23:30 UTC on 9 December is already 10 December in Berlin.
        let late = NOW - 12 * HOUR - 30 * 60_000;
        assert_eq!(day_label(late, NOW, BERLIN), "Сегодня");
        assert_eq!(day_label(late, NOW, 0), "Вчера");
    }

    #[test]
    fn times_are_local_hours_and_minutes() {
        assert_eq!(time_label(NOW, BERLIN), "13:00");
        assert_eq!(time_label(NOW + 5 * 60_000, -5 * 3_600), "07:05");
    }

    #[test]
    fn notes_group_by_day_newest_first() {
        let notes = vec![
            note("a", NOW - 30 * HOUR),
            note("b", NOW - HOUR),
            note("c", NOW - 2 * HOUR),
            note("d", NOW - 26 * HOUR),
        ];
        let groups = days(notes, NOW, BERLIN);
        let labels: Vec<&str> = groups.iter().map(|day| day.label.as_str()).collect();
        assert_eq!(labels, ["Сегодня", "Вчера"]);
        let ids: Vec<Vec<&str>> = groups
            .iter()
            .map(|day| day.notes.iter().map(|n| n.id.as_str()).collect())
            .collect();
        assert_eq!(ids, [vec!["b", "c"], vec!["d", "a"]]);
        assert_eq!(days(vec![], NOW, BERLIN), []);
    }

    #[test]
    fn every_kind_has_its_own_symbol_and_tint() {
        let symbols: HashSet<&str> = KINDS.iter().map(|kind| kind.symbol).collect();
        let tints: HashSet<Tint> = KINDS.iter().map(|kind| kind.tint).collect();
        assert_eq!(symbols.len(), KINDS.len());
        assert_eq!(tints.len(), KINDS.len());
        assert!(kind_style("task").can_be_done && kind_style("question").can_be_done);
        assert!(!kind_style("fact").can_be_done);
        assert_eq!(kind_style("unknown").label, "Заметка");
        assert_eq!(source_style("podcast").label, "Подкаст");
        assert_eq!(source_style("radio").label, "Другое");
        assert_eq!(relation_label("contradicts"), "противоречит");
        assert_eq!(relation_label("about"), "связано");
        assert_eq!(
            SOURCE_CHIPS.map(|s| s.word),
            ["self", "call", "video", "music"]
        );
    }

    #[test]
    fn a_card_names_its_source_app_and_time() {
        let mut call = note("a", NOW);
        assert_eq!(source_line(&call, BERLIN), "Звонок · Zoom · 13:00");
        call.source.app = None;
        call.source.kind = "self".to_owned();
        assert_eq!(source_line(&call, BERLIN), "Я · 13:00");
    }

    #[test]
    fn a_copy_holds_the_title_summary_body_and_tags() {
        assert_eq!(
            copy_text(&note("a", NOW)),
            "Купить молоко\n\nМолоко закончилось.\n\nМолоко закончилось, нужно купить две бутылки.\n\n#shopping"
        );
        let mut same = note("a", NOW);
        same.body.clone_from(&same.summary);
        same.tags.clear();
        assert_eq!(copy_text(&same), "Купить молоко\n\nМолоко закончилось.");
    }

    #[test]
    fn an_empty_feed_says_why() {
        let all = Filter::default();
        assert_eq!(empty_state(&all, true).title, "Заметок пока нет");
        assert_eq!(empty_state(&all, false).title, "Заметки Claude выключены");
        let search = Filter {
            text: "молоко".to_owned(),
            ..Filter::default()
        };
        assert_eq!(empty_state(&search, false).title, "Ничего не нашлось");
        assert!(taker_off_line(false).is_some() && taker_off_line(true).is_none());
    }

    #[test]
    fn a_source_turn_names_who_spoke() {
        let mine = Turn {
            channel: "input:BuiltInMicrophoneDevice".to_owned(),
            text: " купить молоко ".to_owned(),
            at_ms: NOW,
        };
        assert_eq!(
            turn_line(&mine, Some("Zoom"), BERLIN),
            "13:00 Я: купить молоко"
        );
        let theirs = Turn {
            channel: "output:us.zoom.xos".to_owned(),
            ..mine
        };
        assert_eq!(
            turn_line(&theirs, Some("Zoom"), BERLIN),
            "13:00 Zoom: купить молоко"
        );
        assert_eq!(
            turn_line(&theirs, None, BERLIN),
            "13:00 Звук: купить молоко"
        );
    }

    #[test]
    fn the_voice_reads_the_title_then_the_body() {
        let mut milk = note("a", NOW);
        assert_eq!(
            speech_text(&milk),
            "Купить молоко. Молоко закончилось, нужно купить две бутылки."
        );
        milk.title = "Нужно ли молоко?".to_owned();
        milk.body.clear();
        assert_eq!(speech_text(&milk), "Нужно ли молоко? Молоко закончилось.");
        assert!((spoken_share(1, 4) - 0.25).abs() < 1e-9);
        assert!(spoken_share(0, 0).abs() < 1e-9);
        assert!((spoken_share(9, 4) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn the_count_uses_the_right_russian_form() {
        let forms: Vec<&str> = [1, 2, 5, 11, 12, 21, 22, 25, 101, 111]
            .into_iter()
            .map(notes_word)
            .collect();
        assert_eq!(
            forms,
            [
                "заметка",
                "заметки",
                "заметок",
                "заметок",
                "заметок",
                "заметка",
                "заметки",
                "заметок",
                "заметка",
                "заметок"
            ]
        );
    }

    #[test]
    fn the_mini_card_counts_today_and_names_the_newest() {
        let notes = vec![note("b", NOW - HOUR), note("a", NOW - 30 * HOUR)];
        let text = mini_text(&notes, NOW, BERLIN, true);
        assert_eq!(text.count, "Сегодня 1 заметка");
        assert_eq!(text.newest, "Купить молоко");
        let empty = mini_text(&[], NOW, BERLIN, false);
        assert_eq!(empty.count, "Сегодня заметок нет");
        assert_eq!(empty.newest, "Заметки Claude выключены");
    }
}
