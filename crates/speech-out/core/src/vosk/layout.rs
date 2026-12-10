//! From a sentence to what the Vosk model takes: the phonemes, with five
//! numbers for each (the sound, the mark after the word, the quote, the last
//! mark and the last sentence mark), and the prosody row of the word that
//! each phoneme belongs to.

use std::collections::HashMap;
use std::hash::BuildHasher;

use super::g2p::{Dictionary, convert};
use super::numbers::{latin_to_russian, number_words};

/// What the model takes for one sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// The five numbers of each phoneme.
    pub rows: Vec<[i64; 5]>,
    /// For each phoneme, the row of the prosody model that it takes.
    pub words: Vec<usize>,
}

/// The pieces whose prosody row the model keeps: the first piece of each word,
/// the marks of the text excluded, and `[CLS]` and `[SEP]` included.
#[must_use]
pub fn kept_pieces(tokens: &[String]) -> Vec<usize> {
    tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| {
            let first = token.chars().next();
            first != Some('#') && !first.is_some_and(|c| "-,.?!;:\"".contains(c))
        })
        .map(|(index, _)| index)
        .collect()
}

fn is_mark(word: &str) -> bool {
    matches!(
        word,
        "..." | "- " | "," | "." | "?" | "!" | ";" | ":" | "\"" | "(" | ")" | " "
    )
}

/// Cut a text at the marks: `...`, a dash and a space, and one of `,.?!;:"() `.
/// The marks stay as pieces of their own.
fn split_marks(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut word = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let mark_len = if rest.starts_with("...") {
            3
        } else if rest.starts_with("- ") {
            2
        } else if ",.?!;:\"() ".contains(c) {
            c.len_utf8()
        } else {
            0
        };
        if mark_len == 0 {
            word.push(c);
            rest = rest.get(c.len_utf8()..).unwrap_or_default();
        } else {
            if !word.is_empty() {
                parts.push(std::mem::take(&mut word));
            }
            parts.push(rest.get(..mark_len).unwrap_or_default().to_owned());
            rest = rest.get(mark_len..).unwrap_or_default();
        }
    }
    if !word.is_empty() {
        parts.push(word);
    }
    parts
}

/// One phoneme before the numbers: its name, the marks after it, the quote
/// and the word it belongs to.
struct Phoneme {
    name: String,
    marks: Vec<String>,
    quote: i64,
    word: usize,
}

/// Lay out one sentence of lower case Russian words and marks. A phoneme that
/// the model does not know is left out.
#[must_use]
pub fn layout<S: BuildHasher>(
    text: &str,
    dictionary: &Dictionary,
    ids: &HashMap<String, i64, S>,
) -> Layout {
    let mut phonemes = vec![Phoneme {
        name: "^".to_owned(),
        marks: Vec::new(),
        quote: 0,
        word: 0,
    }];
    let text = text.replace(" -", "- ").to_lowercase();
    let (mut quote, mut marks, mut word_index) = (0_i64, Vec::<String>::new(), 1_usize);
    for part in split_marks(&text) {
        if part == "\"" {
            quote = 1 - quote;
        } else if part == "- " || part == "-" {
            marks.push("-".to_owned());
        } else if part == " " {
            phonemes.push(Phoneme {
                name: " ".to_owned(),
                marks: std::mem::take(&mut marks),
                quote,
                word: word_index,
            });
        } else if is_mark(&part) {
            marks.push(part);
        } else {
            let found = dictionary
                .get(&part)
                .map_or_else(|| convert(&part), str::to_owned);
            for name in found.split_whitespace() {
                phonemes.push(Phoneme {
                    name: name.to_owned(),
                    marks: Vec::new(),
                    quote,
                    word: word_index,
                });
            }
            marks.clear();
            word_index += 1;
        }
    }
    phonemes.push(Phoneme {
        name: " ".to_owned(),
        marks,
        quote,
        word: word_index,
    });
    phonemes.push(Phoneme {
        name: "$".to_owned(),
        marks: Vec::new(),
        quote: 0,
        word: word_index,
    });
    numbers(&phonemes, ids)
}

/// Give each phoneme its numbers. The marks to the right of a phoneme set its
/// last mark and last sentence mark, so the walk goes from the end.
fn numbers<S: BuildHasher>(phonemes: &[Phoneme], ids: &HashMap<String, i64, S>) -> Layout {
    let id = |name: &str| ids.get(name).copied();
    let (mut last, mut last_sentence) = (" ".to_owned(), " ".to_owned());
    let mut reversed = Vec::new();
    for phoneme in phonemes.iter().rev() {
        let has = |mark: &str| phoneme.marks.iter().any(|m| m == mark);
        for sentence_mark in ["...", ".", "!", "?", "-"] {
            if has(sentence_mark) {
                sentence_mark.clone_into(&mut last_sentence);
                break;
            }
        }
        if let Some(first) = phoneme.marks.first() {
            first.clone_into(&mut last);
        }
        let own = phoneme.marks.first().map_or("_", String::as_str);
        if let (Some(sound), Some(mark), Some(after), Some(sentence)) =
            (id(&phoneme.name), id(own), id(&last), id(&last_sentence))
        {
            reversed.push(([sound, mark, phoneme.quote, after, sentence], phoneme.word));
        }
    }
    reversed.reverse();
    let (rows, words) = reversed.into_iter().unzip();
    Layout { rows, words }
}

/// The text of a sentence as the voice can say it: digits and Latin letters
/// are written out in Russian, quotes become `"`, and a character that the
/// voice does not know is a space.
#[must_use]
pub fn spoken(text: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while let Some(c) = chars.get(index).copied() {
        index += 1;
        match c {
            '0'..='9' => {
                let mut end = index;
                while chars.get(end).is_some_and(char::is_ascii_digit) {
                    end += 1;
                }
                let number: String = chars
                    .get(index - 1..end)
                    .unwrap_or_default()
                    .iter()
                    .collect();
                // A sign before the digits, at the start of a word, is «минус».
                let minus = out.ends_with('-') && (out.len() == 1 || out.ends_with(" -"));
                if minus {
                    out.truncate(out.len() - 1);
                    out.push_str("минус ");
                }
                out.push_str(&number_words(number.parse().unwrap_or(0)));
                index = end;
                // A decimal comma or point: «5,5» is «пять запятая пять».
                if matches!(chars.get(index), Some(',' | '.'))
                    && chars.get(index + 1).is_some_and(char::is_ascii_digit)
                {
                    out.push_str(" запятая ");
                    index += 1;
                }
            }
            '%' => out.push_str(" процентов "),
            '«' | '»' | '„' | '“' | '”' => out.push('"'),
            '—' | '–' => out.push('-'),
            '…' => out.push_str("..."),
            'a'..='z' | 'A'..='Z' => {
                let mut end = index;
                while chars.get(end).is_some_and(char::is_ascii_alphabetic) {
                    end += 1;
                }
                let word: String = chars
                    .get(index - 1..end)
                    .unwrap_or_default()
                    .iter()
                    .collect();
                out.push_str(&latin_to_russian(&word));
                index = end;
            }
            'а'..='я'
            | 'А'..='Я'
            | 'ё'
            | 'Ё'
            | ','
            | '.'
            | '?'
            | '!'
            | ';'
            | ':'
            | '"'
            | '('
            | ')'
            | '-' => {
                out.push(c);
            }
            _ => out.push(' '),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_and_foreign_letters_are_written_out() {
        assert_eq!(
            spoken("Сейчас 5 градусов, ночью -3."),
            "Сейчас пять градусов, ночью минус три."
        );
        assert_eq!(
            spoken("К 12:30 в «Zoom»"),
            "К двенадцать:тридцать в \"зум\""
        );
        assert_eq!(spoken("Влажность 40%"), "Влажность сорок процентов");
        assert_eq!(
            spoken("Температура 5,5 градуса"),
            "Температура пять запятая пять градуса"
        );
        assert_eq!(spoken("Привет — мир… ok"), "Привет - мир... ок");
        assert_eq!(spoken("  a  \n b "), "а б");
    }

    #[test]
    fn marks_split_off_and_the_dots_stay_together() {
        assert_eq!(
            split_marks("да... нет, ок- так"),
            ["да", "...", " ", "нет", ",", " ", "ок", "- ", "так"].map(str::to_owned)
        );
    }

    #[test]
    fn only_the_first_piece_of_each_word_keeps_its_row() {
        let tokens = ["[CLS]", "бел", "##граде", ",", "дождь", ".", "[SEP]"].map(str::to_owned);
        assert_eq!(kept_pieces(&tokens), [0, 1, 4, 6]);
    }
}
