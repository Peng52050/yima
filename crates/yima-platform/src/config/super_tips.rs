use serde::{Deserialize, Serialize};

use super::key_combo::KeyCombo;

/// `[super_tips]` 分节：超级提示独立展示区、快捷上屏与开关。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SuperTipsConfig {
    /// 是否启用 Super Tips（缺省开）。
    pub enabled: bool,

    /// 存在激活提示时一键将提示内容上屏的按键（缺省 `.`；若与翻页键 `, .` 冲突则需在设置中调整）。
    pub commit_key: String,

    /// 临时开关 Super Tips 的快捷键（缺省 `ctrl+t`，空串禁用）。
    #[serde(with = "super::optional_key_combo")]
    pub toggle_shortcut: Option<KeyCombo>,

    /// Tips 文件名（相对 `user/schemes/`，缺省 `"tips.ymtip"`）。
    pub file: String,
}

impl Default for SuperTipsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            commit_key: ".".to_owned(),
            toggle_shortcut: Some(KeyCombo::TOGGLE_TIPS_DEFAULT),
            file: "tips.ymtip".to_owned(),
        }
    }
}

impl SuperTipsConfig {
    /// 解析有效上屏单键（单个 ASCII 可见非空白字符；空或非法返回 `None`）。
    pub fn commit_key_char(&self) -> Option<char> {
        let mut chars = self.commit_key.trim().chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii_graphic() && !c.is_ascii_alphanumeric() => Some(c),
            _ => None,
        }
    }

    /// 是否与当前翻页键对冲突（常见冲突：`commit_key = "."` 且 `page_keys = ",."`）。
    pub fn conflicts_with_page_keys(&self, page_keys: (char, char)) -> bool {
        self.commit_key_char()
            .is_some_and(|k| k == page_keys.0 || k == page_keys.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn super_tips_defaults_and_conflict_check() {
        let def = SuperTipsConfig::default();
        assert!(def.enabled);
        assert_eq!(def.commit_key_char(), Some('.'));
        assert!(!def.conflicts_with_page_keys(('[', ']')));
        assert!(def.conflicts_with_page_keys((',', '.')));
        assert_eq!(def.toggle_shortcut, Some(KeyCombo::TOGGLE_TIPS_DEFAULT));
    }
}
