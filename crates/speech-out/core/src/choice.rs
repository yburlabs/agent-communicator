//! Which engine and voice read a text: the rules of the menu «Голос озвучки».
//!
//! The user's choice is a line of text in a file. The rules turn it, the
//! language of the text and the installed system voices into one engine.

use crate::language_base;

/// How good a system voice is. A higher voice sounds better and is bigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quality {
    /// The small voice that macOS ships with.
    Standard,
    /// A voice that the user downloaded, better than the standard one.
    Enhanced,
    /// The best voice that macOS offers.
    Premium,
}

/// A voice of the system, as the system lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemVoice {
    /// The identifier that the system gives, such as `com.apple.voice.compact.ru-RU.Milena`.
    pub id: String,
    /// The name that the user knows, such as `Milena`.
    pub name: String,
    /// The language code, such as `ru`.
    pub language: String,
    /// The quality tag.
    pub quality: Quality,
}

/// What the user chose.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    /// No voice: the app reads nothing aloud. A new install starts here.
    #[default]
    Off,
    /// The best system voice of the language, else Piper.
    Auto,
    /// The system voice with this identifier.
    System(String),
    /// The Piper voices of the app.
    Piper,
    /// A voice of another engine, such as `vosk` and `female_0`. The engine
    /// downloads its files on request, so the voice can be missing.
    Extra {
        /// The engine, such as `vosk`.
        engine: String,
        /// The voice of the engine.
        voice: String,
    },
}

impl Choice {
    /// Read the line of the file. An unknown or empty line means [`Choice::Off`].
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let text = text.trim();
        if text == "auto" {
            Self::Auto
        } else if text == "piper" {
            Self::Piper
        } else if let Some(id) = text.strip_prefix("system:").map(str::trim)
            && !id.is_empty()
        {
            Self::System(id.to_owned())
        } else if let Some((engine, voice)) = text.split_once(':')
            && !engine.is_empty()
            && !voice.trim().is_empty()
            && engine
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        {
            Self::Extra {
                engine: engine.to_owned(),
                voice: voice.trim().to_owned(),
            }
        } else {
            Self::Off
        }
    }

    /// The line to write to the file.
    #[must_use]
    pub fn to_line(&self) -> String {
        match self {
            Self::Off => "off".to_owned(),
            Self::Auto => "auto".to_owned(),
            Self::System(id) => format!("system:{id}"),
            Self::Piper => "piper".to_owned(),
            Self::Extra { engine, voice } => format!("{engine}:{voice}"),
        }
    }
}

/// The language that the app reads in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadLanguage {
    /// The language of the text: a note in English is read in English.
    #[default]
    Auto,
    /// Russian, whatever the language of the text.
    Ru,
    /// English, whatever the language of the text.
    En,
}

impl ReadLanguage {
    const fn code(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Ru => Some("ru"),
            Self::En => Some("en"),
        }
    }

    fn parse(text: &str) -> Self {
        match text.trim() {
            "ru" => Self::Ru,
            "en" => Self::En,
            _ => Self::Auto,
        }
    }

    /// The word in the file.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Ru => "ru",
            Self::En => "en",
        }
    }
}

/// Everything the user chose about the voice: the language and a voice for
/// each language. A language with no entry has [`Choice::Off`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    /// The language to read in.
    pub language: ReadLanguage,
    /// The choice for Russian.
    pub ru: Choice,
    /// The choice for English.
    pub en: Choice,
}

impl Preferences {
    /// Read the file: lines `language: ru`, `ru: piper` and `en: system:<id>`.
    /// A line that does not parse is skipped, so a damaged file gives the defaults.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut prefs = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            match key.trim() {
                "language" => prefs.language = ReadLanguage::parse(value),
                "ru" => prefs.ru = Choice::parse(value),
                "en" => prefs.en = Choice::parse(value),
                _ => {}
            }
        }
        prefs
    }

    /// The text of the file.
    #[must_use]
    pub fn to_text(&self) -> String {
        format!(
            "language: {}\nru: {}\nen: {}\n",
            self.language.word(),
            self.ru.to_line(),
            self.en.to_line()
        )
    }

    /// The choice for `language` (a code such as `ru`). Other languages read
    /// with the best voice, once the user has picked a voice for any language.
    #[must_use]
    pub fn choice_for(&self, language: &str) -> Choice {
        match language_base(language).as_str() {
            "ru" => self.ru.clone(),
            "en" => self.en.clone(),
            _ if self.is_off() => Choice::Off,
            _ => Choice::Auto,
        }
    }

    /// True if the user has picked no voice for any language.
    #[must_use]
    pub fn is_off(&self) -> bool {
        self.ru == Choice::Off && self.en == Choice::Off
    }

    /// The same preferences with a new choice for `language`. Other languages are not kept.
    #[must_use]
    pub fn with_choice(mut self, language: &str, choice: Choice) -> Self {
        match language_base(language).as_str() {
            "ru" => self.ru = choice,
            "en" => self.en = choice,
            _ => {}
        }
        self
    }
}

/// The language that a speech uses, and the engine for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The language code to read in.
    pub language: String,
    /// The engine to read with.
    pub engine: Engine,
}

/// Decide how to read a text whose language is `text_language`. `piper`
/// lists the languages of the Piper voices. Gives `None` if nothing speaks
/// the language.
#[must_use]
pub fn decide(
    prefs: &Preferences,
    text_language: &str,
    voices: &[SystemVoice],
    piper: &[String],
    extras: &[ExtraVoice],
) -> Option<Plan> {
    let language = prefs
        .language
        .code()
        .map_or_else(|| language_base(text_language), str::to_owned);
    let piper_speaks = piper.contains(&language);
    let engine = pick_engine(
        &prefs.choice_for(&language),
        &language,
        voices,
        piper_speaks,
        extras,
    )?;
    Some(Plan { language, engine })
}

/// The engine that reads one text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Engine {
    /// The system voice with this identifier.
    System(String),
    /// The Piper voice of the language.
    Piper,
    /// A voice of another engine.
    Extra {
        /// The engine, such as `vosk`.
        engine: String,
        /// The voice of the engine.
        voice: String,
    },
}

/// A voice of another engine that can read now: its files are on this Mac.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtraVoice {
    /// The engine, such as `vosk`.
    pub engine: String,
    /// The voice of the engine.
    pub voice: String,
    /// The language code that it speaks.
    pub language: String,
}

/// Only the voices of the system that suit the app: the three families that
/// macOS builds for reading. The novelty voices (`Zarvox`, `Bells`) are out.
#[must_use]
pub fn is_reading_voice(id: &str) -> bool {
    id.starts_with("com.apple.voice.") || id.starts_with("com.apple.ttsbundle.")
}

/// The best voice for `language`: the highest quality, then the name.
#[must_use]
pub fn best_system<'a>(voices: &'a [SystemVoice], language: &str) -> Option<&'a SystemVoice> {
    let wanted = language_base(language);
    voices
        .iter()
        .filter(|voice| voice.language == wanted && is_reading_voice(&voice.id))
        .max_by(|a, b| {
            a.quality
                .cmp(&b.quality)
                // The first name in the alphabet wins a tie.
                .then_with(|| b.name.cmp(&a.name))
        })
}

/// Decide the engine for a text in `language`. `piper_speaks` says if a Piper
/// voice speaks it. Gives `None` if no engine speaks the language.
///
/// A chosen system voice that no longer speaks the language, or is gone, gives
/// way to the best one, so that a speech never fails because of the menu.
#[must_use]
pub fn pick_engine(
    choice: &Choice,
    language: &str,
    voices: &[SystemVoice],
    piper_speaks: bool,
    extras: &[ExtraVoice],
) -> Option<Engine> {
    let wanted = language_base(language);
    let chosen = match choice {
        Choice::System(id) => voices
            .iter()
            .find(|voice| voice.id == *id && voice.language == wanted)
            .map(|voice| Engine::System(voice.id.clone())),
        Choice::Extra { engine, voice } => extras
            .iter()
            .find(|extra| {
                extra.engine == *engine && extra.voice == *voice && extra.language == wanted
            })
            .map(|extra| Engine::Extra {
                engine: extra.engine.clone(),
                voice: extra.voice.clone(),
            }),
        // An old file says `piper`: it means the Piper voices that the app downloaded.
        Choice::Piper => extras
            .iter()
            .find(|extra| extra.engine == "piper" && extra.language == wanted)
            .map(|extra| Engine::Extra {
                engine: extra.engine.clone(),
                voice: extra.voice.clone(),
            }),
        Choice::Off | Choice::Auto => None,
    };
    if chosen.is_some() || *choice == Choice::Off {
        return chosen;
    }
    let best = best_system(voices, language).map(|voice| Engine::System(voice.id.clone()));
    let piper = piper_speaks.then_some(Engine::Piper);
    match choice {
        Choice::Piper => piper.or(best),
        Choice::Off => None,
        Choice::Auto | Choice::System(_) | Choice::Extra { .. } => best.or(piper),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_piper_choice_picks_the_downloaded_piper_voice() {
        let piper = vec![ExtraVoice {
            engine: "piper".to_owned(),
            voice: "ru_RU-dmitri-medium".to_owned(),
            language: "ru".to_owned(),
        }];
        assert_eq!(
            pick_engine(&Choice::Piper, "ru", &[], false, &piper),
            Some(Engine::Extra {
                engine: "piper".to_owned(),
                voice: "ru_RU-dmitri-medium".to_owned()
            })
        );
        assert_eq!(pick_engine(&Choice::Piper, "en", &[], false, &piper), None);
    }

    fn voice(id: &str, name: &str, language: &str, quality: Quality) -> SystemVoice {
        SystemVoice {
            id: id.to_owned(),
            name: name.to_owned(),
            language: language.to_owned(),
            quality,
        }
    }

    fn installed() -> Vec<SystemVoice> {
        vec![
            voice(
                "com.apple.voice.compact.ru-RU.Milena",
                "Milena",
                "ru",
                Quality::Standard,
            ),
            voice(
                "com.apple.voice.enhanced.ru-RU.Yuri",
                "Yuri",
                "ru",
                Quality::Enhanced,
            ),
            voice(
                "com.apple.voice.premium.ru-RU.Katya",
                "Katya",
                "ru",
                Quality::Premium,
            ),
            voice(
                "com.apple.voice.compact.en-US.Samantha",
                "Samantha",
                "en",
                Quality::Standard,
            ),
            voice(
                "com.apple.speech.synthesis.voice.Zarvox",
                "Zarvox",
                "en",
                Quality::Standard,
            ),
        ]
    }

    #[test]
    fn the_file_line_round_trips() {
        for choice in [
            Choice::Off,
            Choice::Auto,
            Choice::Piper,
            Choice::System("com.apple.voice.compact.ru-RU.Milena".to_owned()),
        ] {
            assert_eq!(Choice::parse(&choice.to_line()), choice);
        }
        assert_eq!(Choice::parse(""), Choice::Off, "an empty file");
        assert_eq!(Choice::parse("what\n"), Choice::Off, "an unknown line");
        assert_eq!(Choice::parse("system:"), Choice::Off, "no identifier");
        assert_eq!(Choice::parse(" piper \n"), Choice::Piper);
    }

    #[test]
    fn auto_takes_the_best_quality_of_the_language() {
        let voices = installed();
        assert_eq!(
            pick_engine(&Choice::Auto, "ru-RU", &voices, true, &[]),
            Some(Engine::System(
                "com.apple.voice.premium.ru-RU.Katya".to_owned()
            ))
        );
        assert_eq!(
            pick_engine(&Choice::Auto, "en", &voices, true, &[]),
            Some(Engine::System(
                "com.apple.voice.compact.en-US.Samantha".to_owned()
            )),
            "a novelty voice never wins"
        );
    }

    #[test]
    fn auto_falls_back_to_piper_without_a_system_voice() {
        assert_eq!(
            pick_engine(&Choice::Auto, "de", &installed(), true, &[]),
            Some(Engine::Piper)
        );
        assert_eq!(
            pick_engine(&Choice::Auto, "de", &installed(), false, &[]),
            None
        );
        assert_eq!(
            pick_engine(&Choice::Auto, "ru", &[], true, &[]),
            Some(Engine::Piper)
        );
    }

    #[test]
    fn a_chosen_voice_wins_in_its_language() {
        let voices = installed();
        let milena = Choice::System("com.apple.voice.compact.ru-RU.Milena".to_owned());
        assert_eq!(
            pick_engine(&milena, "ru", &voices, true, &[]),
            Some(Engine::System(
                "com.apple.voice.compact.ru-RU.Milena".to_owned()
            ))
        );
        // The choice speaks Russian only: English gets the best English voice.
        assert_eq!(
            pick_engine(&milena, "en", &voices, true, &[]),
            Some(Engine::System(
                "com.apple.voice.compact.en-US.Samantha".to_owned()
            ))
        );
    }

    #[test]
    fn a_removed_voice_gives_way_to_the_best_one() {
        let gone = Choice::System("com.apple.voice.premium.ru-RU.Gone".to_owned());
        assert_eq!(
            pick_engine(&gone, "ru", &installed(), true, &[]),
            Some(Engine::System(
                "com.apple.voice.premium.ru-RU.Katya".to_owned()
            ))
        );
    }

    #[test]
    fn piper_is_kept_when_chosen_and_present() {
        assert_eq!(
            pick_engine(&Choice::Piper, "ru", &installed(), true, &[]),
            Some(Engine::Piper)
        );
        assert_eq!(
            pick_engine(&Choice::Piper, "ru", &installed(), false, &[]),
            Some(Engine::System(
                "com.apple.voice.premium.ru-RU.Katya".to_owned()
            )),
            "no Piper voice for the language"
        );
    }

    #[test]
    fn a_tie_goes_to_the_first_name() {
        let voices = vec![
            voice(
                "com.apple.voice.compact.ru-RU.Zoya",
                "Zoya",
                "ru",
                Quality::Standard,
            ),
            voice(
                "com.apple.voice.compact.ru-RU.Anna",
                "Anna",
                "ru",
                Quality::Standard,
            ),
        ];
        assert_eq!(
            best_system(&voices, "ru").map(|v| v.name.as_str()),
            Some("Anna")
        );
    }

    #[test]
    fn preferences_round_trip_and_a_damaged_file_gives_the_defaults() {
        let prefs = Preferences {
            language: ReadLanguage::Ru,
            ru: Choice::System("com.apple.voice.premium.ru-RU.Katya".to_owned()),
            en: Choice::Piper,
        };
        assert_eq!(Preferences::parse(&prefs.to_text()), prefs);
        assert_eq!(
            Preferences::parse("garbage\nlanguage\n:::"),
            Preferences::default()
        );
        assert_eq!(Preferences::parse("language: de"), Preferences::default());
    }

    #[test]
    fn no_voice_means_no_engine_even_with_system_voices() {
        assert_eq!(
            decide(&Preferences::default(), "ru", &installed(), &[], &[]),
            None
        );
        assert_eq!(
            pick_engine(&Choice::Off, "ru", &installed(), true, &[]),
            None
        );
    }

    #[test]
    fn each_language_has_its_own_choice() {
        let prefs = Preferences::default()
            .with_choice("ru-RU", Choice::Piper)
            .with_choice("de", Choice::Piper);
        assert_eq!(prefs.choice_for("ru"), Choice::Piper);
        assert_eq!(prefs.choice_for("en"), Choice::Off);
        assert_eq!(
            prefs.choice_for("de"),
            Choice::Auto,
            "other languages read with the best voice once a voice is picked"
        );
        assert_eq!(Preferences::default().choice_for("de"), Choice::Off);
    }

    #[test]
    fn auto_language_follows_the_text() {
        let prefs = Preferences::default().with_choice("en", Choice::Piper);
        let plan = decide(
            &prefs,
            "en-US",
            &installed(),
            &["ru".to_owned(), "en".to_owned()],
            &[],
        );
        assert_eq!(
            plan,
            Some(Plan {
                language: "en".to_owned(),
                engine: Engine::Piper
            })
        );
    }

    #[test]
    fn a_forced_language_reads_the_text_in_that_language() {
        let prefs = Preferences {
            language: ReadLanguage::Ru,
            ru: Choice::Auto,
            ..Preferences::default()
        };
        let plan = decide(&prefs, "en", &installed(), &[], &[]);
        assert_eq!(
            plan,
            Some(Plan {
                language: "ru".to_owned(),
                engine: Engine::System("com.apple.voice.premium.ru-RU.Katya".to_owned()),
            })
        );
    }

    #[test]
    fn a_language_nothing_speaks_gives_no_plan() {
        assert_eq!(
            decide(&Preferences::default(), "de", &installed(), &[], &[]),
            None
        );
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;

    fn vosk(voice: &str) -> ExtraVoice {
        ExtraVoice {
            engine: "vosk".to_owned(),
            voice: voice.to_owned(),
            language: "ru".to_owned(),
        }
    }

    #[test]
    fn an_extra_voice_line_round_trips() {
        let choice = Choice::Extra {
            engine: "vosk".to_owned(),
            voice: "female_0".to_owned(),
        };
        assert_eq!(choice.to_line(), "vosk:female_0");
        assert_eq!(Choice::parse("vosk:female_0"), choice);
        assert_eq!(Choice::parse("Vosk X:y"), Choice::Off, "not an engine name");
        assert_eq!(Choice::parse("vosk:"), Choice::Off);
    }

    #[test]
    fn a_chosen_extra_voice_reads_when_its_files_are_there() {
        let choice = Choice::Extra {
            engine: "vosk".to_owned(),
            voice: "female_0".to_owned(),
        };
        assert_eq!(
            pick_engine(&choice, "ru", &[], false, &[vosk("female_0")]),
            Some(Engine::Extra {
                engine: "vosk".to_owned(),
                voice: "female_0".to_owned()
            })
        );
    }

    #[test]
    fn a_chosen_extra_voice_that_is_not_downloaded_gives_way() {
        let choice = Choice::Extra {
            engine: "vosk".to_owned(),
            voice: "female_0".to_owned(),
        };
        assert_eq!(
            pick_engine(&choice, "ru", &[], true, &[]),
            Some(Engine::Piper)
        );
        assert_eq!(pick_engine(&choice, "ru", &[], false, &[]), None);
        assert_eq!(
            pick_engine(&choice, "en", &[], true, &[vosk("female_0")]),
            Some(Engine::Piper),
            "it speaks Russian only"
        );
    }
}
