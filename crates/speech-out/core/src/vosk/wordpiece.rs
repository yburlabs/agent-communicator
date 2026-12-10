//! A BERT word piece tokenizer, as the Vosk prosody model expects: lower case,
//! no accents (so «й» is «и» and «ё» is «е»), words and punctuation apart,
//! then the longest piece of the vocabulary first.

use std::collections::HashMap;

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

const UNKNOWN: &str = "[UNK]";
const START: &str = "[CLS]";
const END: &str = "[SEP]";
/// A word with more letters is one unknown piece.
const LONGEST_WORD: usize = 100;

/// The vocabulary of the model: each line is a piece, and its number is its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vocabulary {
    ids: HashMap<String, i64>,
}

/// The pieces of a text, with the ids for the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoding {
    /// The id of each piece, `[CLS]` first and `[SEP]` last.
    pub ids: Vec<i64>,
    /// The text of each piece.
    pub tokens: Vec<String>,
}

impl Vocabulary {
    /// Read `vocab.txt`.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let ids = text
            .lines()
            .enumerate()
            .filter_map(|(index, line)| Some((line.to_owned(), i64::try_from(index).ok()?)))
            .collect();
        Self { ids }
    }

    /// A vocabulary from pieces and their ids, for a test.
    #[must_use]
    pub fn from_pairs(pairs: impl IntoIterator<Item = (String, i64)>) -> Self {
        Self {
            ids: pairs.into_iter().collect(),
        }
    }

    fn id(&self, piece: &str) -> Option<i64> {
        self.ids.get(piece).copied()
    }

    /// Cut `text` into pieces.
    #[must_use]
    pub fn encode(&self, text: &str) -> Encoding {
        let mut tokens = vec![START.to_owned()];
        for word in pre_tokenize(&normalize(text)) {
            self.word_pieces(&word, &mut tokens);
        }
        tokens.push(END.to_owned());
        let unknown = self.id(UNKNOWN).unwrap_or(0);
        let ids = tokens
            .iter()
            .map(|token| self.id(token).unwrap_or(unknown))
            .collect();
        Encoding { ids, tokens }
    }

    fn word_pieces(&self, word: &str, tokens: &mut Vec<String>) {
        let chars: Vec<char> = word.chars().collect();
        if chars.len() > LONGEST_WORD {
            tokens.push(UNKNOWN.to_owned());
            return;
        }
        let mut found = Vec::new();
        let mut start = 0;
        while start < chars.len() {
            let mut end = chars.len();
            let mut piece = None;
            while start < end {
                let part: String = chars.get(start..end).unwrap_or_default().iter().collect();
                let candidate = if start > 0 { format!("##{part}") } else { part };
                if self.id(&candidate).is_some() {
                    piece = Some(candidate);
                    break;
                }
                end -= 1;
            }
            let Some(piece) = piece else {
                // No piece fits: the whole word is unknown.
                tokens.push(UNKNOWN.to_owned());
                return;
            };
            found.push(piece);
            start = end;
        }
        tokens.extend(found);
    }
}

fn is_cjk(c: char) -> bool {
    matches!(u32::from(c),
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x20000..=0x2A6DF | 0x2A700..=0x2B73F
        | 0x2B740..=0x2B81F | 0x2B820..=0x2CEAF | 0xF900..=0xFAFF | 0x2F800..=0x2FA1F)
}

/// Clean the text, space out Chinese letters, drop accents and lower the case.
fn normalize(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .filter(|c| *c != '\0' && *c != '\u{fffd}' && (!c.is_control() || c.is_whitespace()))
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .flat_map(|c| {
            if is_cjk(c) {
                vec![' ', c, ' ']
            } else {
                vec![c]
            }
        })
        .collect();
    cleaned
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
}

const fn is_punctuation(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(c, '«' | '»' | '„' | '“' | '”' | '‘' | '’' | '—' | '–' | '…')
}

/// Words apart on spaces, and each punctuation mark alone.
fn pre_tokenize(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    for chunk in text.split_whitespace() {
        let mut current = String::new();
        for c in chunk.chars() {
            if is_punctuation(c) {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
                words.push(c.to_string());
            } else {
                current.push(c);
            }
        }
        if !current.is_empty() {
            words.push(current);
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vocabulary() -> Vocabulary {
        Vocabulary::parse("[PAD]\n[UNK]\n[CLS]\n[SEP]\nи\nпривет\nбел\n##граде\n!\n##и\nнебольшо\n")
    }

    #[test]
    fn a_text_gets_start_and_end_marks_and_each_piece_its_id() {
        let encoding = vocabulary().encode("Привет!");
        assert_eq!(encoding.tokens, ["[CLS]", "привет", "!", "[SEP]"]);
        assert_eq!(encoding.ids, [2, 5, 8, 3]);
    }

    #[test]
    fn a_long_word_breaks_into_pieces() {
        assert_eq!(
            vocabulary().encode("Белграде").tokens,
            ["[CLS]", "бел", "##граде", "[SEP]"]
        );
    }

    #[test]
    fn accents_go_so_a_short_i_is_an_i() {
        assert_eq!(
            vocabulary().encode("небольшой").tokens,
            ["[CLS]", "небольшо", "##и", "[SEP]"]
        );
    }

    #[test]
    fn a_word_with_no_pieces_is_unknown() {
        let encoding = vocabulary().encode("zzz и");
        assert_eq!(encoding.tokens, ["[CLS]", "[UNK]", "и", "[SEP]"]);
        assert_eq!(encoding.ids, [2, 1, 4, 3]);
    }
}
