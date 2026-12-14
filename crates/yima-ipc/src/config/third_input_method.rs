use serde::{Deserialize, Serialize};

/// 连按两次 Shift 的目标输入法。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThirdInputMethod {
    #[default]
    Off,
    Vietnamese,
}

impl ThirdInputMethod {
    pub const ALL: [Self; 2] = [Self::Off, Self::Vietnamese];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Vietnamese => "vietnamese",
        }
    }
}
