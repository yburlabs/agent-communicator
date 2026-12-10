//! Finds the turn of a microphone that only repeats what an app channel gave.
//!
//! On laptop speakers the microphone hears the video that Chrome plays, so
//! each sentence comes twice: from the tap of the app, with good words, and
//! from the microphone, with worse words. The app channel wins. A turn of
//! the user's own voice shares few words with the app, so it stays.
//!
//! The filter works in audio time. Each time is the wall clock time at which
//! the sound was captured, so a slow engine, which commits late, changes no
//! result: the filter waits until the app engine has passed the microphone
//! turn, and only a cap ends the wait.
//!
//! The filter has no clock: the caller gives the time of each call.

use std::collections::{BTreeMap, VecDeque};

/// A microphone turn needs this many content words to be taken for a copy.
/// A short phrase such as «да, стоп» is the user's, whatever the app says.
const MIN_WORDS: usize = 3;

/// A word with fewer letters is not a content word: it matches too much.
const MIN_LETTERS: usize = 3;

/// At least this share (in tenths) of the content words of the microphone
/// turn must be in the app words around it.
const COVERAGE_TENTHS: usize = 7;

/// Two audio intervals are the same moment if they come this close: the
/// sound takes a short way through the air, and the two clocks differ a little.
const SLACK_MS: i64 = 1_000;

/// A microphone turn waits at most this long, from its commit, for an app
/// engine that is far behind. Then it is the user's.
pub const CAP_MS: i64 = 15_000;

/// The app turns stay this long, in audio time.
const KEEP_MS: i64 = 60_000;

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
    start_ms: i64,
    end_ms: i64,
    words: Vec<Vec<char>>,
}

/// What the filter knows of one app channel.
#[derive(Debug, Default, Clone, Copy)]
struct AppChannel {
    /// The audio time of the last sound that the channel carried.
    last_sound_ms: i64,
    /// The audio time up to which its engine has answered.
    done_ms: i64,
}

#[derive(Debug)]
struct Held<T> {
    start_ms: i64,
    end_ms: i64,
    /// The time of the commit, for the cap.
    since_ms: i64,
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
    /// An app engine has not yet passed the turn: the filter keeps it and
    /// gives it back from [`DuplicateFilter::settle`].
    Held,
}

/// The held turns that [`DuplicateFilter::settle`] decided.
#[derive(Debug, PartialEq, Eq)]
pub struct Settled<T> {
    /// Copies of an app turn: drop them.
    pub dropped: Vec<T>,
    /// The user's turns: give them on.
    pub passed: Vec<T>,
    /// The user's turns that waited for the cap. The caller logs them.
    pub capped: Vec<T>,
}

impl<T> Default for Settled<T> {
    fn default() -> Self {
        Self {
            dropped: Vec::new(),
            passed: Vec::new(),
            capped: Vec::new(),
        }
    }
}

/// Keeps the recent app turns and the microphone turns that wait for them.
#[derive(Debug)]
pub struct DuplicateFilter<T> {
    apps: VecDeque<AppTurn>,
    channels: BTreeMap<String, AppChannel>,
    held: Vec<Held<T>>,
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
            channels: BTreeMap::new(),
            held: Vec::new(),
        }
    }

    /// An app channel carried sound that was captured at `audio_ms`.
    pub fn app_sound(&mut self, channel: &str, audio_ms: i64) {
        let entry = self.channels.entry(channel.to_owned()).or_default();
        entry.last_sound_ms = entry.last_sound_ms.max(audio_ms);
    }

    /// The engine of an app channel has answered for all audio up to `audio_ms`.
    pub fn app_progress(&mut self, channel: &str, audio_ms: i64) {
        let entry = self.channels.entry(channel.to_owned()).or_default();
        entry.done_ms = entry.done_ms.max(audio_ms);
    }

    /// An app channel closed: nothing more comes from it.
    pub fn app_closed(&mut self, channel: &str) {
        self.channels.remove(channel);
    }

    /// An app channel ended a turn that spans `start_ms` to `end_ms` of audio.
    pub fn app_turn(&mut self, channel: &str, start_ms: i64, end_ms: i64, text: &str) {
        self.app_progress(channel, end_ms);
        let newest = end_ms;
        self.apps.retain(|turn| turn.end_ms + KEEP_MS > newest);
        self.apps.push_back(AppTurn {
            start_ms,
            end_ms,
            words: content_words(text),
        });
    }

    /// A microphone channel ended a turn that spans `start_ms` to `end_ms` of
    /// audio, at the time `now_ms`.
    pub fn mic_turn(
        &mut self,
        now_ms: i64,
        start_ms: i64,
        end_ms: i64,
        text: &str,
        payload: T,
    ) -> Mic<T> {
        if self.is_copy_in(start_ms, end_ms, text) {
            return Mic::Drop(payload);
        }
        if content_words(text).len() < MIN_WORDS || !self.waits_for_app(start_ms, end_ms) {
            return Mic::Pass(payload);
        }
        self.held.push(Held {
            start_ms,
            end_ms,
            since_ms: now_ms,
            text: text.to_owned(),
            payload,
        });
        Mic::Held
    }

    /// Decide the held turns that can be decided now: an app turn repeats
    /// them, or no app engine is behind them any more, or the cap is over.
    pub fn settle(&mut self, now_ms: i64) -> Settled<T> {
        let mut settled = Settled::default();
        for held in std::mem::take(&mut self.held) {
            if self.is_copy_in(held.start_ms, held.end_ms, &held.text) {
                settled.dropped.push(held.payload);
            } else if !self.waits_for_app(held.start_ms, held.end_ms) {
                settled.passed.push(held.payload);
            } else if held.since_ms + CAP_MS <= now_ms {
                settled.capped.push(held.payload);
            } else {
                self.held.push(held);
            }
        }
        settled
    }

    /// Every held turn, when the listening ends. They are the user's.
    pub fn release_all(&mut self) -> Vec<T> {
        std::mem::take(&mut self.held)
            .into_iter()
            .map(|held| held.payload)
            .collect()
    }

    /// An app channel that carried sound in or after the interval has not yet
    /// answered for all of it.
    fn waits_for_app(&self, start_ms: i64, end_ms: i64) -> bool {
        self.channels.values().any(|channel| {
            channel.last_sound_ms + SLACK_MS >= start_ms && channel.done_ms + SLACK_MS < end_ms
        })
    }

    fn is_copy_in(&self, start_ms: i64, end_ms: i64, text: &str) -> bool {
        let near: Vec<Vec<char>> = self
            .apps
            .iter()
            .filter(|turn| turn.start_ms <= end_ms + SLACK_MS && turn.end_ms + SLACK_MS >= start_ms)
            .flat_map(|turn| turn.words.iter().cloned())
            .collect();
        is_copy(text, &near)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: &str = "In my lab we study how memory works and why we forget";
    const COPY: &str = "in my lap we study how memory works and we forget";
    const OWN: &str = "remind me to call the bank tomorrow morning";
    const APP: &str = "output:chrome";

    /// The video says its sentence in audio time 10 s to 14 s.
    fn video(f: &mut DuplicateFilter<i32>) {
        f.app_sound(APP, 14_000);
    }

    #[test]
    fn a_worse_copy_of_the_app_turn_is_dropped() {
        let mut f = DuplicateFilter::new();
        f.app_turn(APP, 10_000, 14_000, VIDEO);
        assert_eq!(f.mic_turn(15_000, 10_100, 14_000, COPY, 1), Mic::Drop(1));
    }

    #[test]
    fn a_copy_that_comes_first_waits_and_the_app_turn_drops_it() {
        let mut f = DuplicateFilter::new();
        video(&mut f);
        assert_eq!(f.mic_turn(15_000, 10_100, 14_000, COPY, 1), Mic::Held);
        assert!(
            f.settle(16_000).dropped.is_empty(),
            "the app is not there yet"
        );
        f.app_turn(APP, 10_000, 14_000, VIDEO);
        let settled = f.settle(17_000);
        assert_eq!(settled.dropped, vec![1]);
        assert!(settled.passed.is_empty() && settled.capped.is_empty());
    }

    #[test]
    fn the_result_is_the_same_when_the_app_commits_10_s_after_the_microphone() {
        for lag_ms in [0, 2_000, 10_000] {
            let mut f = DuplicateFilter::new();
            video(&mut f);
            let verdict = f.mic_turn(15_000, 10_100, 14_000, COPY, 1);
            let mut dropped = verdict == Mic::Drop(1);
            if verdict == Mic::Held {
                // Each second that passes decides nothing: the app engine is behind.
                for now in (16_000..15_000 + lag_ms).step_by(1_000) {
                    let settled = f.settle(now);
                    assert!(settled.passed.is_empty() && settled.capped.is_empty());
                    dropped |= !settled.dropped.is_empty();
                }
                f.app_turn(APP, 10_000, 14_000, VIDEO);
                dropped |= f.settle(15_000 + lag_ms).dropped == vec![1];
            }
            assert!(dropped, "a lag of {lag_ms} ms must not matter");
        }
    }

    #[test]
    fn the_users_speech_is_kept_when_the_app_engine_passes_it_with_other_words() {
        let mut f = DuplicateFilter::new();
        video(&mut f);
        assert_eq!(f.mic_turn(15_000, 10_100, 14_000, OWN, 3), Mic::Held);
        f.app_turn(APP, 10_000, 14_000, VIDEO);
        assert_eq!(f.settle(16_000).passed, vec![3]);
    }

    #[test]
    fn the_users_speech_waits_as_long_as_the_app_engine_is_behind() {
        let mut f = DuplicateFilter::new();
        video(&mut f);
        assert_eq!(f.mic_turn(15_000, 10_100, 14_000, OWN, 3), Mic::Held);
        assert_eq!(f.settle(15_000 + CAP_MS - 1), Settled::default());
        let capped = f.settle(15_000 + CAP_MS).capped;
        assert_eq!(capped, vec![3], "the cap ends the wait");
    }

    #[test]
    fn an_app_that_closed_no_longer_holds_a_turn() {
        let mut f = DuplicateFilter::new();
        video(&mut f);
        assert_eq!(f.mic_turn(15_000, 10_100, 14_000, OWN, 3), Mic::Held);
        f.app_closed(APP);
        assert_eq!(f.settle(15_100).passed, vec![3]);
    }

    #[test]
    fn the_users_speech_passes_at_once_when_no_app_has_sound() {
        let mut f = DuplicateFilter::new();
        assert_eq!(f.mic_turn(15_000, 10_100, 14_000, OWN, 3), Mic::Pass(3));
        // An app that went quiet before the user spoke does not count.
        f.app_sound(APP, 5_000);
        assert_eq!(f.mic_turn(25_000, 20_000, 24_000, OWN, 4), Mic::Pass(4));
    }

    #[test]
    fn a_short_turn_is_the_users_even_if_the_app_says_the_words() {
        let mut f = DuplicateFilter::new();
        f.app_turn(APP, 10_000, 14_000, "yes stop now please");
        assert_eq!(
            f.mic_turn(15_000, 10_100, 11_000, "yes stop", 5),
            Mic::Pass(5)
        );
    }

    #[test]
    fn a_turn_that_shares_few_words_with_the_app_stays() {
        let mut f = DuplicateFilter::new();
        f.app_turn(APP, 10_000, 14_000, VIDEO);
        let own = "in my lab I will buy bread and milk tonight";
        assert_eq!(f.mic_turn(15_000, 10_100, 14_000, own, 6), Mic::Pass(6));
    }

    #[test]
    fn an_app_turn_of_another_moment_does_not_match() {
        let mut f = DuplicateFilter::new();
        f.app_turn(APP, 10_000, 14_000, VIDEO);
        assert_eq!(f.mic_turn(75_000, 70_000, 74_000, COPY, 7), Mic::Pass(7));
    }

    #[test]
    fn russian_text_matches_with_yo_and_case() {
        let mut f = DuplicateFilter::new();
        f.app_turn(APP, 0, 4_000, "Всё это очень интересно и важно для нас");
        let copy = "все это очень интересно и важно для нас";
        assert_eq!(f.mic_turn(5_000, 100, 4_000, copy, 8), Mic::Drop(8));
    }

    #[test]
    fn release_all_gives_every_held_turn() {
        let mut f = DuplicateFilter::new();
        video(&mut f);
        assert_eq!(f.mic_turn(15_000, 10_100, 14_000, OWN, 3), Mic::Held);
        assert_eq!(f.release_all(), vec![3]);
        assert_eq!(f.release_all().len(), 0);
    }

    #[test]
    fn words_that_differ_by_one_letter_are_the_same_word() {
        let word = |s: &str| s.chars().collect::<Vec<_>>();
        assert!(same_word(&word("lab"), &word("lap")));
        assert!(same_word(&word("works"), &word("work")));
        assert!(!same_word(&word("lab"), &word("bank")));
    }
}
