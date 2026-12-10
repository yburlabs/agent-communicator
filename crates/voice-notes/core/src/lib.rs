//! The domain and use cases of the `voice-notes` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `voice-notes-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::sync::Arc;

use transcript_journal_contract::Journal;
use voice_notes_contract::{CategoryCount, NewNote, Note, Notes, NotesError};

/// The most tags on one note.
pub const MAX_TAGS: usize = 5;
/// The most characters in a title.
pub const MAX_TITLE: usize = 80;
/// The most sentences in a body.
pub const MAX_SENTENCES: usize = 5;
/// The most characters in a body.
pub const MAX_BODY: usize = 800;
/// The most characters in a category or a tag.
const MAX_LABEL: usize = 40;

fn invalid(reason: impl Into<String>) -> NotesError {
    NotesError::Invalid(reason.into())
}

/// A label is lowercase letters and digits in words that hyphens join, such as `buy-milk`.
fn check_label(what: &str, label: &str) -> Result<(), NotesError> {
    let words_ok = !label.is_empty()
        && label.chars().count() <= MAX_LABEL
        && label.split('-').all(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|c| c.is_lowercase() || c.is_ascii_digit() || c.is_alphabetic())
        })
        && label
            .chars()
            .all(|c| c == '-' || c.is_ascii_digit() || (c.is_alphabetic() && !c.is_uppercase()));
    if words_ok {
        Ok(())
    } else {
        Err(invalid(format!(
            "{what} {label:?} must be 1 to {MAX_LABEL} lowercase letters or digits, in words that hyphens join, such as \"buy-milk\""
        )))
    }
}

/// Count the sentences of a text: the runs of words that end in `.`, `!` or `?`,
/// and a last run with no end mark.
fn sentences(text: &str) -> usize {
    let mut count = 0;
    let mut open = false;
    for c in text.chars() {
        if matches!(c, '.' | '!' | '?' | '…') {
            if open {
                count += 1;
                open = false;
            }
        } else if !c.is_whitespace() {
            open = true;
        }
    }
    count + usize::from(open)
}

/// Check a note against the template, and give it in its clean form.
///
/// # Errors
///
/// Returns [`NotesError::Invalid`] with what to fix.
pub fn validate(note: &NewNote, latest_seq: i64) -> Result<NewNote, NotesError> {
    let category = note.category.trim().to_owned();
    check_label("category", &category)?;
    if note.tags.len() > MAX_TAGS {
        return Err(invalid(format!(
            "at most {MAX_TAGS} tags, got {}",
            note.tags.len()
        )));
    }
    let tags: Vec<String> = note.tags.iter().map(|t| t.trim().to_owned()).collect();
    for tag in &tags {
        check_label("tag", tag)?;
    }
    let title = note.title.trim().to_owned();
    if title.is_empty() || title.chars().count() > MAX_TITLE || title.contains('\n') {
        return Err(invalid(format!(
            "the title is one line of 1 to {MAX_TITLE} characters"
        )));
    }
    let body = note.body.trim().to_owned();
    let count = sentences(&body);
    if count == 0 || count > MAX_SENTENCES || body.chars().count() > MAX_BODY {
        return Err(invalid(format!(
            "the body is 1 to {MAX_SENTENCES} sentences and at most {MAX_BODY} characters, got {count} sentences"
        )));
    }
    if note.from_seq < 1 || note.to_seq < note.from_seq || note.to_seq > latest_seq {
        return Err(invalid(format!(
            "the utterance range {}..{} must lie inside 1..{latest_seq} and not run backwards",
            note.from_seq, note.to_seq
        )));
    }
    Ok(NewNote {
        category,
        tags,
        title,
        body,
        from_seq: note.from_seq,
        to_seq: note.to_seq,
    })
}

/// A catalog that checks each note against the template and the journal
/// before it hands the note to the catalog that stores it.
#[derive(Clone)]
pub struct ValidatedNotes {
    inner: Arc<dyn Notes>,
    journal: Arc<dyn Journal>,
}

impl std::fmt::Debug for ValidatedNotes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ValidatedNotes")
    }
}

impl ValidatedNotes {
    /// Check the notes for `inner` against `journal`.
    #[must_use]
    pub fn new(inner: Arc<dyn Notes>, journal: Arc<dyn Journal>) -> Self {
        Self { inner, journal }
    }
}

impl Notes for ValidatedNotes {
    fn write(&self, note: NewNote, now_ms: i64) -> Result<Note, NotesError> {
        let latest = self
            .journal
            .latest()
            .map_err(|e| NotesError::Store(e.to_string()))?;
        self.inner.write(validate(&note, latest.0)?, now_ms)
    }

    fn list(&self, category: Option<&str>, limit: usize) -> Result<Vec<Note>, NotesError> {
        self.inner.list(category, limit)
    }

    fn read(&self, id: i64) -> Result<Option<Note>, NotesError> {
        self.inner.read(id)
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<Note>, NotesError> {
        self.inner.search(query, limit)
    }

    fn categories(&self) -> Result<Vec<CategoryCount>, NotesError> {
        self.inner.categories()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use transcript_journal_contract::{Cursor, JournalError, NewUtterance, Utterance};

    use super::*;

    fn note() -> NewNote {
        NewNote {
            category: "shopping".to_owned(),
            tags: vec!["milk".to_owned(), "weekend".to_owned()],
            title: "Buy milk".to_owned(),
            body: "Buy milk on Saturday. Take the big bottle.".to_owned(),
            from_seq: 2,
            to_seq: 3,
        }
    }

    #[test]
    fn a_good_note_passes_and_is_trimmed() {
        let mut n = note();
        n.title = "  Buy milk ".to_owned();
        assert_eq!(validate(&n, 5).unwrap().title, "Buy milk", "trimmed");
    }

    #[test]
    fn labels_follow_the_form() {
        for bad in ["Shopping", "two words", "-x", "x-", "", "a--b", "x_y"] {
            let mut n = note();
            n.category = bad.to_owned();
            assert!(validate(&n, 5).is_err(), "category {bad:?}");
        }
        let mut n = note();
        n.category = "покупки".to_owned();
        n.tags = vec!["молоко".to_owned(), "b2".to_owned()];
        assert!(validate(&n, 5).is_ok(), "lowercase Russian is fine");
        n.tags = vec!["a".to_owned(); 6];
        assert!(validate(&n, 5).is_err(), "too many tags");
        n.tags = vec!["Bad".to_owned()];
        assert!(validate(&n, 5).is_err(), "bad tag");
    }

    #[test]
    fn the_title_is_one_short_line() {
        for bad in ["", "a\nb", &"x".repeat(81)] {
            let mut n = note();
            n.title = bad.to_owned();
            assert!(validate(&n, 5).is_err(), "title {bad:?}");
        }
    }

    #[test]
    fn the_body_has_one_to_five_sentences() {
        let mut n = note();
        n.body = "No end mark".to_owned();
        assert!(validate(&n, 5).is_ok(), "one open sentence");
        n.body = "A. B! C? D. E.".to_owned();
        assert!(validate(&n, 5).is_ok(), "five");
        n.body = "A. B. C. D. E. F.".to_owned();
        assert!(validate(&n, 5).is_err(), "six");
        n.body = "  ".to_owned();
        assert!(validate(&n, 5).is_err(), "empty");
        n.body = format!("{}.", "x".repeat(MAX_BODY));
        assert!(validate(&n, 5).is_err(), "too long");
        assert_eq!(
            sentences("Wait... what?"),
            2,
            "an ellipsis ends one sentence"
        );
    }

    #[test]
    fn the_range_must_lie_in_the_journal() {
        for (from, to) in [(0, 1), (3, 2), (1, 6)] {
            let mut n = note();
            n.from_seq = from;
            n.to_seq = to;
            assert!(validate(&n, 5).is_err(), "range {from}..{to}");
        }
    }

    struct FakeJournal(i64);

    impl Journal for FakeJournal {
        fn append(&self, _u: NewUtterance) -> Result<Utterance, JournalError> {
            Err(JournalError {
                reason: "not used".to_owned(),
            })
        }

        fn read_since(&self, _c: Cursor, _l: usize) -> Result<Vec<Utterance>, JournalError> {
            Ok(Vec::new())
        }

        fn search(&self, _q: &str, _l: usize) -> Result<Vec<Utterance>, JournalError> {
            Ok(Vec::new())
        }

        fn latest(&self) -> Result<Cursor, JournalError> {
            Ok(Cursor(self.0))
        }

        fn ack(&self, _c: &str, _cursor: Cursor) -> Result<(), JournalError> {
            Ok(())
        }

        fn cursor_of(&self, _c: &str) -> Result<Cursor, JournalError> {
            Ok(Cursor(0))
        }
    }

    #[derive(Default)]
    struct Memory(Mutex<Vec<NewNote>>);

    impl Notes for Memory {
        fn write(&self, note: NewNote, now_ms: i64) -> Result<Note, NotesError> {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(note.clone());
            Ok(Note {
                id: 1,
                created_at_ms: now_ms,
                content: note,
            })
        }

        fn list(&self, _c: Option<&str>, _l: usize) -> Result<Vec<Note>, NotesError> {
            Ok(Vec::new())
        }

        fn read(&self, _id: i64) -> Result<Option<Note>, NotesError> {
            Ok(None)
        }

        fn search(&self, _q: &str, _l: usize) -> Result<Vec<Note>, NotesError> {
            Ok(Vec::new())
        }

        fn categories(&self) -> Result<Vec<CategoryCount>, NotesError> {
            Ok(Vec::new())
        }
    }

    fn store(memory: &Arc<Memory>) -> Arc<dyn Notes> {
        let shared: Arc<Memory> = Arc::clone(memory);
        shared
    }

    #[test]
    fn the_decorator_checks_against_the_journal_before_it_stores() {
        let memory = Arc::new(Memory::default());
        let good = ValidatedNotes::new(store(&memory), Arc::new(FakeJournal(5)));
        let stored = good.write(note(), 99).unwrap();
        assert_eq!((stored.id, stored.created_at_ms), (1, 99), "stored");
        let short = ValidatedNotes::new(store(&memory), Arc::new(FakeJournal(2)));
        assert!(
            matches!(short.write(note(), 99), Err(NotesError::Invalid(_))),
            "range past the journal"
        );
        assert_eq!(
            memory
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .len(),
            1,
            "the bad note was not stored"
        );
        assert!(
            good.list(None, 1).unwrap().is_empty(),
            "list passes through"
        );
        assert_eq!(good.read(1).unwrap(), None, "read passes through");
        assert!(
            good.search("x", 1).unwrap().is_empty(),
            "search passes through"
        );
        assert!(
            good.categories().unwrap().is_empty(),
            "categories pass through"
        );
    }
}
