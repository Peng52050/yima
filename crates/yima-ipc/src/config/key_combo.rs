use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::protocol::{KeyEvent, KeyModifiers};

use super::modifiers::Modifiers;

/// 修饰键 + 一个字母键的组合，配置里写成 `control+option+t`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct KeyCombo {
    pub modifiers: Modifiers,
    pub key: char,
}

impl KeyCombo {
    pub fn virtual_key(self) -> u32 {
        match self.key {
            'a'..='z' | 'A'..='Z' | '0'..='9' => self.key.to_ascii_uppercase() as u32,
            ' ' => 0x20,
            '.' => 0xBE,
            ',' => 0xBC,
            ';' => 0xBA,
            '/' => 0xBF,
            '`' => 0xC0,
            '[' => 0xDB,
            '\\' => 0xDC,
            ']' => 0xDD,
            '\'' => 0xDE,
            '-' => 0xBD,
            '=' => 0xBB,
            other => other.to_ascii_uppercase() as u32,
        }
    }

    pub fn matches(self, event: &KeyEvent) -> bool {
        event.virtual_key == self.virtual_key()
            && event.modifiers.chord() == KeyModifiers::from(self.modifiers)
    }
}

impl KeyCombo {
    pub const TRADITIONAL_DEFAULT: Self = Self {
        modifiers: Modifiers::SHIFT_CONTROL,
        key: 'f',
    };

    #[cfg(not(target_os = "macos"))]
    pub const CLIPBOARD_DEFAULT: Self = Self {
        key: 'v',
        ..Self::TRANSLATE_DEFAULT
    };

    #[cfg(target_os = "macos")]
    pub const CLIPBOARD_DEFAULT: Self = Self {
        modifiers: Modifiers {
            option: false,
            shift: true,
            control: false,
            command: true,
        },
        key: 'v',
    };

    pub const SINGLE_CHARS_DEFAULT: Self = Self {
        modifiers: Modifiers::CONTROL,
        key: 'd',
    };

    pub const NEXT_WORD_DEFAULT: Self = Self {
        modifiers: Modifiers::CONTROL,
        key: 'v',
    };

    pub const SEQUENCE_FORWARD_DEFAULT: Self = Self {
        modifiers: Modifiers::CONTROL,
        key: 'j',
    };
    pub const SEQUENCE_BACKWARD_DEFAULT: Self = Self {
        modifiers: Modifiers::CONTROL,
        key: 'k',
    };
    pub const SEQUENCE_RESET_DEFAULT: Self = Self {
        modifiers: Modifiers::CONTROL,
        key: 'l',
    };
    pub const SEQUENCE_PIN_DEFAULT: Self = Self {
        modifiers: Modifiers::CONTROL,
        key: 'p',
    };

    pub const CHARSET_FILTER_DEFAULT: Self = Self {
        modifiers: Modifiers::CONTROL,
        key: 'g',
    };

    pub const SWITCH_SCHEME_DEFAULT: Self = Self {
        modifiers: Modifiers {
            control: true,
            shift: true,
            option: false,
            command: false,
        },
        key: 'h',
    };

    pub const TOGGLE_STATUS_BAR_DEFAULT: Self = Self {
        modifiers: Modifiers {
            control: true,
            shift: true,
            option: false,
            command: false,
        },
        key: 'l',
    };

    pub const COMMIT_MAKE_WORD_DEFAULT: Self = Self {
        modifiers: Modifiers {
            option: false,
            shift: true,
            control: false,
            command: false,
        },
        key: ' ',
    };

    pub const TOGGLE_TIPS_DEFAULT: Self = Self {
        modifiers: Modifiers::CONTROL,
        key: 't',
    };

    /// 删除不能由普通输入键触发；设置和宿主读取手改文件共用此限制。
    pub fn valid_user_code_deletion(self) -> bool {
        self.key.is_ascii_alphabetic()
            && (self.modifiers.control || self.modifiers.option || self.modifiers.command)
    }

    /// Windows 默认精确删除当前个人形码词。
    pub const DELETE_USER_CODE_WORD_DEFAULT: Self = Self {
        modifiers: Modifiers::SHIFT_CONTROL,
        key: 's',
    };

    /// 顶功 42顶 ↔ 3定 热切换快捷键（默认 `ctrl+shift+d`）。
    pub const TOGGLE_DING_MODE_DEFAULT: Self = Self {
        modifiers: Modifiers {
            control: true,
            shift: true,
            option: false,
            command: false,
        },
        key: 'd',
    };

    pub const PREDICT_DEFAULT: Self = Self {
        key: 'j',
        ..Self::TRANSLATE_DEFAULT
    };

    pub const TRANSLATE_PANEL_DEFAULT: Self = Self {
        key: 'y',
        ..Self::TRANSLATE_DEFAULT
    };

    pub const TRANSLATE_DEFAULT: Self = Self {
        modifiers: Modifiers {
            option: true,
            shift: false,
            control: true,
            command: false,
        },
        key: 't',
    };

    pub fn is_supported_key(key: char) -> bool {
        key.is_ascii_alphanumeric()
            || matches!(
                key,
                ' ' | '.' | ',' | ';' | '/' | '`' | '[' | '\\' | ']' | '\'' | '-' | '='
            )
    }

    pub fn key_string(&self) -> String {
        if self.key == ' ' {
            format!("{}+space", self.modifiers.key())
        } else {
            format!("{}+{}", self.modifiers.key(), self.key)
        }
    }

    pub fn label(&self) -> String {
        if self.key == ' ' {
            format!("{}Space", self.modifiers.label())
        } else {
            format!(
                "{}{}",
                self.modifiers.label(),
                self.key.to_ascii_uppercase()
            )
        }
    }
}

impl Default for KeyCombo {
    fn default() -> Self {
        Self::TRANSLATE_DEFAULT
    }
}

impl FromStr for KeyCombo {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (modifiers, key) = text
            .trim()
            .rsplit_once('+')
            .ok_or_else(|| format!("expected modifiers+key, got {text:?}"))?;
        let trimmed_key = key.trim();
        let key = if trimmed_key.eq_ignore_ascii_case("space") {
            ' '
        } else {
            let mut chars = trimmed_key.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else {
                return Err(format!("key must be a single character: {key:?}"));
            };
            if !Self::is_supported_key(ch) {
                return Err(format!("unsupported key in KeyCombo: {ch:?}"));
            }
            ch.to_ascii_lowercase()
        };
        Ok(Self {
            modifiers: modifiers.parse()?,
            key,
        })
    }
}

impl TryFrom<String> for KeyCombo {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<KeyCombo> for String {
    fn from(combo: KeyCombo) -> Self {
        combo.key_string()
    }
}

impl fmt::Display for KeyCombo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.key_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_labels() {
        let combo: KeyCombo = "control+option+t".parse().unwrap();
        assert_eq!(combo, KeyCombo::TRANSLATE_DEFAULT);
        assert_eq!(combo.label(), "⌃⌥T");
        assert_eq!(combo.key_string(), "control+option+t");
        assert!("t".parse::<KeyCombo>().is_err());
        assert!("option+tt".parse::<KeyCombo>().is_err());
        assert!("option+?".parse::<KeyCombo>().is_err());
        let slash: KeyCombo = "ctrl+[".parse().unwrap();
        assert_eq!(slash.virtual_key(), 0xDB);
        assert_eq!("option+-".parse::<KeyCombo>().unwrap().virtual_key(), 0xBD);
    }

    #[test]
    fn virtual_key_and_matches_work() {
        let combo: KeyCombo = "ctrl+.".parse().unwrap();
        assert_eq!(combo.virtual_key(), 0xBE);
        let matching = KeyEvent::new(
            0xBE,
            None,
            KeyModifiers {
                ctrl: true,
                caps: true,
                english_mode: true,
                ..KeyModifiers::default()
            },
        );
        assert!(combo.matches(&matching));
        let delete_key = KeyEvent::new(
            0x2E,
            None,
            KeyModifiers {
                ctrl: true,
                ..KeyModifiers::default()
            },
        );
        assert!(!combo.matches(&delete_key));
    }
}
