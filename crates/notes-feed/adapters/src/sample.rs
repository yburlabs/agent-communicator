//! Fixed notes in memory, for snapshots and tests.

use std::cell::{Cell, RefCell};

use notes_feed_contract::{FeedError, FeedNote, FeedStore, Filter, Source};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

/// A [`FeedStore`] that holds its notes in memory. [`SampleStore::add`]
/// adds one, as the note taker does.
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
}

fn matches(note: &FeedNote, filter: &Filter) -> bool {
    let words = filter.text.to_lowercase();
    let text = format!("{} {} {}", note.title, note.summary, note.body).to_lowercase();
    words.split_whitespace().all(|word| text.contains(word))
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
        "Спутник показывает последнюю заметку. Наведение раскрывает полную ленту.",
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
    SAMPLES
        .iter()
        .map(|&(id, ago, kind, source, title, summary, body)| {
            sample(id, now_ms, ago, kind, source, title, summary, body)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::SampleStore;
    use notes_feed_contract::{FeedStore, Filter};

    const NOW: i64 = 1_796_904_000_000;

    #[test]
    fn the_store_searches_and_counts_changes() {
        let store = SampleStore::with_notes(NOW);
        let all = store.notes(&Filter::default(), 100).unwrap();
        assert_eq!(all.len(), 8);
        assert_eq!(all[0].id, "n8");
        let fts = Filter {
            text: "fts5".to_owned(),
        };
        assert_eq!(store.notes(&fts, 100).unwrap()[0].id, "n1");
        let before = store.revision().unwrap();
        store.add(all[0].clone());
        assert!(store.revision().unwrap() > before);
    }
}

/// A [`speech_out_contract::Speaker`] that makes no sound. It keeps the
/// texts that it got, and [`SampleSpeaker::send`] plays its events.
#[derive(Default)]
pub struct SampleSpeaker {
    texts: std::sync::Mutex<Vec<String>>,
    events: std::sync::Mutex<Option<speech_out_contract::SpeechHandler>>,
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
    pub fn send(&self, event: speech_out_contract::SpeechEvent) -> bool {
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

impl speech_out_contract::Speaker for SampleSpeaker {
    fn speak(
        &self,
        text: &str,
        _language: &str,
        events: speech_out_contract::SpeechHandler,
    ) -> Result<(), speech_out_contract::SpeechError> {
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
