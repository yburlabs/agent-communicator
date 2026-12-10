//! The domain and use cases of the `speech-out` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `speech-out-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

mod choice;
pub mod vosk;

pub use choice::{
    Choice, Engine, ExtraVoice, Plan, Preferences, Quality, ReadLanguage, SystemVoice, best_system,
    decide, is_reading_voice, pick_engine,
};

/// The longest piece that goes to the engine at once, in characters. A longer
/// sentence breaks at a comma or a space, so that sound starts early.
const LONGEST: usize = 220;

/// Split a text into the sentences that the speaker reads one by one.
///
/// A sentence ends after `.`, `!`, `?` or `…` (one or more) that is followed
/// by a space, or at a line break. Numbers such as `3.5` do not split. A
/// piece with no letter or digit, such as `—`, is dropped.
#[must_use]
pub fn split_sentences(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    for line in text.lines() {
        for piece in cut_line(line) {
            push(&mut sentences, piece);
        }
    }
    sentences
}

const fn is_mark(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…')
}

const fn is_closer(c: char) -> bool {
    matches!(c, '"' | '»' | ')' | '\'' | '”')
}

/// Cut one line after each sentence mark that is followed by a space or the
/// end. Closing quotes and brackets after the mark stay with the sentence.
fn cut_line(line: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut chars = line.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if !is_mark(c) {
            continue;
        }
        let mut end = at + c.len_utf8();
        while let Some(&(next, n)) = chars.peek() {
            if !(is_mark(n) || is_closer(n)) {
                break;
            }
            end = next + n.len_utf8();
            chars.next();
        }
        if line
            .get(end..)
            .is_none_or(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            pieces.push(line.get(start..end).unwrap_or_default());
            start = end;
        }
    }
    pieces.push(line.get(start..).unwrap_or_default());
    pieces
}

fn push(sentences: &mut Vec<String>, piece: &str) {
    let piece = piece.trim();
    if !piece.chars().any(char::is_alphanumeric) {
        return;
    }
    let mut rest = piece;
    while rest.chars().count() > LONGEST {
        let cut = break_point(rest);
        let (head, tail) = rest.split_at(cut);
        sentences.push(head.trim().to_owned());
        rest = tail.trim_start();
    }
    sentences.push(rest.to_owned());
}

/// The byte index where to cut a long piece: after the last comma, semicolon
/// or colon before `LONGEST` characters, else after the last space, else at the limit.
fn break_point(text: &str) -> usize {
    let limit = text
        .char_indices()
        .nth(LONGEST)
        .map_or(text.len(), |(at, _)| at);
    let head = text.get(..limit).unwrap_or(text);
    let after = |marks: &[char]| {
        head.rmatch_indices(marks)
            .next()
            .map(|(at, mark)| at + mark.len())
    };
    after(&[',', ';', ':'])
        .or_else(|| after(&[' ']))
        .filter(|at| *at > 0)
        .unwrap_or(limit)
}

/// A voice that an engine offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    /// The engine that runs it, such as `piper`.
    pub engine: String,
    /// The name of the voice, such as `ru_RU-dmitri-medium`.
    pub name: String,
    /// The language code, such as `ru`.
    pub language: String,
}

/// The base of a language tag: `ru-RU`, `ru_RU` and `RU` all give `ru`.
#[must_use]
pub fn language_base(tag: &str) -> String {
    tag.split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// The voice for `language`. With several voices for one language, the first
/// in the list wins, so the order of `models.toml` is the choice.
#[must_use]
pub fn voice_for<'a>(voices: &'a [Voice], language: &str) -> Option<&'a Voice> {
    let wanted = language_base(language);
    voices.iter().find(|voice| voice.language == wanted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(name: &str, language: &str) -> Voice {
        Voice {
            engine: "piper".to_owned(),
            name: name.to_owned(),
            language: language.to_owned(),
        }
    }

    #[test]
    fn a_text_splits_into_sentences() {
        let text = "Привет. Как дела? Хорошо! Это 3.5 метра…   Конец.";
        assert_eq!(
            split_sentences(text),
            vec![
                "Привет.",
                "Как дела?",
                "Хорошо!",
                "Это 3.5 метра…",
                "Конец."
            ],
        );
    }

    #[test]
    fn a_line_break_ends_a_sentence_and_marks_alone_are_dropped() {
        assert_eq!(
            split_sentences("- one\n— \ntwo and more"),
            vec!["- one", "two and more"],
        );
        assert!(split_sentences("...  ?!").is_empty(), "no words");
        assert!(split_sentences("").is_empty(), "empty");
    }

    #[test]
    fn a_closing_quote_stays_with_its_sentence() {
        assert_eq!(
            split_sentences("Он сказал: «Идём.» Потом ушёл."),
            vec!["Он сказал: «Идём.»", "Потом ушёл."],
        );
    }

    #[test]
    fn a_long_sentence_breaks_at_a_comma() {
        let part = "слово ".repeat(25);
        let text = format!("{part}, {part}, {part}.");
        let pieces = split_sentences(&text);
        assert!(pieces.len() >= 2, "{pieces:?}");
        assert!(
            pieces.iter().all(|p| p.chars().count() <= LONGEST),
            "{pieces:?}"
        );
    }

    #[test]
    fn the_first_voice_of_a_language_wins() {
        let voices = vec![
            voice("ru_RU-dmitri-medium", "ru"),
            voice("en_US-libritts_r-medium", "en"),
            voice("ru_RU-denis-medium", "ru"),
        ];
        assert_eq!(
            voice_for(&voices, "ru-RU").map(|v| v.name.as_str()),
            Some("ru_RU-dmitri-medium")
        );
        assert_eq!(
            voice_for(&voices, "EN").map(|v| v.name.as_str()),
            Some("en_US-libritts_r-medium")
        );
        assert_eq!(voice_for(&voices, "uk"), None, "no voice");
    }

    #[test]
    fn language_tags_reduce_to_their_base() {
        assert_eq!(language_base("pt_BR"), "pt");
        assert_eq!(language_base("RU"), "ru");
    }
}
