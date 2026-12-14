use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// 主语言或学习语言。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Language {
    Chinese,
    English,
    Japanese,
    Spanish,
    Vietnamese,
    German,
}

impl Language {
    /// ISO 639-1 代码，用于配置与数据文件名。
    pub fn code(self) -> &'static str {
        match self {
            Self::Chinese => "zh",
            Self::English => "en",
            Self::Japanese => "ja",
            Self::Spanish => "es",
            Self::Vietnamese => "vi",
            Self::German => "de",
        }
    }
}

/// 学习语言写这个值表示不显示译文（配置 `[general] learning_language`）。
pub const LEARNING_LANGUAGE_OFF: &str = "off";

#[derive(Debug, thiserror::Error)]
#[error("unknown language code: {0}")]
pub struct UnknownLanguage(pub String);

impl FromStr for Language {
    type Err = UnknownLanguage;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "chinese" => Ok(Self::Chinese),
            "en" | "english" => Ok(Self::English),
            "ja" | "jp" | "japanese" => Ok(Self::Japanese),
            "es" | "es-es" | "spanish" => Ok(Self::Spanish),
            "vi" | "vi-vn" | "vietnamese" => Ok(Self::Vietnamese),
            "de" | "german" => Ok(Self::German),
            other => Err(UnknownLanguage(other.to_owned())),
        }
    }
}
