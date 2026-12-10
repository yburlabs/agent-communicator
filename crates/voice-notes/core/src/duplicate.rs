//! The near-duplicate check of a new note.
//!
//! An agent that forgets to search writes the same note again. A new note
//! from an agent with the kind and the title of a recent note becomes an
//! update of that note, so the knowledge base keeps one note on the topic.

use voice_notes_contract::{Entity, Link, NewNote, Note, Patch};

use crate::{MAX_ENTITIES, MAX_RANGE, MAX_TAGS};

/// How far back a note counts as recent, in milliseconds: one day.
pub const DUPLICATE_WINDOW_MS: i64 = 24 * 60 * 60 * 1_000;

/// The most recent notes that the check reads.
pub(crate) const DUPLICATE_SCAN: usize = 50;

/// A title in a form that ignores case, spaces and the end mark.
fn plain(title: &str) -> String {
    title
        .trim()
        .trim_end_matches(['.', '!', '?', '…'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether `note` is a recent note with the kind and the title of `new`.
pub(crate) fn is_duplicate(note: &Note, new: &NewNote, now_ms: i64) -> bool {
    note.content.kind == new.content.kind
        && now_ms.saturating_sub(note.created_at_ms) < DUPLICATE_WINDOW_MS
        && plain(&note.content.title) == plain(&new.content.title)
}

/// The items of `old` and then the new items of `new`, at most `limit`.
fn union<T: Clone>(old: &[T], new: &[T], same: impl Fn(&T, &T) -> bool, limit: usize) -> Vec<T> {
    let mut all = old.to_vec();
    for item in new {
        if !all.iter().any(|kept| same(kept, item)) {
            all.push(item.clone());
        }
    }
    all.truncate(limit);
    all
}

/// The update that puts `new` into the recent note `old`.
///
/// The new words replace the old ones. The tags, the entities and the links
/// of both notes stay. The range of turns covers both notes if it can. A
/// note that the user edited keeps its words: only its tags and links change.
pub(crate) fn merge(old: &Note, new: &NewNote) -> Patch {
    let tags = union(
        &old.content.tags,
        &new.content.tags,
        |a, b| a == b,
        MAX_TAGS,
    );
    let mut links: Vec<Link> = old.links.clone();
    for link in &new.links {
        if link.to != old.id && !links.iter().any(|kept| kept.to == link.to) {
            links.push(link.clone());
        }
    }
    let links = (links != old.links).then_some(links);
    if old.locked {
        return Patch {
            tags: Some(tags),
            links,
            ..Patch::default()
        };
    }
    let entities = union(
        &old.content.entities,
        &new.content.entities,
        |a: &Entity, b: &Entity| a.kind == b.kind && a.name.eq_ignore_ascii_case(&b.name),
        MAX_ENTITIES,
    );
    let from = old.source.from_seq.min(new.from_seq);
    let to = old.source.to_seq.max(new.to_seq);
    let (from, to) = if to - from < MAX_RANGE {
        (from, to)
    } else {
        (new.from_seq, new.to_seq)
    };
    let words = &new.content;
    Patch {
        kind: Some(words.kind),
        title: Some(words.title.clone()),
        summary: Some(words.summary.clone()),
        body: Some(words.body.clone()),
        language: Some(words.language.clone()),
        entities: Some(entities),
        tags: Some(tags),
        when: words.when.clone(),
        importance: Some(words.importance),
        confidence: Some(words.confidence),
        from_seq: Some(from),
        to_seq: Some(to),
        links,
        ..Patch::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_ignores_case_spaces_and_the_end_mark() {
        assert_eq!(plain("  Launch  moved to April. "), "launch moved to april");
        assert_eq!(plain("Запуск в АПРЕЛЕ!"), "запуск в апреле");
        assert_ne!(plain("Launch in April"), plain("Launch in May"));
    }

    #[test]
    fn a_union_keeps_the_old_items_first_and_stops_at_the_limit() {
        let both = union(&[1, 2], &[2, 3, 4], |a, b| a == b, 3);
        assert_eq!(both, [1, 2, 3]);
    }
}
