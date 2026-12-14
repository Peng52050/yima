use serde::{Deserialize, Serialize};

use crate::config::Modifiers;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct KeyModifiers {
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub win: bool,
    #[serde(default)]
    pub caps: bool,
    #[serde(default)]
    pub english_mode: bool,
    #[serde(default)]
    pub vietnamese_mode: bool,
}

impl KeyModifiers {
    pub fn chord(self) -> Self {
        Self {
            caps: false,
            english_mode: false,
            vietnamese_mode: false,
            ..self
        }
    }

    pub fn has_command_key(self) -> bool {
        self.ctrl || self.alt || self.win
    }
}

impl From<Modifiers> for KeyModifiers {
    fn from(modifiers: Modifiers) -> Self {
        Self {
            ctrl: modifiers.control,
            shift: modifiers.shift,
            alt: modifiers.option,
            win: modifiers.command,
            caps: false,
            english_mode: false,
            vietnamese_mode: false,
        }
    }
}
