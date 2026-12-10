//! The feed panel: hover, expand, search, filters, actions and live updates.

use std::rc::Rc;

use libtest_mimic::Trial;
use notes_feed_adapters::appkit::{FeedPanel, FeedParts, KeyCommand, Stage, main_thread};
use std::sync::Arc;

use notes_feed_adapters::sample::{SampleSpeaker, SampleStore, sample_notes};
use notes_feed_contract::{FeedNote, FeedStore, Filter};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use speech_out_contract::{Speaker, SpeechEvent};

use crate::{check, trial};

/// 2026-12-10 13:00 in Berlin.
const NOW: i64 = 1_796_904_000_000;

pub(crate) fn trials() -> Vec<Trial> {
    vec![
        trial(
            "hover_shows_the_mini_card_beside_the_button",
            hover_shows_the_mini_card_beside_the_button,
        ),
        trial(
            "a_rest_on_the_mini_card_expands_the_feed",
            a_rest_on_the_mini_card_expands_the_feed,
        ),
        trial("the_feed_groups_notes_by_day", the_feed_groups_notes_by_day),
        trial(
            "search_and_chips_filter_the_feed",
            search_and_chips_filter_the_feed,
        ),
        trial(
            "keys_select_expand_and_collapse",
            keys_select_expand_and_collapse,
        ),
        trial(
            "pin_done_and_copy_act_on_the_note",
            pin_done_and_copy_act_on_the_note,
        ),
        trial(
            "a_link_jumps_to_the_other_note",
            a_link_jumps_to_the_other_note,
        ),
        trial(
            "new_notes_appear_while_the_panel_shows",
            new_notes_appear_while_the_panel_shows,
        ),
        trial(
            "an_empty_feed_says_that_the_note_taker_is_off",
            an_empty_feed_says_that_the_note_taker_is_off,
        ),
        trial("cards_start_folded", cards_start_folded),
        trial(
            "play_reads_the_note_aloud_with_a_ring",
            play_reads_the_note_aloud_with_a_ring,
        ),
        trial("one_note_plays_at_a_time", one_note_plays_at_a_time),
        trial("reduce_motion_shows_no_ring", reduce_motion_shows_no_ring),
        trial(
            "without_a_speaker_there_is_no_play_button",
            without_a_speaker_there_is_no_play_button,
        ),
    ]
}

/// The store, shared with the test, so the test can add notes.
struct Shared(Rc<SampleStore>);

impl FeedStore for Shared {
    fn notes(
        &self,
        filter: &Filter,
        limit: usize,
    ) -> Result<Vec<FeedNote>, notes_feed_contract::FeedError> {
        self.0.notes(filter, limit)
    }
    fn turns(
        &self,
        id: &str,
    ) -> Result<Vec<notes_feed_contract::Turn>, notes_feed_contract::FeedError> {
        self.0.turns(id)
    }
    fn set_pinned(&self, id: &str, pinned: bool) -> Result<(), notes_feed_contract::FeedError> {
        self.0.set_pinned(id, pinned)
    }
    fn set_done(&self, id: &str, done: bool) -> Result<(), notes_feed_contract::FeedError> {
        self.0.set_done(id, done)
    }
    fn revision(&self) -> Result<i64, notes_feed_contract::FeedError> {
        self.0.revision()
    }
}

/// A button at the right edge of a common screen.
const fn button() -> NSRect {
    NSRect::new(NSPoint::new(1200.0, 300.0), NSSize::new(64.0, 64.0))
}

fn panel_with(store: Rc<SampleStore>, taker_on: bool) -> Result<FeedPanel, String> {
    panel_speaking(store, taker_on, None)
}

fn panel_speaking(
    store: Rc<SampleStore>,
    taker_on: bool,
    speaker: Option<Arc<SampleSpeaker>>,
) -> Result<FeedPanel, String> {
    let panel = FeedPanel::new(
        main_thread()?,
        FeedParts {
            store: Box::new(Shared(store)),
            taker_on: Box::new(move || taker_on),
            remember_size: false,
            speaker: speaker.map(|speaker| -> Arc<dyn Speaker> { speaker }),
        },
    );
    panel.set_invisible();
    panel.set_now(NOW);
    panel.use_private_pasteboard();
    panel.set_button(button());
    Ok(panel)
}

fn open_feed() -> Result<(FeedPanel, Rc<SampleStore>), String> {
    let store = Rc::new(SampleStore::with_notes(NOW));
    let panel = panel_with(Rc::clone(&store), true)?;
    panel.open();
    Ok((panel, store))
}

fn hover_shows_the_mini_card_beside_the_button() -> Result<(), String> {
    let panel = panel_with(Rc::new(SampleStore::with_notes(NOW)), true)?;
    check(
        panel.stage() == Stage::Hidden && !panel.is_polling(),
        "the feed starts hidden and idle",
    )?;
    panel.button_hover(true, button());
    check(
        panel.stage() == Stage::Mini && panel.is_visible(),
        "hover shows the mini card",
    )?;
    let (count, newest) = panel.mini_lines();
    check(
        count == "Сегодня 5 заметок",
        &format!("count line: {count}"),
    )?;
    check(
        newest == "Отправить Анне список изменений",
        &format!("newest: {newest}"),
    )?;
    let frame = panel.frame();
    check(
        frame.origin.x + frame.size.width <= button().origin.x,
        "the card opens to the left, where the screen has room",
    )?;
    check(panel.is_polling(), "a shown card checks for new notes")?;
    panel.button_hover(false, button());
    panel.finish_timers();
    check(
        panel.stage() == Stage::Hidden && !panel.is_visible(),
        "the card hides after the grace time",
    )?;
    check(!panel.is_polling(), "a hidden feed stops its timer")
}

fn a_rest_on_the_mini_card_expands_the_feed() -> Result<(), String> {
    let panel = panel_with(Rc::new(SampleStore::with_notes(NOW)), true)?;
    panel.button_hover(true, button());
    panel.button_hover(false, button());
    panel.pointer_on_panel(true);
    panel.finish_timers();
    check(
        panel.stage() == Stage::Full,
        "a rest on the card expands it",
    )?;
    check(panel.frame().size.width >= 320.0, "the full feed is wide")?;
    panel.pointer_on_panel(false);
    panel.finish_timers();
    check(
        panel.stage() == Stage::Full,
        "the full feed stays when the pointer leaves",
    )?;
    panel.click_dash();
    check(
        panel.stage() == Stage::Hidden && !panel.is_visible(),
        "the dash collapses the feed",
    )
}

fn the_feed_groups_notes_by_day() -> Result<(), String> {
    let (panel, _store) = open_feed()?;
    let rows = panel.rows();
    check(
        rows.first().map(String::as_str) == Some("Сегодня"),
        &format!("rows: {rows:?}"),
    )?;
    check(
        rows.get(1).map(String::as_str) == Some("  Отправить Анне список изменений"),
        "the newest note comes first",
    )?;
    check(
        rows.iter().any(|row| row == "Вчера") && rows.iter().any(|row| row == "8 декабря"),
        &format!("days: {rows:?}"),
    )?;
    check(rows.len() == 8 + 3, "8 notes under 3 headings")
}

fn search_and_chips_filter_the_feed() -> Result<(), String> {
    let (panel, _store) = open_feed()?;
    panel.search("релиз");
    let notes = panel
        .rows()
        .into_iter()
        .filter(|row| row.starts_with("  "))
        .count();
    check(
        notes == 2,
        &format!("search finds 2 notes: {:?}", panel.rows()),
    )?;
    panel.search("");
    panel.click_chip("question");
    check(
        panel.rows() == ["Сегодня", "  Нужен ли офлайн-режим?"],
        &format!("kind chip: {:?}", panel.rows()),
    )?;
    panel.click_chip("question");
    panel.click_chip("pinned");
    check(
        panel.rows().len() == 2,
        "the pinned chip shows the one pinned note",
    )?;
    panel.click_chip("pinned");
    panel.click_chip("music");
    let empty = panel
        .empty_state()
        .ok_or("an empty filter shows the empty state")?;
    check(empty.0 == "Ничего не нашлось", &format!("empty: {empty:?}"))
}

fn keys_select_expand_and_collapse() -> Result<(), String> {
    let (panel, _store) = open_feed()?;
    check(
        panel.key(KeyCommand::Down) && panel.selected().as_deref() == Some("n8"),
        "down selects the first note",
    )?;
    check(panel.key(KeyCommand::Down), "the feed takes the key")?;
    check(panel.selected().as_deref() == Some("n7"), "down moves on")?;
    check(panel.key(KeyCommand::Up), "the feed takes the key")?;
    check(panel.key(KeyCommand::Enter), "the feed takes the key")?;
    check(panel.is_expanded(0), "return expands the selected note")?;
    panel.search("молоко");
    check(panel.key(KeyCommand::Escape), "the feed takes the key")?;
    check(
        panel.stage() == Stage::Full && panel.rows().len() == 11,
        "escape first clears the search",
    )?;
    check(panel.key(KeyCommand::Escape), "the feed takes the key")?;
    check(
        panel.stage() == Stage::Hidden,
        "escape then collapses the feed",
    )
}

fn pin_done_and_copy_act_on_the_note() -> Result<(), String> {
    let (panel, store) = open_feed()?;
    panel.click_card(0);
    check(panel.is_expanded(0), "a click expands the card")?;
    check(panel.click_in_card(0, "Сделано"), "a task has «Сделано»")?;
    let task = store
        .notes(&Filter::default(), 1)
        .map_err(|e| e.to_string())?;
    check(
        task.first().is_some_and(|note| note.done),
        "«Сделано» marks the task as done",
    )?;
    check(
        panel.is_expanded(0),
        "the card stays expanded after the change",
    )?;
    check(
        panel.click_in_card(0, "Открепить"),
        "a pinned note offers «Открепить»",
    )?;
    let unpinned = store
        .notes(&Filter::default(), 1)
        .map_err(|e| e.to_string())?;
    check(
        unpinned.first().is_some_and(|note| !note.pinned),
        "«Открепить» unpins",
    )?;
    check(panel.click_in_card(0, "Копировать"), "the button is there")?;
    let copied = panel.copied().unwrap_or_default();
    check(
        copied.starts_with("Отправить Анне список изменений\n\n"),
        &format!("copied: {copied}"),
    )?;
    check(panel.click_in_card(0, "Источник"), "the button is there")?;
    let source = panel.source_text(0).unwrap_or_default();
    check(
        source.contains("Я: Да, запишу."),
        &format!("source: {source}"),
    )
}

fn a_link_jumps_to_the_other_note() -> Result<(), String> {
    let (panel, _store) = open_feed()?;
    panel.click_chip("task");
    panel.click_card(0);
    check(
        panel.click_in_card(0, "Релиз в пятницу"),
        "the task links to the release",
    )?;
    check(
        panel.selected().as_deref() == Some("n2"),
        "the link selects the other note",
    )?;
    check(
        panel.rows().len() == 11,
        "the jump clears the filter that hid the note",
    )
}

fn new_notes_appear_while_the_panel_shows() -> Result<(), String> {
    let (panel, store) = open_feed()?;
    let mut note = sample_notes(NOW).remove(0);
    "n9".clone_into(&mut note.id);
    "Новая заметка".clone_into(&mut note.title);
    note.created_at_ms = NOW;
    store.add(note);
    panel.poll_now();
    check(
        panel.rows().get(1).map(String::as_str) == Some("  Новая заметка"),
        &format!("rows: {:?}", panel.rows()),
    )?;
    check(
        panel.mini_lines().0 == "Сегодня 6 заметок",
        "the mini card counts it too",
    )
}

fn an_empty_feed_says_that_the_note_taker_is_off() -> Result<(), String> {
    let panel = panel_with(Rc::new(SampleStore::empty()), false)?;
    panel.open();
    let empty = panel
        .empty_state()
        .ok_or("an empty feed shows the empty state")?;
    check(
        empty.0 == "Заметки Claude выключены",
        &format!("empty: {empty:?}"),
    )?;
    check(
        panel.banner().is_some(),
        "the line above the feed says that the note taker is off",
    )?;
    check(
        panel.mini_lines().1 == "Заметки Claude выключены",
        "the mini card says it too",
    )
}

fn speaking_feed(reduce: bool) -> Result<(FeedPanel, Arc<SampleSpeaker>), String> {
    let speaker = Arc::new(SampleSpeaker::default());
    let panel = panel_speaking(
        Rc::new(SampleStore::with_notes(NOW)),
        true,
        Some(Arc::clone(&speaker)),
    )?;
    panel.set_reduce_motion(Some(reduce));
    panel.open();
    Ok((panel, speaker))
}

fn cards_start_folded() -> Result<(), String> {
    let (panel, _store) = open_feed()?;
    check(
        !panel.is_expanded(0) && !panel.is_expanded(1),
        "every card starts folded",
    )?;
    check(panel.click_in_card(0, "Развернуть"), "the chevron is there")?;
    check(panel.is_expanded(0), "the chevron expands the card")?;
    check(panel.click_in_card(0, "Развернуть"), "the button is there")?;
    check(!panel.is_expanded(0), "the chevron folds it again")
}

fn play_reads_the_note_aloud_with_a_ring() -> Result<(), String> {
    let (panel, speaker) = speaking_feed(false)?;
    check(panel.click_play(0), "a card has a play button")?;
    let texts = speaker.texts();
    check(
        texts
            .first()
            .is_some_and(|text| text.starts_with("Отправить Анне список изменений. Анна просила")),
        &format!("the voice reads the title and the body: {texts:?}"),
    )?;
    check(
        panel.playing().is_some_and(|(id, _)| id == "n8"),
        "the note plays",
    )?;
    check(panel.ring_shows(0), "a ring shows while it plays")?;
    speaker.send(SpeechEvent::Started);
    speaker.send(SpeechEvent::Sentence { index: 1, count: 2 });
    panel.drain_speech();
    check(
        panel
            .playing()
            .is_some_and(|(_, share)| (share - 0.5).abs() < 1e-9),
        "the ring follows the sentences",
    )?;
    check(
        panel
            .ring_share(0)
            .is_some_and(|share| (share - 0.5).abs() < 1e-9),
        "the arc covers half the ring",
    )?;
    speaker.send(SpeechEvent::Finished);
    panel.drain_speech();
    check(
        panel.playing().is_none() && !panel.ring_shows(0),
        "the end turns the button back to play",
    )?;
    check(panel.click_play(0), "the button is there")?;
    check(panel.click_play(0), "the button is there")?;
    check(
        panel.playing().is_none() && !speaker.send(SpeechEvent::Started),
        "a second click stops the voice",
    )
}

fn one_note_plays_at_a_time() -> Result<(), String> {
    let (panel, speaker) = speaking_feed(false)?;
    check(panel.click_play(0), "the button is there")?;
    check(panel.click_play(1), "the button is there")?;
    check(
        panel.playing().is_some_and(|(id, _)| id == "n7"),
        "the second note plays",
    )?;
    check(
        !panel.ring_shows(0) && panel.ring_shows(1),
        "only the second card shows a ring",
    )?;
    check(speaker.texts().len() == 2, "the voice got both texts")?;
    panel.collapse();
    check(
        panel.playing().is_none(),
        "collapsing the feed stops the voice",
    )
}

fn reduce_motion_shows_no_ring() -> Result<(), String> {
    let (panel, _speaker) = speaking_feed(true)?;
    check(panel.click_play(0), "the button is there")?;
    check(
        panel.playing().is_some() && !panel.ring_shows(0),
        "under Reduce Motion only the stop symbol shows",
    )
}

fn without_a_speaker_there_is_no_play_button() -> Result<(), String> {
    let (panel, _store) = open_feed()?;
    check(!panel.click_play(0), "no speaker, no play button")
}
