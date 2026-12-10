//! Finds the two commands in the words of the user, with no model.

use voice_commands_contract::Language;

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

/// Words that put a question about the weather in the past: it is not a request.
const PAST: [&str; 12] = [
    "была",
    "было",
    "был",
    "были",
    "вчера",
    "прошлую",
    "прошлой",
    "was",
    "were",
    "yesterday",
    "last",
    "did",
];

/// A weather request is a short utterance too.
const WEATHER_MAX_WORDS: usize = 12;

/// Up to this many words make a request with no cue word, such as «погода в Казани».
const BARE_MAX_WORDS: usize = 3;

/// Words that show the user asks for the weather and does not tell about it.
const CUES: [&str; 14] = [
    "покажи",
    "скажи",
    "расскажи",
    "открой",
    "какая",
    "какой",
    "узнай",
    "show",
    "tell",
    "what",
    "whats",
    "open",
    "check",
    "how",
];

/// Words that end a place: the place is the words before them.
const AFTER_PLACE: [&str; 10] = [
    "сегодня",
    "завтра",
    "сейчас",
    "пожалуйста",
    "today",
    "now",
    "please",
    "tomorrow",
    "и",
    "and",
];

/// Words before the place.
const BEFORE_PLACE: [&str; 6] = ["в", "во", "для", "in", "for", "at"];

/// The most words in a place, such as «Нижний Новгород».
const PLACE_MAX_WORDS: usize = 2;

/// What the user asked for the weather.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    /// The place that the user said, if any.
    pub place: Option<String>,
    /// The language of the request.
    pub language: Language,
}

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

fn language_of(text: &str) -> Language {
    if text
        .chars()
        .any(|c| ('а'..='я').contains(&c.to_lowercase().next().unwrap_or(c)) || c == 'ё')
    {
        Language::Ru
    } else {
        Language::En
    }
}

fn is_weather_word(word: &str) -> bool {
    word.starts_with("погод") || word == "weather"
}

/// A forecast is not the weather alone: «прогнозы аналитиков» is speech. It
/// counts only with a cue word, as in «покажи прогноз».
fn is_forecast_word(word: &str) -> bool {
    word.starts_with("прогноз") || word == "forecast"
}

fn place_of(original: &[&str], cleaned: &[String], at: usize) -> Option<String> {
    let after = cleaned.get(at + 1..)?;
    let start = at
        + 1
        + after
            .iter()
            .position(|w| BEFORE_PLACE.contains(&w.as_str()))?
        + 1;
    let place: Vec<&str> = original
        .iter()
        .zip(cleaned)
        .skip(start)
        .take_while(|(_, c)| !AFTER_PLACE.contains(&c.as_str()))
        .take(PLACE_MAX_WORDS)
        .map(|(o, _)| o.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|o| !o.is_empty())
        .collect();
    (!place.is_empty()).then(|| place.join(" "))
}

/// Tells if `text` asks for the weather, and where.
#[must_use]
pub fn hear_weather(text: &str) -> Option<Heard> {
    let original: Vec<&str> = text.split_whitespace().collect();
    let cleaned: Vec<String> = original.iter().map(|w| clean(w)).collect();
    if cleaned.is_empty() || cleaned.len() > WEATHER_MAX_WORDS {
        return None;
    }
    let cue = cleaned.iter().any(|w| CUES.contains(&w.as_str()));
    let at = cleaned
        .iter()
        .position(|w| is_weather_word(w) || (cue && is_forecast_word(w)))?;
    if (!cue && cleaned.len() > BARE_MAX_WORDS)
        || cleaned.iter().any(|w| PAST.contains(&w.as_str()))
    {
        return None;
    }
    Some(Heard {
        place: place_of(&original, &cleaned, at),
        language: language_of(text),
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
            "покажи погоду",
        ] {
            assert!(!hear_stop(text), "{text}");
        }
    }

    #[test]
    fn a_weather_request_gives_the_place_and_the_language() {
        let heard = |t| hear_weather(t).map(|h| (h.place, h.language));
        assert_eq!(heard("Покажи погоду"), Some((None, Language::Ru)));
        assert_eq!(heard("покажи прогноз погоды"), Some((None, Language::Ru)));
        assert_eq!(
            heard("Какая погода в Казани сегодня?"),
            Some((Some("Казани".to_owned()), Language::Ru))
        );
        assert_eq!(
            heard("покажи погоду в Нижнем Новгороде"),
            Some((Some("Нижнем Новгороде".to_owned()), Language::Ru))
        );
        assert_eq!(
            heard("What's the weather in London?"),
            Some((Some("London".to_owned()), Language::En))
        );
        assert_eq!(heard("погода"), Some((None, Language::Ru)));
        assert_eq!(
            heard("погода в Москве"),
            Some((Some("Москве".to_owned()), Language::Ru))
        );
    }

    #[test]
    fn talk_about_the_weather_is_not_a_request() {
        for text in [
            "вчера была отличная погода и мы гуляли весь день",
            "the weather was nice yesterday and we walked",
            "я поеду в Казань",
            "",
        ] {
            assert_eq!(hear_weather(text), None, "{text}");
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

    #[test]
    fn a_forecast_needs_a_cue_and_a_past_question_is_speech() {
        assert!(hear_weather("покажи прогноз").is_some());
        assert!(hear_weather("show me the forecast").is_some());
        assert_eq!(hear_weather("прогнозы аналитиков расходятся"), None);
        assert_eq!(hear_weather("какая погода была вчера"), None);
        assert_eq!(hear_weather("what was the weather like"), None);
    }
}
