//! From a word to Vosk phonemes: a dictionary of the model first, and rules
//! for a word that it does not have.

use std::cmp::Ordering;

/// The dictionary of the model. Each line is a word, a probability and the
/// phonemes. A word can have many lines: the most probable one wins.
#[derive(Clone, Debug)]
pub struct Dictionary {
    text: Vec<u8>,
    /// The start of each line, sorted by word, so a word is found by bisection.
    starts: Vec<u32>,
}

fn word_of(line: &[u8]) -> &[u8] {
    line.split(|byte| *byte == b' ').next().unwrap_or_default()
}

impl Dictionary {
    /// Index the text of the dictionary file.
    #[must_use]
    pub fn parse(text: Vec<u8>) -> Self {
        let mut starts = Vec::new();
        let mut at = 0_usize;
        for line in text.split(|byte| *byte == b'\n') {
            if !line.is_empty()
                && let Ok(start) = u32::try_from(at)
            {
                starts.push(start);
            }
            at += line.len() + 1;
        }
        let mut dictionary = Self { text, starts };
        // The file is sorted. A sort that finds nothing to move costs little.
        let mut order = std::mem::take(&mut dictionary.starts);
        order.sort_by(|a, b| dictionary.compare(*a, *b));
        dictionary.starts = order;
        dictionary
    }

    fn line(&self, start: u32) -> &[u8] {
        let from = usize::try_from(start).unwrap_or(usize::MAX);
        let tail = self.text.get(from..).unwrap_or_default();
        tail.split(|byte| *byte == b'\n').next().unwrap_or_default()
    }

    fn compare(&self, a: u32, b: u32) -> Ordering {
        word_of(self.line(a)).cmp(word_of(self.line(b)))
    }

    /// The phonemes of `word`, as one text with spaces between them.
    #[must_use]
    pub fn get(&self, word: &str) -> Option<&str> {
        let wanted = word.as_bytes();
        let first = self
            .starts
            .partition_point(|start| word_of(self.line(*start)) < wanted);
        let mut best: Option<(f64, &str)> = None;
        for start in self.starts.iter().skip(first) {
            let line = self.line(*start);
            if word_of(line) != wanted {
                break;
            }
            let text = std::str::from_utf8(line).ok()?;
            let mut items = text.splitn(3, ' ');
            let (_, probability, phonemes) = (items.next()?, items.next()?, items.next()?);
            let probability: f64 = probability.parse().unwrap_or(0.0);
            // The first line wins a tie, as in the reference.
            if best.is_none_or(|(most, _)| probability > most) {
                best = Some((probability, phonemes));
            }
        }
        best.map(|(_, phonemes)| phonemes)
    }
}

const SOFT_LETTERS: &str = "яёюиье";
const SYLLABLE_START: &str = "#ъьаяоёуюэеиы-";

const fn hard_soft(c: char) -> Option<&'static str> {
    Some(match c {
        'б' => "b",
        'в' => "v",
        'г' | 'Г' => "g",
        'д' => "d",
        'з' => "z",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' => "n",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'ф' => "f",
        'х' => "h",
        _ => return None,
    })
}

const fn always(c: char) -> Option<&'static str> {
    Some(match c {
        'ж' => "zh",
        'ц' => "c",
        'ч' => "ch",
        'ш' => "sh",
        'щ' => "sch",
        'й' => "j",
        _ => return None,
    })
}

const fn vowel(c: char) -> Option<&'static str> {
    Some(match c {
        'а' | 'я' => "a",
        'у' | 'ю' => "u",
        'о' | 'ё' => "o",
        'э' | 'е' => "e",
        'и' => "i",
        'ы' => "y",
        _ => return None,
    })
}

/// The phonemes of a word by rule. A `+` before a vowel marks its stress.
/// The word is lower case.
#[must_use]
pub fn convert(word: &str) -> String {
    // Each letter with its stress flag; `#` marks the ends of the word.
    let mut letters: Vec<(char, bool)> = Vec::new();
    let mut stress = false;
    for c in format!("#{word}#").chars() {
        if c == '+' {
            stress = true;
        } else {
            letters.push((c, stress));
            stress = false;
        }
    }
    // A consonant before a soft letter is soft. The last mark is left alone.
    let mut sounds: Vec<(String, bool)> = letters
        .iter()
        .map(|(c, stressed)| (c.to_string(), *stressed))
        .collect();
    for (index, window) in letters.windows(2).enumerate() {
        let [(letter, _), (next, _)] = window else {
            continue;
        };
        let replaced = hard_soft(*letter).map_or_else(
            || always(*letter).map(str::to_owned),
            |base| {
                Some(if SOFT_LETTERS.contains(*next) {
                    format!("{base}j")
                } else {
                    base.to_owned()
                })
            },
        );
        if let (Some(sound), Some(slot)) = (replaced, sounds.get_mut(index)) {
            *slot = (sound, false);
        }
    }
    // Vowels carry the stress. «яюеё» at the start of a syllable get a «j» first.
    let mut out: Vec<String> = Vec::new();
    let mut previous = String::new();
    for (sound, stressed) in &sounds {
        let mut chars = sound.chars();
        let single = match (chars.next(), chars.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        };
        let prev_starts = {
            let mut p = previous.chars();
            matches!((p.next(), p.next()), (Some(c), None) if SYLLABLE_START.contains(c))
        };
        if prev_starts && single.is_some_and(|c| "яюеё".contains(c)) {
            out.push("j".to_owned());
        }
        match single.and_then(vowel) {
            Some(base) => out.push(format!("{base}{}", u8::from(*stressed))),
            None => out.push(sound.clone()),
        }
        previous.clone_from(sound);
    }
    out.retain(|sound| !matches!(sound.as_str(), "#" | "+" | "-" | "ь" | "ъ"));
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_match_the_reference() {
        for (word, phonemes) in [
            ("яблоко", "j a0 b l o0 k o0"),
            ("юла", "j u0 l a0"),
            ("мальчик", "m a0 lj ch i0 k"),
            ("щука", "sch u0 k a0"),
            ("ёж", "j o0 zh"),
            ("+ёж", "j o1 zh"),
            ("тест", "tj e0 s t"),
            ("объект", "o0 b j e0 k t"),
            ("быть", "b y0 tj"),
            ("мама", "m a0 m a0"),
        ] {
            assert_eq!(convert(word), phonemes, "{word}");
        }
    }

    #[test]
    fn the_dictionary_gives_the_most_probable_line() {
        let text = "аа 1 a0 a0\nбб 1 b0\nбб 3 b1\nбб 3 b2\nвв 1 v0\n";
        let dictionary = Dictionary::parse(text.as_bytes().to_vec());
        assert_eq!(dictionary.get("аа"), Some("a0 a0"));
        assert_eq!(
            dictionary.get("бб"),
            Some("b1"),
            "the first of two equal lines"
        );
        assert_eq!(dictionary.get("вв"), Some("v0"));
        assert_eq!(dictionary.get("нет"), None);
        assert_eq!(dictionary.get(""), None);
    }

    #[test]
    fn an_unsorted_dictionary_still_finds_each_word() {
        let dictionary = Dictionary::parse("вв 1 v\nаа 1 a\nбб 1 b\n".as_bytes().to_vec());
        assert_eq!(dictionary.get("аа"), Some("a"));
        assert_eq!(dictionary.get("вв"), Some("v"));
    }
}
