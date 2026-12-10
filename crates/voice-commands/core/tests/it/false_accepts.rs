//! Ordinary speech must never start a command.
//!
//! `corpus.txt` holds one everyday sentence on each line, in Russian and in
//! English. Many of them carry a trigger word in a way that is not a request,
//! such as «хватит денег», "the bus stop" or "the weather was nice".

#[cfg(test)]
mod tests {
    use voice_commands::{hear_stop, hear_weather};

    const CORPUS: &str = include_str!("corpus.txt");

    fn lines() -> Vec<&'static str> {
        CORPUS.lines().filter(|l| !l.trim().is_empty()).collect()
    }

    #[test]
    fn no_turn_of_the_corpus_is_a_command() {
        let found: Vec<&str> = lines()
            .into_iter()
            .filter(|l| hear_stop(l) || hear_weather(l).is_some())
            .collect();
        assert!(found.is_empty(), "false accepts: {found:#?}");
    }

    #[test]
    fn no_run_of_turns_is_a_command() {
        // A long turn joins several sentences, as the 25 s rule can make.
        let all = lines();
        let found: Vec<String> = all
            .windows(3)
            .map(|w| w.join(" "))
            .filter(|t| hear_stop(t) || hear_weather(t).is_some())
            .collect();
        assert!(found.is_empty(), "false accepts: {found:#?}");
    }

    #[test]
    fn open_text_stops_only_for_a_phrase_and_fillers() {
        // Only `stop` reacts to the open text, which grows word by word from the
        // start of a turn. «хватит» alone is a stop at that moment, because the
        // engine cannot know what follows. Any other word must keep it from firing.
        const ALLOWED: [&str; 23] = [
            "стоп",
            "остановись",
            "остановите",
            "не",
            "делай",
            "этого",
            "хватит",
            "stop",
            "it",
            "enough",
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
            "всё",
        ];
        let mut found = Vec::new();
        for line in lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            for end in 1..=words.len() {
                let prefix = words.get(..end).unwrap_or_default().join(" ");
                let bare = prefix
                    .split_whitespace()
                    .map(|w| {
                        w.trim_matches(|c: char| !c.is_alphanumeric())
                            .to_lowercase()
                    })
                    .all(|w| ALLOWED.contains(&w.as_str()));
                if hear_stop(&prefix) && !bare {
                    found.push(prefix);
                }
            }
        }
        assert!(found.is_empty(), "false stops: {found:#?}");
    }
}
