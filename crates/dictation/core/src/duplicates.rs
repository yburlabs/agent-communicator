//! Finds the turn of a microphone that only repeats what an app channel gave.
//!
//! On laptop speakers the microphone hears the video that Chrome plays, so
//! each sentence comes twice: from the tap of the app, with good words, and
//! from the microphone, with worse words. The app channel wins. A turn of
//! the user's own voice shares few words with the app, so it stays.
//!
//! The filter has no clock: the caller gives the time of each call.

use std::collections::VecDeque;

/// A microphone turn needs this many content words to be taken for a copy.
/// A short phrase such as «да, стоп» is the user's, whatever the app says.
const MIN_WORDS: usize = 3;

/// A word with fewer letters is not a content word: it matches too much.
const MIN_LETTERS: usize = 3;

/// At least this share (in tenths) of the content words of the microphone
/// turn must be in the app words around it.
const COVERAGE_TENTHS: usize = 7;

/// An app turn and a microphone turn are the same sentence if they commit
/// this close in time. The microphone engine is slower and less sure.
const MATCH_MS: i64 = 3_000;

/// A microphone turn waits this long for the app turn that may come later.
const HOLD_MS: i64 = 3_000;

/// An app channel counts as active for this long after it was heard.
const ACTIVE_MS: i64 = 5_000;

/// The app turns stay this long.
const KEEP_MS: i64 = 15_000;

/// The words of a text that count: lower case, no punctuation, no short words.
fn content_words(text: &str) -> Vec<Vec<char>> {
    text.split_whitespace()
        .map(|word| {
            word.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .map(|c| if c == 'ё' { 'е' } else { c })
                .collect::<Vec<char>>()
        })
        .filter(|word| word.len() >= MIN_LETTERS)
        .collect()
}

/// Tells if `a` and `b` are the same word, or differ by one letter: the
/// engine of the microphone hears «lap» for «lab».
fn same_word(a: &[char], b: &[char]) -> bool {
    if a == b {
        return true;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if long.len() - short.len() > 1 {
        return false;
    }
    let mut misses = 0;
    let (mut i, mut j) = (0, 0);
    while let (Some(x), Some(y)) = (short.get(i), long.get(j)) {
        if x == y {
            i += 1;
            j += 1;
            continue;
        }
        misses += 1;
        if misses > 1 {
            return false;
        }
        if short.len() == long.len() {
            i += 1;
        }
        j += 1;
    }
    misses + (long.len() - j) + (short.len() - i) <= 1
}

/// Tells if the words of `mic` are in `app`.
fn is_copy(mic: &str, app: &[Vec<char>]) -> bool {
    let words = content_words(mic);
    if words.len() < MIN_WORDS {
        return false;
    }
    let found = words
        .iter()
        .filter(|word| app.iter().any(|other| same_word(word, other)))
        .count();
    found * 10 >= words.len() * COVERAGE_TENTHS
}

#[derive(Debug)]
struct AppTurn {
    at_ms: i64,
    words: Vec<Vec<char>>,
}

#[derive(Debug)]
struct Held<T> {
    at_ms: i64,
    text: String,
    payload: T,
}

/// What the filter says of a microphone turn.
#[derive(Debug, PartialEq, Eq)]
pub enum Mic<T> {
    /// The turn is the user's: give it on.
    Pass(T),
    /// The turn repeats an app turn: drop it.
    Drop(T),
    /// The app channel may still give the same sentence: the filter keeps
    /// the turn and gives it back from [`DuplicateFilter::release`], or drops it.
    Held,
}

/// Keeps the recent app turns and the microphone turns that wait for them.
#[derive(Debug)]
pub struct DuplicateFilter<T> {
    apps: VecDeque<AppTurn>,
    held: Vec<Held<T>>,
    app_heard_ms: Option<i64>,
}

impl<T> Default for DuplicateFilter<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> DuplicateFilter<T> {
    /// A filter that has heard nothing.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            apps: VecDeque::new(),
            held: Vec::new(),
            app_heard_ms: None,
        }
    }

    /// An app channel gave words that are not final yet.
    pub const fn app_heard(&mut self, now_ms: i64) {
        self.app_heard_ms = Some(now_ms);
    }

    /// An app channel ended a turn. Returns the held microphone turns that
    /// it repeats: the caller drops them.
    pub fn app_turn(&mut self, now_ms: i64, text: &str) -> Vec<T> {
        self.app_heard_ms = Some(now_ms);
        self.apps.retain(|turn| turn.at_ms + KEEP_MS > now_ms);
        self.apps.push_back(AppTurn {
            at_ms: now_ms,
            words: content_words(text),
        });
        let mut copies = Vec::new();
        let mut rest = Vec::new();
        for held in std::mem::take(&mut self.held) {
            if self.is_copy_at(held.at_ms, &held.text) {
                copies.push(held.payload);
            } else {
                rest.push(held);
            }
        }
        self.held = rest;
        copies
    }

    /// A microphone channel ended a turn.
    pub fn mic_turn(&mut self, now_ms: i64, text: &str, payload: T) -> Mic<T> {
        if self.is_copy_at(now_ms, text) {
            return Mic::Drop(payload);
        }
        let active = self.app_heard_ms.is_some_and(|at| at + ACTIVE_MS > now_ms);
        if !active || content_words(text).len() < MIN_WORDS {
            return Mic::Pass(payload);
        }
        self.held.push(Held {
            at_ms: now_ms,
            text: text.to_owned(),
            payload,
        });
        Mic::Held
    }

    /// The held microphone turns that waited long enough: they are the user's.
    pub fn release(&mut self, now_ms: i64) -> Vec<T> {
        let mut due = Vec::new();
        let mut rest = Vec::new();
        for held in std::mem::take(&mut self.held) {
            if held.at_ms + HOLD_MS <= now_ms {
                due.push(held.payload);
            } else {
                rest.push(held);
            }
        }
        self.held = rest;
        due
    }

    /// Every held turn, when the listening ends.
    pub fn release_all(&mut self) -> Vec<T> {
        std::mem::take(&mut self.held)
            .into_iter()
            .map(|held| held.payload)
            .collect()
    }

    fn is_copy_at(&self, at_ms: i64, text: &str) -> bool {
        let near: Vec<Vec<char>> = self
            .apps
            .iter()
            .filter(|turn| (turn.at_ms - at_ms).abs() <= MATCH_MS)
            .flat_map(|turn| turn.words.iter().cloned())
            .collect();
        is_copy(text, &near)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: &str = "In my lab we study how memory works and why we forget";

    #[test]
    fn a_worse_copy_of_the_app_turn_is_dropped() {
        let mut f = DuplicateFilter::new();
        assert_eq!(f.app_turn(10_000, VIDEO).len(), 0);
        let copy = "in my lap we study how memory works and we forget";
        assert_eq!(f.mic_turn(11_200, copy, 1), Mic::Drop(1));
    }

    #[test]
    fn a_copy_that_comes_first_waits_and_is_dropped_by_the_app_turn() {
        let mut f = DuplicateFilter::new();
        f.app_heard(9_500);
        let copy = "in my lap we study how memory works";
        assert_eq!(f.mic_turn(10_000, copy, 7), Mic::Held);
        assert_eq!(f.app_turn(11_000, VIDEO), vec![7]);
        assert!(f.release(20_000).is_empty(), "the copy is gone");
    }

    #[test]
    fn a_held_turn_that_no_app_repeats_is_released_as_the_users() {
        let mut f = DuplicateFilter::new();
        f.app_heard(9_500);
        let own = "remind me to call the bank tomorrow morning";
        assert_eq!(f.mic_turn(10_000, own, 3), Mic::Held);
        assert!(f.release(12_900).is_empty(), "still waiting");
        assert_eq!(f.release(13_000), vec![3]);
    }

    #[test]
    fn the_users_own_speech_passes_at_once_when_no_app_is_heard() {
        let mut f = DuplicateFilter::new();
        let own = "remind me to call the bank tomorrow morning";
        assert_eq!(f.mic_turn(10_000, own, 1), Mic::Pass(1));
        f.app_heard(10_000);
        assert_eq!(
            f.mic_turn(20_000, own, 2),
            Mic::Pass(2),
            "the app went quiet"
        );
    }

    #[test]
    fn a_short_turn_is_the_users_even_if_the_app_says_the_words() {
        let mut f = DuplicateFilter::new();
        f.app_turn(10_000, "stop it now please stop");
        assert_eq!(f.mic_turn(10_500, "stop it", 1), Mic::Pass(1));
    }

    #[test]
    fn a_turn_that_shares_few_words_with_the_app_stays() {
        let mut f = DuplicateFilter::new();
        f.app_turn(10_000, VIDEO);
        // The user talks over the video: only one word is the same.
        let own = "that is interesting, write down the word memory";
        assert!(matches!(f.mic_turn(10_800, own, 1), Mic::Held));
    }

    #[test]
    fn an_old_app_turn_does_not_match() {
        let mut f = DuplicateFilter::new();
        f.app_turn(10_000, VIDEO);
        let copy = "in my lab we study how memory works";
        assert_eq!(f.mic_turn(20_000, copy, 1), Mic::Pass(1));
    }

    #[test]
    fn russian_text_matches_with_yo_and_case() {
        let mut f = DuplicateFilter::new();
        f.app_turn(10_000, "Всё это очень Важно для нашего проекта");
        assert_eq!(
            f.mic_turn(10_900, "все это очень важно для нашего проекта", 1),
            Mic::Drop(1)
        );
    }

    #[test]
    fn release_all_gives_every_held_turn() {
        let mut f = DuplicateFilter::new();
        f.app_heard(1_000);
        assert_eq!(f.mic_turn(1_100, "one two three four five", 1), Mic::Held);
        assert_eq!(f.release_all(), vec![1]);
        assert_eq!(f.release_all().len(), 0);
    }

    #[test]
    fn words_that_differ_by_one_letter_are_the_same_word() {
        let word = |s: &str| s.chars().collect::<Vec<char>>();
        assert!(same_word(&word("lab"), &word("lap")));
        assert!(same_word(&word("works"), &word("work")));
        assert!(!same_word(&word("lab"), &word("lamp")));
        assert!(!same_word(&word("memory"), &word("mercy")));
    }
}
