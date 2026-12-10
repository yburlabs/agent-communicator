//! The domain and use cases of the `voice-notes` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `voice-notes-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::sync::Arc;

use transcript_journal_contract::{Cursor, Journal};
mod duplicate;

pub use duplicate::DUPLICATE_WINDOW_MS;

use voice_notes_contract::{
    App, Author, Content, Count, Entity, EntityType, Filter, Kind, Link, NewNote, Note, NoteId,
    NoteView, Notes, NotesError, Page, Patch, Relation, Source, SourceType, Status,
};

/// The most tags on one note.
pub const MAX_TAGS: usize = 5;
/// The most entities on one note.
pub const MAX_ENTITIES: usize = 10;
/// The most characters in a title or an entity name.
pub const MAX_TITLE: usize = 80;
/// The most characters in a summary.
pub const MAX_SUMMARY: usize = 200;
/// The most sentences in a body.
pub const MAX_SENTENCES: usize = 5;
/// The most characters in a body.
pub const MAX_BODY: usize = 800;
/// The most turns that one note can cite.
pub const MAX_RANGE: i64 = 500;
/// The most characters in a tag.
const MAX_LABEL: usize = 40;

fn invalid(reason: impl Into<String>) -> NotesError {
    NotesError::Invalid(reason.into())
}

/// A label is lowercase letters and digits in words that hyphens join, such as `buy-milk`.
fn check_label(what: &str, label: &str) -> Result<(), NotesError> {
    let ok = !label.is_empty()
        && label.chars().count() <= MAX_LABEL
        && label.split('-').all(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|c| c.is_ascii_digit() || (c.is_alphabetic() && !c.is_uppercase()))
        });
    if ok {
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

/// A BCP-47 tag in its simple form: `en`, `ru`, `pt-BR`.
fn check_language(tag: &str) -> Result<(), NotesError> {
    let mut parts = tag.split('-');
    let first_ok = parts
        .next()
        .is_some_and(|p| (2..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_lowercase()));
    let rest_ok =
        parts.all(|p| (2..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()));
    if first_ok && rest_ok {
        Ok(())
    } else {
        Err(invalid(format!(
            "language {tag:?} must be a BCP-47 tag such as \"en\", \"ru\" or \"pt-BR\""
        )))
    }
}

/// A date `YYYY-MM-DD`, or a time `YYYY-MM-DDTHH:MM`.
fn check_when(when: &str) -> Result<(), NotesError> {
    let bytes = when.as_bytes();
    let digits = |from: usize, to: usize| -> Option<u32> {
        let part = when.get(from..to)?;
        if part.bytes().all(|b| b.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };
    let date_ok = bytes.len() >= 10
        && bytes.get(4) == Some(&b'-')
        && bytes.get(7) == Some(&b'-')
        && digits(0, 4).is_some()
        && digits(5, 7).is_some_and(|m| (1..=12).contains(&m))
        && digits(8, 10).is_some_and(|d| (1..=31).contains(&d));
    let time_ok = bytes.len() == 10
        || (bytes.len() == 16
            && bytes.get(10) == Some(&b'T')
            && bytes.get(13) == Some(&b':')
            && digits(11, 13).is_some_and(|h| h < 24)
            && digits(14, 16).is_some_and(|m| m < 60));
    if date_ok && time_ok {
        Ok(())
    } else {
        Err(invalid(format!(
            "when {when:?} must be a date \"YYYY-MM-DD\" or a time \"YYYY-MM-DDTHH:MM\""
        )))
    }
}

fn one_line(what: &str, text: &str, max: usize) -> Result<String, NotesError> {
    let text = text.trim().to_owned();
    if text.is_empty() || text.chars().count() > max || text.contains('\n') {
        return Err(invalid(format!(
            "the {what} is one line of 1 to {max} characters"
        )));
    }
    Ok(text)
}

/// Check the words of a note against the template, and give them in their clean form.
///
/// # Errors
///
/// Returns [`NotesError::Invalid`] with what to fix.
pub fn validate_content(content: &Content) -> Result<Content, NotesError> {
    let title = one_line("title", &content.title, MAX_TITLE)?;
    let summary = one_line("summary", &content.summary, MAX_SUMMARY)?;
    let body = content.body.trim().to_owned();
    let count = sentences(&body);
    if count == 0 || count > MAX_SENTENCES || body.chars().count() > MAX_BODY {
        return Err(invalid(format!(
            "the body is 1 to {MAX_SENTENCES} sentences and at most {MAX_BODY} characters, got {count} sentences"
        )));
    }
    let language = content.language.trim().to_owned();
    check_language(&language)?;
    if content.tags.len() > MAX_TAGS {
        return Err(invalid(format!(
            "at most {MAX_TAGS} tags, got {}",
            content.tags.len()
        )));
    }
    let tags: Vec<String> = content.tags.iter().map(|t| t.trim().to_owned()).collect();
    for tag in &tags {
        check_label("tag", tag)?;
    }
    if content.entities.len() > MAX_ENTITIES {
        return Err(invalid(format!(
            "at most {MAX_ENTITIES} entities, got {}",
            content.entities.len()
        )));
    }
    let entities = content
        .entities
        .iter()
        .map(|e| {
            Ok(Entity {
                kind: e.kind,
                name: one_line("entity name", &e.name, MAX_TITLE)?,
            })
        })
        .collect::<Result<Vec<_>, NotesError>>()?;
    let when = match content.when.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(text) => {
            check_when(text)?;
            Some(text.to_owned())
        }
    };
    if !(1..=3).contains(&content.importance) {
        return Err(invalid("importance is 1, 2 or 3"));
    }
    if !(0.0..=1.0).contains(&content.confidence) {
        return Err(invalid("confidence is a number from 0 to 1"));
    }
    Ok(Content {
        kind: content.kind,
        title,
        summary,
        body,
        language,
        entities,
        tags,
        when,
        importance: content.importance,
        confidence: content.confidence,
    })
}

/// The apps that the note taker knows by name: bundle id, plain name, what their sound is.
const APPS: [(&str, &str, SourceType); 16] = [
    ("com.google.Chrome", "Chrome", SourceType::Video),
    ("com.apple.Safari", "Safari", SourceType::Video),
    ("org.mozilla.firefox", "Firefox", SourceType::Video),
    ("company.thebrowser.Browser", "Arc", SourceType::Video),
    ("com.microsoft.edgemac", "Edge", SourceType::Video),
    ("us.zoom.xos", "Zoom", SourceType::Call),
    ("com.tinyspeck.slackmacgap", "Slack", SourceType::Call),
    ("com.microsoft.teams2", "Teams", SourceType::Call),
    ("com.apple.FaceTime", "FaceTime", SourceType::Call),
    ("ru.keepcoder.Telegram", "Telegram", SourceType::Call),
    ("org.telegram.desktop", "Telegram", SourceType::Call),
    ("com.hnc.Discord", "Discord", SourceType::Call),
    ("com.apple.podcasts", "Podcasts", SourceType::Podcast),
    ("com.apple.Music", "Music", SourceType::Music),
    ("com.spotify.client", "Spotify", SourceType::Music),
    (
        "com.apple.QuickTimePlayerX",
        "QuickTime Player",
        SourceType::Video,
    ),
];

/// What a channel says about the source: the type and the app.
#[must_use]
pub fn describe_channel(channel: &str) -> (SourceType, Option<App>) {
    let Some(bundle) = channel.strip_prefix("output:") else {
        return (SourceType::SelfSpoken, None);
    };
    if let Some((id, name, kind)) = APPS.iter().find(|(id, _, _)| *id == bundle) {
        return (
            *kind,
            Some(App {
                bundle_id: (*id).to_owned(),
                name: (*name).to_owned(),
            }),
        );
    }
    if bundle == "system" {
        return (SourceType::Other, None);
    }
    let last = bundle.rsplit('.').next().unwrap_or(bundle);
    let mut name = last.to_owned();
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    (
        SourceType::Other,
        Some(App {
            bundle_id: bundle.to_owned(),
            name,
        }),
    )
}

/// A catalog that checks each note against the template and the journal,
/// fills the source, and then hands the note to the catalog that stores it.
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

    /// Check the range of turns and read the source from them.
    fn source_of(&self, from_seq: i64, to_seq: i64) -> Result<Source, NotesError> {
        let latest = self
            .journal
            .latest()
            .map_err(|e| NotesError::Store(e.to_string()))?;
        if from_seq < 1 || to_seq < from_seq || to_seq > latest.0 || to_seq - from_seq >= MAX_RANGE
        {
            return Err(invalid(format!(
                "the turn range {from_seq}..{to_seq} must lie inside 1..{}, run forward and cover at most {MAX_RANGE} turns",
                latest.0
            )));
        }
        let turns = self
            .journal
            .read_since(
                Cursor(from_seq - 1),
                usize::try_from(to_seq - from_seq + 1).unwrap_or(1),
            )
            .map_err(|e| NotesError::Store(e.to_string()))?;
        let (Some(first), Some(last)) = (turns.first(), turns.last()) else {
            return Err(invalid(format!(
                "there are no turns in {from_seq}..{to_seq}"
            )));
        };
        let (kind, app) = describe_channel(&first.channel);
        Ok(Source {
            kind,
            app,
            channel: first.channel.clone(),
            from_seq,
            to_seq,
            captured_start_ms: first.started_at_ms,
            captured_end_ms: last.ended_at_ms,
        })
    }

    /// The newest recent note with the kind and the title of `note`, if any.
    fn recent_twin(&self, note: &NewNote, now_ms: i64) -> Result<Option<Note>, NotesError> {
        let filter = Filter {
            kind: Some(note.content.kind),
            since_ms: Some(now_ms.saturating_sub(DUPLICATE_WINDOW_MS)),
            ..Filter::default()
        };
        let page = self.inner.feed(&filter, None, duplicate::DUPLICATE_SCAN)?;
        Ok(page
            .notes
            .into_iter()
            .find(|old| duplicate::is_duplicate(old, note, now_ms)))
    }

    /// Keep the links that point to another note that exists, once each.
    fn check_links(&self, own: Option<&NoteId>, links: &[Link]) -> Result<Vec<Link>, NotesError> {
        let mut clean: Vec<Link> = Vec::new();
        for link in links {
            if own == Some(&link.to) {
                return Err(invalid("a note cannot link to itself"));
            }
            if self.inner.read(&link.to)?.is_none() {
                return Err(invalid(format!("there is no note {} to link to", link.to)));
            }
            if let Some(same) = clean.iter_mut().find(|l| l.to == link.to) {
                same.relation = link.relation;
            } else {
                clean.push(link.clone());
            }
        }
        Ok(clean)
    }
}

impl Notes for ValidatedNotes {
    fn write(&self, note: NewNote, now_ms: i64) -> Result<Note, NotesError> {
        let content = validate_content(&note.content)?;
        let source = self.source_of(note.from_seq, note.to_seq)?;
        let links = self.check_links(None, &note.links)?;
        if matches!(note.author, Author::Agent { .. }) {
            let checked = NewNote {
                content: content.clone(),
                links: links.clone(),
                ..note.clone()
            };
            if let Some(old) = self.recent_twin(&checked, now_ms)? {
                let patch = duplicate::merge(&old, &checked);
                return self.update(&old.id, patch, Some(old.revision), note.author, now_ms);
            }
        }
        self.inner.write(
            NewNote {
                content,
                from_seq: note.from_seq,
                to_seq: note.to_seq,
                links,
                author: note.author,
                source: Some(source),
            },
            now_ms,
        )
    }

    fn update(
        &self,
        id: &NoteId,
        patch: Patch,
        expected_revision: Option<u32>,
        author: Author,
        now_ms: i64,
    ) -> Result<Note, NotesError> {
        let current = self
            .inner
            .read(id)?
            .ok_or_else(|| NotesError::Missing(id.clone()))?
            .note;
        if expected_revision.is_some_and(|r| r != current.revision) {
            return Err(NotesError::Conflict(Box::new(current)));
        }
        if current.locked && matches!(author, Author::Agent { .. }) && patch.touches_words() {
            return Err(NotesError::Locked(id.clone()));
        }
        let mut words = current.content.clone();
        patch.apply_to(&mut words);
        let words = validate_content(&words)?;
        let status = patch.status.unwrap_or(current.status);
        if status != Status::Active && !matches!(words.kind, Kind::Task | Kind::Question) {
            return Err(invalid("only a task or a question can be done or archived"));
        }
        let mut clean = Patch {
            status: patch.status,
            pinned: patch.pinned,
            from_seq: patch.from_seq,
            to_seq: patch.to_seq,
            ..Patch::default()
        };
        if patch.touches_words() || patch.tags.is_some() {
            clean.kind = Some(words.kind);
            clean.title = Some(words.title);
            clean.summary = Some(words.summary);
            clean.body = Some(words.body);
            clean.language = Some(words.language);
            clean.entities = Some(words.entities);
            clean.tags = Some(words.tags);
            clean.when = Some(words.when.unwrap_or_default());
            clean.importance = Some(words.importance);
            clean.confidence = Some(words.confidence);
        }
        if patch.from_seq.is_some() || patch.to_seq.is_some() {
            let from = patch.from_seq.unwrap_or(current.source.from_seq);
            let to = patch.to_seq.unwrap_or(current.source.to_seq);
            clean.source = Some(self.source_of(from, to)?);
        }
        if let Some(links) = &patch.links {
            clean.links = Some(self.check_links(Some(id), links)?);
        }
        self.inner
            .update(id, clean, Some(current.revision), author, now_ms)
    }

    fn link(
        &self,
        from: &NoteId,
        to: &NoteId,
        relation: Relation,
        now_ms: i64,
    ) -> Result<Note, NotesError> {
        if from == to {
            return Err(invalid("a note cannot link to itself"));
        }
        for id in [from, to] {
            if self.inner.read(id)?.is_none() {
                return Err(NotesError::Missing(id.clone()));
            }
        }
        self.inner.link(from, to, relation, now_ms)
    }

    fn revision(&self) -> Result<i64, NotesError> {
        self.inner.revision()
    }

    fn read(&self, id: &NoteId) -> Result<Option<NoteView>, NotesError> {
        self.inner.read(id)
    }

    fn feed(
        &self,
        filter: &Filter,
        after: Option<&NoteId>,
        limit: usize,
    ) -> Result<Page, NotesError> {
        self.inner.feed(filter, after, limit)
    }

    fn search(&self, query: &str, filter: &Filter, limit: usize) -> Result<Vec<Note>, NotesError> {
        self.inner.search(query, filter, limit)
    }

    fn entities(&self, kind: Option<EntityType>) -> Result<Vec<Count>, NotesError> {
        self.inner.entities(kind)
    }

    fn tags(&self) -> Result<Vec<Count>, NotesError> {
        self.inner.tags()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use transcript_journal_contract::{JournalError, NewUtterance, Utterance};

    use super::*;

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn content() -> Content {
        Content {
            kind: Kind::Fact,
            title: "Launch moved to April".to_owned(),
            summary: "Ana moved the launch to April.".to_owned(),
            body: "The launch was in March. Ana moved it to April.".to_owned(),
            language: "en".to_owned(),
            entities: vec![Entity {
                kind: EntityType::Person,
                name: "Ana".to_owned(),
            }],
            tags: vec!["launch".to_owned()],
            when: None,
            importance: 2,
            confidence: 0.7,
        }
    }

    fn agent() -> Author {
        Author::Agent {
            agent: "note-taker".to_owned(),
            model: None,
        }
    }

    fn new_note() -> NewNote {
        NewNote {
            content: content(),
            from_seq: 2,
            to_seq: 3,
            links: Vec::new(),
            author: agent(),
            source: None,
        }
    }

    #[test]
    fn good_content_passes_and_is_trimmed() {
        let mut c = content();
        c.title = "  Launch  ".to_owned();
        assert_eq!(validate_content(&c).unwrap().title, "Launch", "trimmed");
    }

    #[test]
    fn each_field_follows_its_template() {
        type Change = Box<dyn Fn(&mut Content)>;
        let bad: Vec<(&str, Change)> = vec![
            ("empty title", Box::new(|c| c.title.clear())),
            ("long title", Box::new(|c| c.title = "x".repeat(81))),
            ("two-line title", Box::new(|c| c.title = "a\nb".to_owned())),
            ("long summary", Box::new(|c| c.summary = "x".repeat(201))),
            ("empty body", Box::new(|c| c.body = " ".to_owned())),
            (
                "six sentences",
                Box::new(|c| c.body = "A. B. C. D. E. F.".to_owned()),
            ),
            ("language", Box::new(|c| c.language = "English".to_owned())),
            ("tag form", Box::new(|c| c.tags = vec!["Bad".to_owned()])),
            ("six tags", Box::new(|c| c.tags = vec!["a".to_owned(); 6])),
            ("entity name", Box::new(|c| c.entities[0].name.clear())),
            (
                "many entities",
                Box::new(|c| c.entities = vec![c.entities[0].clone(); 11]),
            ),
            ("when", Box::new(|c| c.when = Some("tomorrow".to_owned()))),
            (
                "month",
                Box::new(|c| c.when = Some("2026-13-01".to_owned())),
            ),
            ("importance", Box::new(|c| c.importance = 4)),
            ("confidence", Box::new(|c| c.confidence = 1.5)),
        ];
        for (what, change) in bad {
            let mut c = content();
            change(&mut c);
            assert!(validate_content(&c).is_err(), "{what}");
        }
        for ok in [Some("2026-12-24"), Some("2026-12-24T09:30"), None] {
            let mut c = content();
            c.when = ok.map(str::to_owned);
            assert!(validate_content(&c).is_ok(), "when {ok:?}");
        }
        let mut c = content();
        c.language = "pt-BR".to_owned();
        c.tags = vec!["молоко".to_owned(), "b2".to_owned()];
        assert!(
            validate_content(&c).is_ok(),
            "regional language, Russian tag"
        );
    }

    #[test]
    fn a_channel_names_its_source() {
        assert_eq!(
            describe_channel("input:BuiltInMic"),
            (SourceType::SelfSpoken, None),
            "mic"
        );
        let zoom = describe_channel("output:us.zoom.xos");
        assert_eq!(zoom.0, SourceType::Call, "zoom");
        assert_eq!(zoom.1.unwrap().name, "Zoom", "zoom name");
        let unknown = describe_channel("output:com.notion.id");
        assert_eq!(
            (unknown.0, unknown.1.unwrap().name),
            (SourceType::Other, "Id".to_owned()),
            "unknown app"
        );
        assert_eq!(
            describe_channel("output:system"),
            (SourceType::Other, None),
            "old rows"
        );
    }

    struct FakeJournal(Vec<Utterance>);

    impl Journal for FakeJournal {
        fn append(&self, _u: NewUtterance) -> Result<Utterance, JournalError> {
            Err(JournalError {
                reason: "not used".to_owned(),
            })
        }

        fn read_since(&self, cursor: Cursor, limit: usize) -> Result<Vec<Utterance>, JournalError> {
            Ok(self
                .0
                .iter()
                .filter(|u| u.seq > cursor.0)
                .take(limit)
                .cloned()
                .collect())
        }

        fn search(&self, _q: &str, _l: usize) -> Result<Vec<Utterance>, JournalError> {
            Ok(Vec::new())
        }

        fn latest(&self) -> Result<Cursor, JournalError> {
            Ok(Cursor(i64::try_from(self.0.len()).unwrap_or(0)))
        }

        fn ack(&self, _c: &str, _cursor: Cursor) -> Result<(), JournalError> {
            Ok(())
        }

        fn cursor_of(&self, _c: &str) -> Result<Cursor, JournalError> {
            Ok(Cursor(0))
        }
    }

    fn turn(seq: i64, channel: &str) -> Utterance {
        Utterance {
            seq,
            session_id: "s".to_owned(),
            channel: channel.to_owned(),
            started_at_ms: seq * 1000,
            ended_at_ms: seq * 1000 + 500,
            text: "t".to_owned(),
            language: None,
            engine: "e".to_owned(),
        }
    }

    /// A store in memory. It trusts the core, so it applies what it gets.
    #[derive(Default)]
    struct Memory(Mutex<Vec<Note>>);

    impl Memory {
        fn with<T>(&self, work: impl FnOnce(&mut Vec<Note>) -> T) -> T {
            work(&mut lock(&self.0))
        }
    }

    impl Notes for Memory {
        fn write(&self, note: NewNote, now_ms: i64) -> Result<Note, NotesError> {
            Ok(self.with(|notes| {
                let stored = Note {
                    id: NoteId(format!("{:026}", notes.len() + 1)),
                    content: note.content,
                    source: note.source.unwrap(),
                    links: note.links,
                    status: Status::Active,
                    pinned: false,
                    locked: false,
                    author: note.author,
                    created_at_ms: now_ms,
                    updated_at_ms: now_ms,
                    revision: 1,
                    legacy_id: None,
                };
                notes.push(stored.clone());
                stored
            }))
        }

        fn update(
            &self,
            id: &NoteId,
            patch: Patch,
            _expected: Option<u32>,
            author: Author,
            now_ms: i64,
        ) -> Result<Note, NotesError> {
            Ok(self.with(|notes| {
                let note = notes.iter_mut().find(|n| &n.id == id).unwrap();
                let words = patch.touches_words();
                patch.apply_to(&mut note.content);
                note.status = patch.status.unwrap_or(note.status);
                note.pinned = patch.pinned.unwrap_or(note.pinned);
                note.links = patch.links.unwrap_or_else(|| note.links.clone());
                note.source = patch.source.unwrap_or_else(|| note.source.clone());
                note.locked |= matches!(author, Author::User) && words;
                note.revision += 1;
                note.updated_at_ms = now_ms;
                note.clone()
            }))
        }

        fn link(
            &self,
            from: &NoteId,
            to: &NoteId,
            relation: Relation,
            _now: i64,
        ) -> Result<Note, NotesError> {
            Ok(self.with(|notes| {
                let note = notes.iter_mut().find(|n| &n.id == from).unwrap();
                note.links.push(Link {
                    to: to.clone(),
                    relation,
                });
                note.clone()
            }))
        }

        fn revision(&self) -> Result<i64, NotesError> {
            Ok(0)
        }

        fn read(&self, id: &NoteId) -> Result<Option<NoteView>, NotesError> {
            let notes = lock(&self.0);
            Ok(notes.iter().find(|n| &n.id == id).map(|note| NoteView {
                note: note.clone(),
                linked_from: Vec::new(),
            }))
        }

        fn feed(&self, _f: &Filter, _a: Option<&NoteId>, _l: usize) -> Result<Page, NotesError> {
            Ok(Page {
                notes: lock(&self.0).clone(),
                next: None,
            })
        }

        fn search(&self, _q: &str, _f: &Filter, _l: usize) -> Result<Vec<Note>, NotesError> {
            Ok(Vec::new())
        }

        fn entities(&self, _k: Option<EntityType>) -> Result<Vec<Count>, NotesError> {
            Ok(Vec::new())
        }

        fn tags(&self) -> Result<Vec<Count>, NotesError> {
            Ok(Vec::new())
        }
    }

    fn catalog() -> ValidatedNotes {
        let journal = FakeJournal(vec![
            turn(1, "input:mic"),
            turn(2, "output:us.zoom.xos"),
            turn(3, "output:us.zoom.xos"),
        ]);
        ValidatedNotes::new(Arc::new(Memory::default()), Arc::new(journal))
    }

    #[test]
    fn a_write_fills_the_source_from_the_turns() {
        let notes = catalog();
        let stored = notes.write(new_note(), 99).unwrap();
        let source = stored.source;
        assert_eq!(source.kind, SourceType::Call, "type from the channel");
        assert_eq!(source.app.unwrap().bundle_id, "us.zoom.xos", "app");
        assert_eq!(
            (
                source.channel.as_str(),
                source.captured_start_ms,
                source.captured_end_ms
            ),
            ("output:us.zoom.xos", 2000, 3500),
            "channel and times"
        );
        for (from, to) in [(0, 1), (3, 2), (2, 4)] {
            let mut n = new_note();
            n.from_seq = from;
            n.to_seq = to;
            assert!(
                matches!(notes.write(n, 1), Err(NotesError::Invalid(_))),
                "range {from}..{to}"
            );
        }
    }

    #[test]
    fn links_point_to_other_notes_that_exist() {
        let notes = catalog();
        let first = notes.write(new_note(), 1).unwrap();
        let mut n = new_note();
        n.content.title = "The team agrees on April".to_owned();
        n.links = vec![
            Link {
                to: first.id.clone(),
                relation: Relation::Extends,
            },
            Link {
                to: first.id.clone(),
                relation: Relation::About,
            },
        ];
        let second = notes.write(n, 2).unwrap();
        assert_eq!(second.links.len(), 1, "a repeat joins");
        assert_eq!(
            second.links[0].relation,
            Relation::About,
            "the last relation wins"
        );
        let mut dangling = new_note();
        dangling.links = vec![Link {
            to: NoteId("nope".to_owned()),
            relation: Relation::About,
        }];
        assert!(notes.write(dangling, 3).is_err(), "no such target");
        assert!(
            notes
                .link(&first.id, &first.id, Relation::About, 4)
                .is_err(),
            "itself"
        );
        assert!(
            matches!(
                notes.link(&first.id, &NoteId("x".to_owned()), Relation::About, 4),
                Err(NotesError::Missing(_))
            ),
            "missing"
        );
        assert!(
            notes
                .link(&second.id, &first.id, Relation::Supports, 4)
                .is_ok(),
            "good"
        );
    }

    #[test]
    fn an_update_merges_validates_and_checks_the_revision() {
        let notes = catalog();
        let note = notes.write(new_note(), 1).unwrap();
        let patch = Patch {
            title: Some("Launch is in April".to_owned()),
            ..Patch::default()
        };
        let updated = notes.update(&note.id, patch, Some(1), agent(), 5).unwrap();
        assert_eq!(
            (updated.content.title.as_str(), updated.revision),
            ("Launch is in April", 2),
            "merged"
        );
        assert_eq!(updated.content.body, note.content.body, "other fields stay");
        let stale = Patch {
            title: Some("Again".to_owned()),
            ..Patch::default()
        };
        assert!(
            matches!(notes.update(&note.id, stale, Some(1), agent(), 6), Err(NotesError::Conflict(c)) if c.revision == 2),
            "stale revision shows the current note"
        );
        let bad = Patch {
            tags: Some(vec!["Bad".to_owned()]),
            ..Patch::default()
        };
        assert!(
            matches!(
                notes.update(&note.id, bad, None, agent(), 6),
                Err(NotesError::Invalid(_))
            ),
            "template"
        );
        let wide = Patch {
            to_seq: Some(1),
            ..Patch::default()
        };
        assert!(
            notes.update(&note.id, wide, None, agent(), 6).is_err(),
            "range backwards"
        );
        let missing = NoteId("x".to_owned());
        assert!(
            matches!(
                notes.update(&missing, Patch::default(), None, agent(), 6),
                Err(NotesError::Missing(_))
            ),
            "missing"
        );
        let earlier = Patch {
            from_seq: Some(1),
            ..Patch::default()
        };
        let wider = notes.update(&note.id, earlier, None, agent(), 7).unwrap();
        assert_eq!(
            wider.source.kind,
            SourceType::SelfSpoken,
            "the source follows the first turn"
        );
    }

    #[test]
    fn the_user_edit_locks_the_words_against_agents() {
        let notes = catalog();
        let note = notes.write(new_note(), 1).unwrap();
        let edit = Patch {
            body: Some("Corrected by the user.".to_owned()),
            ..Patch::default()
        };
        let edited = notes.update(&note.id, edit, None, Author::User, 2).unwrap();
        assert!(edited.locked, "locked");
        let words = Patch {
            title: Some("Agent title".to_owned()),
            ..Patch::default()
        };
        assert!(
            matches!(
                notes.update(&note.id, words, None, agent(), 3),
                Err(NotesError::Locked(_))
            ),
            "words refused"
        );
        let tags = Patch {
            tags: Some(vec!["new".to_owned()]),
            pinned: Some(true),
            ..Patch::default()
        };
        let tagged = notes.update(&note.id, tags, None, agent(), 3).unwrap();
        assert!(
            tagged.pinned && tagged.content.tags == ["new"],
            "tags and the pin pass"
        );
        assert_eq!(
            tagged.content.body, "Corrected by the user.",
            "the user's text stays"
        );
    }

    #[test]
    fn a_recent_twin_of_an_agent_note_becomes_an_update() {
        let notes = catalog();
        let first = notes.write(new_note(), 1_000).unwrap();
        let mut again = new_note();
        again.content.title = "launch moved to april.".to_owned();
        again.content.body = "Ana moved the launch to April 14.".to_owned();
        again.content.tags = vec!["planning".to_owned()];
        again.from_seq = 1;
        again.to_seq = 1;
        let merged = notes.write(again, 2_000).unwrap();
        assert_eq!(merged.id, first.id, "the same note");
        assert_eq!(merged.revision, 2, "an update");
        assert_eq!(
            merged.content.body, "Ana moved the launch to April 14.",
            "the new words"
        );
        assert_eq!(merged.content.tags, ["launch", "planning"], "both tags");
        assert_eq!(
            (merged.source.from_seq, merged.source.to_seq),
            (1, 3),
            "the range covers both"
        );
        let mut other_kind = new_note();
        other_kind.content.kind = Kind::Decision;
        assert_ne!(
            notes.write(other_kind, 3_000).unwrap().id,
            first.id,
            "another kind is another note"
        );
        let mut other_title = new_note();
        other_title.content.title = "Launch moved to May".to_owned();
        assert_ne!(
            notes.write(other_title, 3_000).unwrap().id,
            first.id,
            "another title is another note"
        );
        let later = DUPLICATE_WINDOW_MS + 1_001;
        assert_ne!(
            notes.write(new_note(), later).unwrap().id,
            first.id,
            "an old note is not recent"
        );
        let mut by_user = new_note();
        by_user.author = Author::User;
        assert_ne!(
            notes.write(by_user, 4_000).unwrap().id,
            first.id,
            "the user may write the same title"
        );
    }

    #[test]
    fn a_twin_of_a_note_that_the_user_edited_keeps_the_user_words() {
        let notes = catalog();
        let first = notes.write(new_note(), 1_000).unwrap();
        let edit = Patch {
            body: Some("Corrected by the user.".to_owned()),
            ..Patch::default()
        };
        notes
            .update(&first.id, edit, None, Author::User, 1_500)
            .unwrap();
        let mut again = new_note();
        again.content.body = "Agent words.".to_owned();
        again.content.tags = vec!["planning".to_owned()];
        let merged = notes.write(again, 2_000).unwrap();
        assert_eq!(merged.id, first.id, "the same note");
        assert_eq!(
            merged.content.body, "Corrected by the user.",
            "the user's text stays"
        );
        assert_eq!(merged.content.tags, ["launch", "planning"], "tags join");
    }

    #[test]
    fn only_a_task_or_a_question_can_be_done() {
        let notes = catalog();
        let note = notes.write(new_note(), 1).unwrap();
        let done = Patch {
            status: Some(Status::Done),
            ..Patch::default()
        };
        assert!(
            notes
                .update(&note.id, done.clone(), None, Author::User, 2)
                .is_err(),
            "a fact"
        );
        let mut n = new_note();
        n.content.kind = Kind::Task;
        let task = notes.write(n, 3).unwrap();
        assert_eq!(
            notes
                .update(&task.id, done, None, Author::User, 4)
                .unwrap()
                .status,
            Status::Done,
            "a task"
        );
    }
}
