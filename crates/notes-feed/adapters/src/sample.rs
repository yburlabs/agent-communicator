//! Fixed notes in memory, for snapshots and tests.

use std::cell::{Cell, RefCell};

use notes_feed_contract::{FeedError, FeedLink, FeedNote, FeedStore, Filter, Source, Turn};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

/// A [`FeedStore`] that holds its notes in memory. Pin and done change the
/// notes, and [`SampleStore::add`] adds one, as the note taker does.
#[derive(Debug, Default)]
pub struct SampleStore {
    notes: RefCell<Vec<FeedNote>>,
    revision: Cell<i64>,
}

impl SampleStore {
    /// A store with no notes.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// A store with a day of varied notes before `now_ms`, and a few from
    /// the days before.
    #[must_use]
    pub fn with_notes(now_ms: i64) -> Self {
        let store = Self::default();
        for note in sample_notes(now_ms) {
            store.add(note);
        }
        store
    }

    /// Adds `note` as the newest note.
    pub fn add(&self, note: FeedNote) {
        self.notes.borrow_mut().push(note);
        self.bump();
    }

    fn bump(&self) {
        self.revision.set(self.revision.get() + 1);
    }

    fn change(&self, id: &str, edit: impl FnOnce(&mut FeedNote)) -> Result<(), FeedError> {
        let mut notes = self.notes.borrow_mut();
        let note = notes
            .iter_mut()
            .find(|note| note.id == id)
            .ok_or_else(|| FeedError::NoNote(id.to_owned()))?;
        edit(note);
        drop(notes);
        self.bump();
        Ok(())
    }
}

fn matches(note: &FeedNote, filter: &Filter) -> bool {
    let words = filter.text.to_lowercase();
    let text = format!("{} {} {}", note.title, note.summary, note.body).to_lowercase();
    words.split_whitespace().all(|word| text.contains(word))
        && filter.kind.as_ref().is_none_or(|kind| *kind == note.kind)
        && filter
            .source
            .as_ref()
            .is_none_or(|source| *source == note.source.kind)
        && (!filter.pinned_only || note.pinned)
}

impl FeedStore for SampleStore {
    fn notes(&self, filter: &Filter, limit: usize) -> Result<Vec<FeedNote>, FeedError> {
        let mut found: Vec<FeedNote> = self
            .notes
            .borrow()
            .iter()
            .filter(|note| matches(note, filter))
            .cloned()
            .collect();
        found.sort_by_key(|note| core::cmp::Reverse(note.created_at_ms));
        found.truncate(limit);
        Ok(found)
    }

    fn turns(&self, id: &str) -> Result<Vec<Turn>, FeedError> {
        let notes = self.notes.borrow();
        let note = notes
            .iter()
            .find(|note| note.id == id)
            .ok_or_else(|| FeedError::NoNote(id.to_owned()))?;
        let at = note.source.at_ms;
        let theirs = if note.source.kind == "self" {
            "input:BuiltInMicrophoneDevice"
        } else {
            "output:us.zoom.xos"
        };
        Ok(vec![
            Turn {
                channel: theirs.to_owned(),
                text: note.summary.clone(),
                at_ms: at,
            },
            Turn {
                channel: "input:BuiltInMicrophoneDevice".to_owned(),
                text: "Да, запишу.".to_owned(),
                at_ms: at + MINUTE,
            },
        ])
    }

    fn set_pinned(&self, id: &str, pinned: bool) -> Result<(), FeedError> {
        self.change(id, |note| note.pinned = pinned)
    }

    fn set_done(&self, id: &str, done: bool) -> Result<(), FeedError> {
        self.change(id, |note| note.done = done)
    }

    fn revision(&self) -> Result<i64, FeedError> {
        Ok(self.revision.get())
    }
}

/// A note of `kind` from `source`, `ago` milliseconds before `now_ms`.
#[expect(
    clippy::too_many_arguments,
    reason = "a sample note reads best as one line"
)]
fn sample(
    id: &str,
    now_ms: i64,
    ago: i64,
    kind: &str,
    source: (&str, Option<&str>),
    title: &str,
    summary: &str,
    body: &str,
) -> FeedNote {
    FeedNote {
        id: id.to_owned(),
        created_at_ms: now_ms - ago,
        kind: kind.to_owned(),
        title: title.to_owned(),
        summary: summary.to_owned(),
        body: body.to_owned(),
        language: "ru".to_owned(),
        source: Source {
            kind: source.0.to_owned(),
            app: source.1.map(str::to_owned),
            at_ms: now_ms - ago - 2 * MINUTE,
        },
        entities: vec![],
        tags: vec![],
        done: false,
        pinned: false,
        links: vec![],
    }
}

/// The source kinds and apps of the samples.
const CALL: (&str, Option<&str>) = ("call", Some("Zoom"));
const VIDEO: (&str, Option<&str>) = ("video", Some("YouTube"));
const ME: (&str, Option<&str>) = ("self", None);

/// One sample: its id, its age, its kind, its source, the title, the summary
/// and the body.
type Sample = (
    &'static str,
    i64,
    &'static str,
    (&'static str, Option<&'static str>),
    &'static str,
    &'static str,
    &'static str,
);

/// The sample notes, oldest first.
const SAMPLES: [Sample; 8] = [
    (
        "n1",
        50 * HOUR,
        "fact",
        VIDEO,
        "SQLite FTS5 ищет по префиксу",
        "Запрос «молок*» находит «молоко» и «молочный».",
        "В FTS5 звёздочка в конце слова ищет все слова с этим началом. Ранжирование по bm25 ставит лучшие совпадения первыми.",
    ),
    (
        "n2",
        27 * HOUR,
        "decision",
        CALL,
        "Релиз в пятницу",
        "Команда решила выпустить версию 1.4 в пятницу.",
        "Решили выпускать 1.4 в пятницу после проверки на бете. Ответственный за релиз — Анна.",
    ),
    (
        "n3",
        25 * HOUR,
        "person",
        CALL,
        "Анна Петрова — релиз-менеджер",
        "Отвечает за выпуск версий и бету.",
        "Анна ведёт релизы и бета-канал. С вопросами по датам выпуска — к ней.",
    ),
    (
        "n4",
        5 * HOUR,
        "idea",
        ME,
        "Лента заметок рядом с кнопкой",
        "Показывать короткую карточку при наведении на кнопку.",
        "Мини-карточка показывает число заметок за сегодня и последнюю заметку. Наведение раскрывает полную ленту.",
    ),
    (
        "n5",
        3 * HOUR,
        "question",
        CALL,
        "Нужен ли офлайн-режим?",
        "Клиент спросил, работает ли распознавание без сети.",
        "Клиент спросил про работу без интернета. Распознавание идёт на устройстве, но заметки делает Claude — ему нужна сеть.",
    ),
    (
        "n6",
        2 * HOUR,
        "quote",
        VIDEO,
        "«Лучший интерфейс — тот, которого нет»",
        "Цитата из доклада о спокойных интерфейсах.",
        "Докладчик говорил, что лучший интерфейс не требует внимания, пока он не нужен.",
    ),
    (
        "n7",
        50 * MINUTE,
        "insight",
        ME,
        "Заметки читают утром",
        "Пользователь просматривает заметки за вчера каждое утро.",
        "Утренний просмотр — главный сценарий. Группы по дням и закреплённые заметки помогают быстро найти главное.",
    ),
    (
        "n8",
        12 * MINUTE,
        "task",
        CALL,
        "Отправить Анне список изменений",
        "До пятницы прислать список изменений для 1.4.",
        "Анна просила прислать список изменений версии 1.4 до пятницы, чтобы успеть с бетой.",
    ),
];

/// The sample notes, oldest first.
#[must_use]
pub fn sample_notes(now_ms: i64) -> Vec<FeedNote> {
    let mut notes: Vec<FeedNote> = SAMPLES
        .iter()
        .map(|&(id, ago, kind, source, title, summary, body)| {
            sample(id, now_ms, ago, kind, source, title, summary, body)
        })
        .collect();
    if let Some(task) = notes.iter_mut().find(|note| note.id == "n8") {
        task.pinned = true;
        task.entities = vec!["Анна Петрова".to_owned(), "версия 1.4".to_owned()];
        task.tags = vec!["релиз".to_owned()];
        task.links = vec![
            FeedLink {
                note_id: "n2".to_owned(),
                title: "Релиз в пятницу".to_owned(),
                relation: "about".to_owned(),
                incoming: false,
            },
            FeedLink {
                note_id: "n3".to_owned(),
                title: "Анна Петрова — релиз-менеджер".to_owned(),
                relation: "about".to_owned(),
                incoming: false,
            },
        ];
    }
    if let Some(fact) = notes.iter_mut().find(|note| note.id == "n1") {
        fact.done = false;
        fact.tags = vec!["sqlite".to_owned(), "поиск".to_owned()];
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::SampleStore;
    use notes_feed_contract::{FeedStore, Filter};

    const NOW: i64 = 1_796_904_000_000;

    #[test]
    fn the_store_filters_and_counts_changes() {
        let store = SampleStore::with_notes(NOW);
        let all = store.notes(&Filter::default(), 100).unwrap();
        assert_eq!(all.len(), 8);
        assert_eq!(all[0].id, "n8");
        let calls = Filter {
            source: Some("call".to_owned()),
            ..Filter::default()
        };
        assert_eq!(store.notes(&calls, 100).unwrap().len(), 4);
        let before = store.revision().unwrap();
        store.set_pinned("n1", true).unwrap();
        assert!(store.revision().unwrap() > before);
        let pinned = Filter {
            pinned_only: true,
            ..Filter::default()
        };
        assert_eq!(store.notes(&pinned, 100).unwrap().len(), 2);
        assert!(store.set_done("none", true).is_err());
        assert_eq!(store.turns("n8").unwrap().len(), 2);
    }
}

/// What the voice gets for each sentence: the events of the current speech.
type Events = Box<dyn Fn(notes_feed_contract::SpeechEvent) + Send>;

/// A [`notes_feed_contract::Speaker`] that makes no sound. It keeps the
/// texts that it got, and [`SampleSpeaker::send`] plays its events.
#[derive(Default)]
pub struct SampleSpeaker {
    texts: std::sync::Mutex<Vec<String>>,
    events: std::sync::Mutex<Option<Events>>,
}

impl core::fmt::Debug for SampleSpeaker {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SampleSpeaker").finish_non_exhaustive()
    }
}

impl SampleSpeaker {
    /// The texts that the feed asked to read, oldest first.
    #[must_use]
    pub fn texts(&self) -> Vec<String> {
        self.texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Sends `event` to the current speech, as the voice does. Tells if a
    /// speech listens.
    pub fn send(&self, event: notes_feed_contract::SpeechEvent) -> bool {
        let events = self
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        events.as_ref().is_some_and(|events| {
            events(event);
            true
        })
    }
}

impl notes_feed_contract::Speaker for SampleSpeaker {
    fn speak(
        &self,
        text: &str,
        _language: &str,
        events: Events,
    ) -> Result<(), notes_feed_contract::SpeechError> {
        self.texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(text.to_owned());
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .replace(events);
        Ok(())
    }

    fn stop(&self) {
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    }
}
