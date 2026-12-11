//! What the commands say and open: the sentence of the forecast and the weather address.

use voice_commands_contract::{Forecast, Language, Unavailable};

/// Percent-encode `text` for a query.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else if byte == b' ' {
            out.push('+');
        } else {
            out.push('%');
            out.extend([byte >> 4, byte & 15].map(|d| {
                char::from_digit(u32::from(d), 16)
                    .unwrap_or('0')
                    .to_ascii_uppercase()
            }));
        }
    }
    out
}

/// The address of the weather page. It is the only address that the app opens.
#[must_use]
pub fn weather_url(place: &str, language: Language) -> String {
    let word = match language {
        Language::Ru => "погода",
        Language::En => "weather",
    };
    format!(
        "https://www.google.com/search?q={}&hl={}",
        encode(format!("{word} {place}").trim()),
        language.code()
    )
}

/// The names to try for a spoken place. A Russian place comes in a case
/// («в Казани»), so the list also has the nominative guesses.
#[must_use]
pub(crate) fn place_candidates(place: &str) -> Vec<String> {
    let mut all = vec![place.to_owned()];
    let mut chars: Vec<char> = place.chars().collect();
    if chars.len() > 3 && matches!(chars.last(), Some('е' | 'и' | 'у' | 'ы' | 'ю')) {
        chars.pop();
        all.push(chars.iter().collect());
        chars.push('а');
        all.push(chars.iter().collect());
    }
    all
}

pub(crate) const fn ask_city(language: Language) -> &'static str {
    match language {
        Language::Ru => "Назовите город или задайте его в меню, и я прочитаю прогноз",
        Language::En => "Say a city or set it in the menu, and I will read the forecast",
    }
}

/// Why the app does not click on the page. `Off` has no words: the user did not turn it on.
pub(crate) const fn screen_off(why: Unavailable, language: Language) -> &'static str {
    match (why, language) {
        (Unavailable::NoAccessibility, Language::Ru) => {
            "Не могу нажимать на странице: нет разрешения «Универсальный доступ»"
        }
        (Unavailable::NoAccessibility, Language::En) => {
            "I cannot click on the page: the Accessibility permission is missing"
        }
        (Unavailable::NoScreenRecording, Language::Ru) => {
            "Не вижу страницу: нет разрешения «Запись экрана»"
        }
        (Unavailable::NoScreenRecording, Language::En) => {
            "I cannot see the page: the Screen Recording permission is missing"
        }
        (Unavailable::NoWindow, Language::Ru) => "Не нашёл окно браузера",
        (Unavailable::NoWindow, Language::En) => "I did not find the browser window",
        (Unavailable::Off, _) => "",
    }
}

pub(crate) const fn unknown_place(language: Language) -> &'static str {
    match language {
        Language::Ru => "Не нашёл такой город",
        Language::En => "I could not find that place",
    }
}

pub(crate) const fn failed(language: Language) -> &'static str {
    match language {
        Language::Ru => "Не получилось узнать погоду",
        Language::En => "I could not get the weather",
    }
}

const fn describe(code: u8, language: Language) -> &'static str {
    let (ru, en) = match code {
        0 => ("ясно", "clear"),
        1 => ("в основном ясно", "mostly clear"),
        2 => ("переменная облачность", "partly cloudy"),
        3 => ("пасмурно", "overcast"),
        45 | 48 => ("туман", "fog"),
        51..=57 => ("морось", "drizzle"),
        61..=67 => ("дождь", "rain"),
        71..=77 => ("снег", "snow"),
        80..=82 => ("ливень", "showers"),
        85 | 86 => ("снегопад", "snow showers"),
        95..=99 => ("гроза", "a thunderstorm"),
        _ => ("без особенностей", "nothing special"),
    };
    match language {
        Language::Ru => ru,
        Language::En => en,
    }
}

/// «градус», «градуса» or «градусов» for `n`.
const fn degrees_ru(n: u32) -> &'static str {
    match (n % 10, n % 100) {
        (_, 11..=14) => "градусов",
        (1, _) => "градус",
        (2..=4, _) => "градуса",
        _ => "градусов",
    }
}

const fn whole(value: f64) -> i32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a temperature is within a few hundred degrees"
    )]
    #[expect(clippy::as_conversions, reason = "f64 has no TryFrom to i32")]
    let n = value.round() as i32;
    n
}

fn degrees(value: f64, language: Language) -> String {
    let n = whole(value);
    let size = n.unsigned_abs();
    match language {
        Language::Ru => {
            let sign = if n < 0 { "минус " } else { "" };
            format!("{sign}{size} {}", degrees_ru(size))
        }
        Language::En => {
            let sign = if n < 0 { "minus " } else { "" };
            let unit = if size == 1 { "degree" } else { "degrees" };
            format!("{sign}{size} {unit}")
        }
    }
}

/// The sentence that the app speaks for `forecast`.
#[must_use]
pub fn sentence(forecast: &Forecast, language: Language) -> String {
    let now = degrees(forecast.temperature, language);
    let high = degrees(forecast.high, language);
    let low = degrees(forecast.low, language);
    let what = describe(forecast.code, language);
    match language {
        Language::Ru => format!(
            "{}. Сейчас {now}, {what}. Днём до {high}, ночью до {low}.",
            forecast.place
        ),
        Language::En => format!(
            "{}. Now {now}, {what}. High {high}, low {low}.",
            forecast.place
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forecast(t: f64, code: u8) -> Forecast {
        Forecast {
            place: "Казань".to_owned(),
            temperature: t,
            high: t + 3.0,
            low: t - 4.0,
            code,
        }
    }

    #[test]
    fn the_sentence_agrees_with_the_number() {
        assert_eq!(
            sentence(&forecast(1.0, 3), Language::Ru),
            "Казань. Сейчас 1 градус, пасмурно. Днём до 4 градуса, ночью до минус 3 градуса."
        );
        assert!(sentence(&forecast(12.0, 0), Language::Ru).contains("12 градусов, ясно"));
        assert!(sentence(&forecast(-5.4, 71), Language::Ru).contains("минус 5 градусов, снег"));
        assert!(
            sentence(&forecast(2.0, 61), Language::En)
                .contains("Now 2 degrees, rain. High 5 degrees, low minus 2 degrees.")
        );
    }

    #[test]
    fn the_address_is_the_fixed_template_with_an_encoded_place() {
        assert_eq!(
            weather_url("Kazan", Language::En),
            "https://www.google.com/search?q=weather+Kazan&hl=en"
        );
        let url = weather_url("Казани & co", Language::Ru);
        assert!(
            url.starts_with("https://www.google.com/search?q=%D0%BF"),
            "{url}"
        );
        assert!(
            url.contains("%26"),
            "an ampersand cannot end the query: {url}"
        );
        assert!(!url.contains(' '), "{url}");
    }

    #[test]
    fn a_declined_place_has_nominative_guesses() {
        assert_eq!(place_candidates("Казани"), ["Казани", "Казан", "Казана"]);
        assert_eq!(place_candidates("Москве"), ["Москве", "Москв", "Москва"]);
        assert_eq!(place_candidates("London"), ["London"]);
    }
}
