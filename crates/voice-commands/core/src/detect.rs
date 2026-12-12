//! Finds the stop command in the words of the user, with no model.

/// Phrases that stop everything. Each is a run of whole words.
const STOP_PHRASES: [&[&str]; 8] = [
    &["стоп"],
    &["остановись"],
    &["остановите"],
    &["не", "делай", "этого"],
    &["хватит"],
    &["stop"],
    &["stop", "it"],
    &["enough"],
];

/// A stop is a short utterance. A long sentence with the word "stop" in it is speech.
const STOP_MAX_WORDS: usize = 4;

/// Words that can stand around a stop phrase, as in «ну всё, хватит». A stop
/// holds only a phrase and these words: «этого хватит на троих» is speech.
const STOP_FILLERS: [&str; 13] = [
    "ну",
    "все",
    "так",
    "эй",
    "ладно",
    "пожалуйста",
    "ok",
    "okay",
    "hey",
    "please",
    "now",
    "just",
    "it",
];

fn clean(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric() || *c == '-')
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ё' { 'е' } else { c })
        .collect()
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(clean)
        .filter(|w| !w.is_empty())
        .collect()
}

/// Tells if `text` is a stop command.
#[must_use]
pub fn hear_stop(text: &str) -> bool {
    let heard = words(text);
    if heard.is_empty() || heard.len() > STOP_MAX_WORDS {
        return false;
    }
    STOP_PHRASES.iter().any(|phrase| {
        heard.windows(phrase.len()).enumerate().any(|(at, run)| {
            run.iter().zip(phrase.iter()).all(|(a, b)| a == b)
                && heard.iter().enumerate().all(|(i, word)| {
                    (at..at + phrase.len()).contains(&i)
                        || STOP_FILLERS.contains(&word.as_str())
                        // «стоп стоп»: the user says the phrase again.
                        || phrase.contains(&word.as_str())
                })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_stop_phrases_stop() {
        for text in [
            "Стоп!",
            "стоп стоп",
            "Остановись.",
            "не делай этого",
            "Хватит",
            "Stop",
            "ну всё, хватит",
        ] {
            assert!(hear_stop(text), "{text}");
        }
    }

    #[test]
    fn speech_with_a_stop_word_is_not_a_stop() {
        for text in [
            "",
            "мы остановились на светофоре и потом поехали дальше",
            "bus stop is near the station",
            "покажи мне код",
        ] {
            assert!(!hear_stop(text), "{text}");
        }
    }

    #[test]
    fn a_stop_holds_only_a_phrase_and_fillers() {
        assert!(hear_stop("ну всё, хватит"));
        assert!(hear_stop("stop it now"));
        for text in [
            "этого хватит на троих",
            "не хватит денег",
            "the bus stop",
            "bus stop",
        ] {
            assert!(!hear_stop(text), "{text}");
        }
    }
}
