use serde::{Deserialize, Serialize};
use yima_core::CandidateOrigin;

/// 内置 21 个来源标记快捷符号（设置页快捷选择器）。
pub const BUILTIN_MARKER_SYMBOLS: &[&str] = &[
    "⋆", "💎", "✵", "〠", "❇", "✦", "✧", "💦", "🌟", "🚨", "🔥", "❤️", "🍓", "⁺", "∞", "☯",
    "☁", "💫", "💥", "☄️", "📌",
];

/// 浮点比例因子包装（保留 `Eq` 便于整份 `Config` 比较）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MarkerFactor(pub f32);

impl PartialEq for MarkerFactor {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for MarkerFactor {}

fn default_marker_scale() -> MarkerFactor {
    MarkerFactor(0.65)
}

fn default_marker_opacity() -> MarkerFactor {
    MarkerFactor(0.75)
}

fn default_shortcode_marker() -> String {
    "📌".to_owned()
}

fn default_system_word_marker() -> String {
    "∞".to_owned()
}

fn default_ai_word_marker() -> String {
    "☁".to_owned()
}

/// `[super_comment]` 分节：万象风格候选来源标记、动态学习注释与个人词排序。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SuperCommentConfig {
    /// 是否显示来源标记（缺省开）。
    pub enabled: bool,

    /// 标记显示位置：`"suffix"`（词尾，缺省）/ `"prefix"`（词前）/ `"comment"`（注记区）/ `"superscript"`（上标）/ `"subscript"`（下标）。
    pub marker_position: String,

    /// 来源标记字号缩放比例（0.40–1.00，默认 0.65，减少对候选字的视觉干扰）。
    #[serde(default = "default_marker_scale")]
    pub marker_scale: MarkerFactor,

    /// 来源标记不透明度（0.20–1.00，默认 0.75）。
    #[serde(default = "default_marker_opacity")]
    pub marker_opacity: MarkerFactor,

    /// 个人词优先级：`"top"`（置前，缺省）/ `"boost"`（仅加权，交由学习分）/ `"normal"`（不特别提升）。
    pub user_word_priority: String,

    /// 简码标记（默认 `"📌"`，空串不显示）。
    #[serde(default = "default_shortcode_marker")]
    pub shortcode_marker: String,

    /// 用户造词标记（默认 `"★"`，空串不显示）。
    pub user_phrase_marker: String,

    /// 个人扩展词典标记（默认 `"◈"`，空串不显示）。
    pub user_dict_marker: String,

    /// 系统造词标记（默认 `"∞"`，空串不显示）。
    #[serde(default = "default_system_word_marker")]
    pub system_word_marker: String,

    /// AI 造词/云端生成标记（默认 `"☁"`，空串不显示）。
    #[serde(default = "default_ai_word_marker")]
    pub ai_word_marker: String,

    /// 自定义短语标记（默认 `""` 隐藏）。
    pub custom_phrase_marker: String,

    /// 整句生成标记（默认 `""` 隐藏）。
    pub sentence_marker: String,

    /// T5.2 动态学习注释维度开关：按需显示带调拼音、辅码提示与拆字结构。
    #[serde(default)]
    pub show_tone_pinyin: bool,
    #[serde(default)]
    pub show_aux_hint: bool,
    #[serde(default)]
    pub show_chaizi: bool,
}

impl Default for SuperCommentConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            marker_position: "suffix".to_owned(),
            marker_scale: default_marker_scale(),
            marker_opacity: default_marker_opacity(),
            user_word_priority: "top".to_owned(),
            shortcode_marker: default_shortcode_marker(),
            user_phrase_marker: "★".to_owned(),
            user_dict_marker: "◈".to_owned(),
            system_word_marker: default_system_word_marker(),
            ai_word_marker: default_ai_word_marker(),
            custom_phrase_marker: String::new(),
            sentence_marker: String::new(),
            show_tone_pinyin: false,
            show_aux_hint: false,
            show_chaizi: false,
        }
    }
}

impl SuperCommentConfig {
    /// 规范化后的标记显示位置（`"suffix"` / `"prefix"` / `"comment"` / `"superscript"` / `"subscript"`）。
    pub fn normalized_position(&self) -> &'static str {
        match self.marker_position.trim().to_ascii_lowercase().as_str() {
            "prefix" => "prefix",
            "comment" => "comment",
            "superscript" | "sup" => "superscript",
            "subscript" | "sub" => "subscript",
            _ => "suffix",
        }
    }

    pub fn clamped_scale(&self) -> f32 {
        let v = self.marker_scale.0;
        if v.is_finite() {
            v.clamp(0.4, 1.0)
        } else {
            0.65
        }
    }

    pub fn clamped_opacity(&self) -> f32 {
        let v = self.marker_opacity.0;
        if v.is_finite() {
            v.clamp(0.2, 1.0)
        } else {
            0.75
        }
    }

    /// 是否将个人词（用户造词、个人词典）稳定排在系统词前面（默认开 `"top"`）。
    pub fn priority_top(&self) -> bool {
        matches!(
            self.user_word_priority.trim().to_ascii_lowercase().as_str(),
            "" | "top"
        )
    }

    /// 根据候选来源返回应显示的标记文本；总开关关闭或对应标记为空串时返回空串。
    pub fn marker_for(&self, origin: CandidateOrigin) -> &str {
        if !self.enabled {
            return "";
        }
        let raw = match origin {
            CandidateOrigin::ShortCode => self.shortcode_marker.as_str(),
            CandidateOrigin::UserPhrase => self.user_phrase_marker.as_str(),
            CandidateOrigin::UserDict => self.user_dict_marker.as_str(),
            CandidateOrigin::SystemWord => {
                if !self.system_word_marker.trim().is_empty() {
                    self.system_word_marker.as_str()
                } else {
                    self.sentence_marker.as_str()
                }
            }
            CandidateOrigin::AiWord => self.ai_word_marker.as_str(),
            CandidateOrigin::CustomPhrase => self.custom_phrase_marker.as_str(),
            CandidateOrigin::Sentence => self.sentence_marker.as_str(),
            CandidateOrigin::System => "",
        };
        raw.trim()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_new_markers_positions_roundtrip() {
        let def = SuperCommentConfig::default();
        assert!(def.enabled);
        assert_eq!(def.normalized_position(), "suffix");
        assert!(def.priority_top());
        assert_eq!(def.marker_for(CandidateOrigin::ShortCode), "📌");
        assert_eq!(def.marker_for(CandidateOrigin::UserPhrase), "★");
        assert_eq!(def.marker_for(CandidateOrigin::UserDict), "◈");
        assert_eq!(def.marker_for(CandidateOrigin::SystemWord), "∞");
        assert_eq!(def.marker_for(CandidateOrigin::AiWord), "☁");
        assert_eq!(def.marker_for(CandidateOrigin::CustomPhrase), "");
        assert_eq!(BUILTIN_MARKER_SYMBOLS.len(), 21);

        let custom: SuperCommentConfig = toml::from_str(
            r#"
enabled = true
marker_position = "superscript"
marker_scale = 0.6
marker_opacity = 0.7
user_word_priority = "normal"
user_phrase_marker = "[造]"
user_dict_marker = ""
custom_phrase_marker = "◇"
"#,
        )
        .unwrap();
        assert_eq!(custom.normalized_position(), "superscript");
        assert!((custom.clamped_scale() - 0.6).abs() < 1e-5);
        assert!((custom.clamped_opacity() - 0.7).abs() < 1e-5);
        assert!(!custom.priority_top());
        assert_eq!(custom.marker_for(CandidateOrigin::UserPhrase), "[造]");
        assert_eq!(custom.marker_for(CandidateOrigin::UserDict), "");
        assert_eq!(custom.marker_for(CandidateOrigin::CustomPhrase), "◇");
    }
}
