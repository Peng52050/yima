use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// 词性。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PartOfSpeech {
    Noun,
    Verb,
    Adjective,
    Adverb,
    Pronoun,
    Preposition,
    Conjunction,
    Numeral,
    Measure,
    Particle,
    Interjection,
    Phrase,
}

impl PartOfSpeech {
    pub fn abbreviation(self) -> &'static str {
        match self {
            Self::Noun => "n.",
            Self::Verb => "v.",
            Self::Adjective => "adj.",
            Self::Adverb => "adv.",
            Self::Pronoun => "pron.",
            Self::Preposition => "prep.",
            Self::Conjunction => "conj.",
            Self::Numeral => "num.",
            Self::Measure => "m.",
            Self::Particle => "part.",
            Self::Interjection => "int.",
            Self::Phrase => "phr.",
        }
    }
}

impl fmt::Display for PartOfSpeech {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.abbreviation())
    }
}

#[derive(Debug, thiserror::Error)]
#[error("unknown part of speech: {0}")]
pub struct UnknownPartOfSpeech(pub String);

impl FromStr for PartOfSpeech {
    type Err = UnknownPartOfSpeech;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().trim_end_matches('.').to_ascii_lowercase().as_str() {
            "n" | "noun" => Ok(Self::Noun),
            "v" | "verb" => Ok(Self::Verb),
            "adj" => Ok(Self::Adjective),
            "adv" => Ok(Self::Adverb),
            "pron" => Ok(Self::Pronoun),
            "prep" => Ok(Self::Preposition),
            "conj" => Ok(Self::Conjunction),
            "num" => Ok(Self::Numeral),
            "m" | "mw" => Ok(Self::Measure),
            "part" => Ok(Self::Particle),
            "int" | "interj" => Ok(Self::Interjection),
            "phr" | "phrase" => Ok(Self::Phrase),
            other => Err(UnknownPartOfSpeech(other.to_owned())),
        }
    }
}
