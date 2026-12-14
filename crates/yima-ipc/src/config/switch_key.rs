use serde::de::{self, Deserializer, SeqAccess, Visitor};
use serde::ser::{SerializeSeq, Serializer};
use serde::{Deserialize, Serialize};

/// 一个中 / 英切换键。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchKey {
    Shift,
    Control,
    CtrlAltSpace,
}

impl SwitchKey {
    pub const ALL: [Self; 3] = [Self::Shift, Self::Control, Self::CtrlAltSpace];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Shift => "shift",
            Self::Control => "control",
            Self::CtrlAltSpace => "ctrl+alt+space",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Shift => "单击 Shift",
            Self::Control => "单击 Ctrl",
            Self::CtrlAltSpace => "Ctrl + Alt + Space",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "shift" => Some(Self::Shift),
            "control" | "ctrl" => Some(Self::Control),
            "ctrl+alt+space" | "control+alt+space" | "ctrl+space" | "control+space" => {
                Some(Self::CtrlAltSpace)
            }
            _ => None,
        }
    }
}

/// 勾选了哪些中 / 英切换键（`[shortcut] switch_mode`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwitchKeys {
    pub shift: bool,
    pub control: bool,
    pub ctrl_alt_space: bool,
}

impl Default for SwitchKeys {
    fn default() -> Self {
        if cfg!(target_os = "macos") {
            Self::NONE
        } else {
            Self::NONE.with(SwitchKey::Shift, true)
        }
    }
}

impl SwitchKeys {
    pub const NONE: Self = Self {
        shift: false,
        control: false,
        ctrl_alt_space: false,
    };

    pub const fn contains(self, key: SwitchKey) -> bool {
        match key {
            SwitchKey::Shift => self.shift,
            SwitchKey::Control => self.control,
            SwitchKey::CtrlAltSpace => self.ctrl_alt_space,
        }
    }

    pub const fn with(mut self, key: SwitchKey, on: bool) -> Self {
        match key {
            SwitchKey::Shift => self.shift = on,
            SwitchKey::Control => self.control = on,
            SwitchKey::CtrlAltSpace => self.ctrl_alt_space = on,
        }
        self
    }

    pub fn keys(self) -> impl Iterator<Item = SwitchKey> {
        SwitchKey::ALL
            .into_iter()
            .filter(move |key| self.contains(*key))
    }

    pub fn config_values(self) -> Vec<&'static str> {
        self.keys().map(SwitchKey::key).collect()
    }

    pub fn describe(self) -> String {
        let labels: Vec<&str> = self.keys().map(SwitchKey::label).collect();
        if labels.is_empty() {
            "无".to_owned()
        } else {
            labels.join("、")
        }
    }
}

impl Serialize for SwitchKeys {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let values = self.config_values();
        let mut seq = serializer.serialize_seq(Some(values.len()))?;
        for value in values {
            seq.serialize_element(value)?;
        }
        seq.end()
    }
}

impl<'de> Deserialize<'de> for SwitchKeys {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(SwitchKeysVisitor)
    }
}

struct SwitchKeysVisitor;

impl SwitchKeysVisitor {
    fn add<E: de::Error>(keys: SwitchKeys, text: &str) -> Result<SwitchKeys, E> {
        SwitchKey::parse(text)
            .map(|key| keys.with(key, true))
            .ok_or_else(|| E::custom(format!("未知的中英切换键「{text}」")))
    }
}

impl<'de> Visitor<'de> for SwitchKeysVisitor {
    type Value = SwitchKeys;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("切换键列表，如 [\"shift\", \"control\"]")
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<SwitchKeys, E> {
        match text {
            "none" | "off" | "disabled" => Ok(SwitchKeys::NONE),
            _ => Self::add(SwitchKeys::NONE, text),
        }
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<SwitchKeys, A::Error> {
        let mut keys = SwitchKeys::NONE;
        while let Some(text) = seq.next_element::<String>()? {
            keys = Self::add(keys, &text)?;
        }
        Ok(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Wrapper {
        k: SwitchKeys,
    }

    fn parse(value: &str) -> Result<SwitchKeys, toml::de::Error> {
        toml::from_str::<Wrapper>(&format!("k = {value}")).map(|wrapper| wrapper.k)
    }

    #[test]
    fn reads_lists_and_old_single_values() {
        let shift = SwitchKeys::NONE.with(SwitchKey::Shift, true);
        let both = shift.with(SwitchKey::Control, true);
        assert_eq!(parse(r#"["shift", "ctrl"]"#).unwrap(), both);
        assert_eq!(parse("[]").unwrap(), SwitchKeys::NONE);
        assert_eq!(parse(r#""shift""#).unwrap(), shift);
        assert_eq!(parse(r#""none""#).unwrap(), SwitchKeys::NONE);
    }

    #[test]
    fn writes_a_list_in_display_order() {
        let keys = SwitchKeys::NONE
            .with(SwitchKey::CtrlAltSpace, true)
            .with(SwitchKey::Shift, true);
        assert_eq!(keys.config_values(), ["shift", "ctrl+alt+space"]);
        assert_eq!(keys.describe(), "单击 Shift、Ctrl + Alt + Space");
        assert_eq!(SwitchKeys::NONE.describe(), "无");
    }
}
