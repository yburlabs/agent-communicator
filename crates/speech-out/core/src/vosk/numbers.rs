//! Numbers and foreign letters as Russian words. The Vosk voice knows only
//! Russian letters, so the front end writes digits and Latin letters out first.

const ONES: [&str; 10] = [
    "ноль",
    "один",
    "два",
    "три",
    "четыре",
    "пять",
    "шесть",
    "семь",
    "восемь",
    "девять",
];
const TEENS: [&str; 10] = [
    "десять",
    "одиннадцать",
    "двенадцать",
    "тринадцать",
    "четырнадцать",
    "пятнадцать",
    "шестнадцать",
    "семнадцать",
    "восемнадцать",
    "девятнадцать",
];
const TENS: [&str; 10] = [
    "",
    "",
    "двадцать",
    "тридцать",
    "сорок",
    "пятьдесят",
    "шестьдесят",
    "семьдесят",
    "восемьдесят",
    "девяносто",
];
const HUNDREDS: [&str; 10] = [
    "",
    "сто",
    "двести",
    "триста",
    "четыреста",
    "пятьсот",
    "шестьсот",
    "семьсот",
    "восемьсот",
    "девятьсот",
];

/// The group names: thousand (feminine), million, billion, with their 3 forms
/// for 1, 2 to 4, and 5 or more.
const GROUPS: [[&str; 3]; 3] = [
    ["тысяча", "тысячи", "тысяч"],
    ["миллион", "миллиона", "миллионов"],
    ["миллиард", "миллиарда", "миллиардов"],
];

fn word<'a>(table: &'a [&'a str], index: usize) -> &'a str {
    table.get(index).copied().unwrap_or_default()
}

/// The words of a number below 1000. `feminine` writes «одна» and «две».
fn below_thousand(n: u32, feminine: bool, out: &mut Vec<String>) {
    let hundreds = usize::try_from(n / 100).unwrap_or(0);
    let rest = n % 100;
    if hundreds > 0 {
        out.push(word(&HUNDREDS, hundreds).to_owned());
    }
    if rest >= 20 {
        out.push(word(&TENS, usize::try_from(rest / 10).unwrap_or(0)).to_owned());
    }
    let last = if rest >= 20 { rest % 10 } else { rest };
    if (10..20).contains(&rest) {
        out.push(word(&TEENS, usize::try_from(rest - 10).unwrap_or(0)).to_owned());
    } else if last > 0 {
        let text = match (feminine, last) {
            (true, 1) => "одна",
            (true, 2) => "две",
            _ => word(&ONES, usize::try_from(last).unwrap_or(0)),
        };
        out.push(text.to_owned());
    }
}

/// The form of a group name for a count: 1 · 2 to 4 · other.
const fn form(count: u32) -> usize {
    let last_two = count % 100;
    let last = count % 10;
    if last_two >= 11 && last_two <= 19 {
        2
    } else if last == 1 {
        0
    } else if last >= 2 && last <= 4 {
        1
    } else {
        2
    }
}

/// A whole number in words, in the nominative: 12 gives «двенадцать».
#[must_use]
pub fn number_words(n: u64) -> String {
    if n == 0 {
        return "ноль".to_owned();
    }
    let mut parts: Vec<u32> = Vec::new();
    let mut rest = n;
    while rest > 0 {
        parts.push(u32::try_from(rest % 1000).unwrap_or(0));
        rest /= 1000;
    }
    let mut out: Vec<String> = Vec::new();
    for (index, part) in parts.iter().enumerate().rev() {
        if *part == 0 {
            continue;
        }
        // Thousands are feminine: «одна тысяча», «две тысячи».
        below_thousand(*part, index == 1, &mut out);
        if index >= 1
            && let Some(names) = GROUPS.get(index - 1)
        {
            out.push(
                names
                    .get(form(*part))
                    .copied()
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
    }
    out.join(" ")
}

/// The Russian letters for a Latin word: rough, but a sound that the voice can say.
#[must_use]
pub fn latin_to_russian(text: &str) -> String {
    const PAIRS: [(&str, &str); 7] = [
        ("sh", "ш"),
        ("ch", "ч"),
        ("zh", "ж"),
        ("ee", "и"),
        ("oo", "у"),
        ("th", "т"),
        ("ph", "ф"),
    ];
    let lower = text.to_lowercase();
    let mut out = String::new();
    let mut rest = lower.as_str();
    'next: while let Some(first) = rest.chars().next() {
        for (pair, russian) in PAIRS {
            if let Some(tail) = rest.strip_prefix(pair) {
                out.push_str(russian);
                rest = tail;
                continue 'next;
            }
        }
        out.push_str(match first {
            'a' => "а",
            'b' => "б",
            'c' | 'k' | 'q' => "к",
            'd' => "д",
            'e' => "е",
            'f' => "ф",
            'g' => "г",
            'h' => "х",
            'i' | 'y' => "и",
            'j' => "дж",
            'l' => "л",
            'm' => "м",
            'n' => "н",
            'o' => "о",
            'p' => "п",
            'r' => "р",
            's' => "с",
            't' => "т",
            'u' => "у",
            'v' | 'w' => "в",
            'x' => "кс",
            'z' => "з",
            _ => "",
        });
        rest = rest.get(first.len_utf8()..).unwrap_or_default();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_in_the_nominative() {
        assert_eq!(number_words(0), "ноль");
        assert_eq!(number_words(5), "пять");
        assert_eq!(number_words(12), "двенадцать");
        assert_eq!(number_words(21), "двадцать один");
        assert_eq!(number_words(100), "сто");
        assert_eq!(number_words(345), "триста сорок пять");
        assert_eq!(number_words(1000), "одна тысяча");
        assert_eq!(number_words(2000), "две тысячи");
        assert_eq!(number_words(5021), "пять тысяч двадцать один");
        assert_eq!(number_words(11_000), "одиннадцать тысяч");
        assert_eq!(number_words(1_000_001), "один миллион один");
        assert_eq!(
            number_words(2_500_000_000),
            "два миллиарда пятьсот миллионов"
        );
    }

    #[test]
    fn latin_words_get_russian_letters() {
        assert_eq!(latin_to_russian("Peter"), "петер");
        assert_eq!(latin_to_russian("shell"), "шелл");
        assert_eq!(latin_to_russian("A1"), "а");
    }
}
