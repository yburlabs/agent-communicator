//! The front end of the Vosk voice. It has no I/O: it turns a sentence into
//! the numbers that the model takes, and the worker runs the model.
//!
//! This is a port of the Python package `vosk-tts` (Apache-2.0, Alpha Cephei)
//! for the model `vosk-model-tts-ru-0.9-multi`, whose type is `multistream_v1`.

mod g2p;
mod layout;
mod numbers;
mod wordpiece;

pub use g2p::{Dictionary, convert};
pub use layout::{Layout, kept_pieces, layout, spoken};
pub use numbers::{latin_to_russian, number_words};
pub use wordpiece::{Encoding, Vocabulary};

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    /// Cases that the reference Python package produced for the real model.
    #[derive(serde::Deserialize)]
    struct Fixture {
        vocab: HashMap<String, i64>,
        dictionary: Vec<String>,
        phoneme_id_map: HashMap<String, i64>,
        cases: Vec<Case>,
    }

    #[derive(serde::Deserialize)]
    struct Case {
        text: String,
        tokens: Vec<String>,
        ids: Vec<i64>,
        rows: Vec<[i64; 5]>,
        embeddings: usize,
    }

    #[test]
    fn the_tokens_and_the_phonemes_match_the_reference() {
        let fixture: Fixture = serde_json::from_str(include_str!("vosk/fixture.json")).unwrap();
        let vocabulary = Vocabulary::from_pairs(fixture.vocab);
        let dictionary = Dictionary::parse(fixture.dictionary.join("\n").into_bytes());
        for case in fixture.cases {
            let encoding = vocabulary.encode(&case.text);
            assert_eq!(encoding.tokens, case.tokens, "{}", case.text);
            assert_eq!(encoding.ids, case.ids, "{}", case.text);
            let laid = layout(&case.text, &dictionary, &fixture.phoneme_id_map);
            assert_eq!(laid.rows, case.rows, "{}", case.text);
            // Each phoneme takes a prosody row that exists: the kept pieces of the text.
            let kept = kept_pieces(&encoding.tokens).len();
            assert!(laid.words.iter().all(|word| *word < kept), "{}", case.text);
            assert_eq!(laid.words.len(), case.embeddings, "{}", case.text);
        }
    }
}
