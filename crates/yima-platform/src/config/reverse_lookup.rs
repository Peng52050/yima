use serde::{Deserialize, Serialize};
use yima_core::ReverseSettings;

/// `[reverse_lookup]` 分节：万象式统一多路反查配置（拆字/笔画/形码/拼音反查/Unicode + 双向编码回显）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReverseLookupConfig {
    /// 是否启用多路反查（缺省开）。
    pub enabled: bool,

    /// 部件拆字 / 希腊字母反查前缀（缺省 `"u"`，与问字模式共用）。
    pub chaizi_prefix: String,

    /// 独立笔画反查前缀（缺省 `"ub"`；也兼容 `u` 下直接打 `hspzn`）。
    pub stroke_prefix: String,

    /// 通用形码（如 `AEIOUV` 段）反查前缀（缺省 `"ux"`）。
    pub shape_prefix: String,

    /// 形码主方案下的拼音反查前缀（缺省 `"z"`）。
    pub pinyin_prefix: String,

    /// 指定额外加载的 `user/reverse/<name>.ymrev` 共享反查库列表；为空时自动加载 `user/reverse/` 下全部库。
    pub tables: Vec<String>,

    /// 反查候选中同步回显当前主方案的形码全码 / 辅码（缺省开）。
    pub show_main_code: bool,

    /// 反查候选中同步回显带调拼音（缺省开）。
    pub show_toned_pinyin: bool,
}

impl Default for ReverseLookupConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            chaizi_prefix: "u".to_owned(),
            stroke_prefix: "ub".to_owned(),
            shape_prefix: "ux".to_owned(),
            pinyin_prefix: "z".to_owned(),
            tables: Vec::new(),
            show_main_code: true,
            show_toned_pinyin: true,
        }
    }
}

impl ReverseLookupConfig {
    pub fn to_core_settings(&self) -> ReverseSettings {
        ReverseSettings {
            enabled: self.enabled,
            chaizi_prefix: normalize_prefix(&self.chaizi_prefix, "u"),
            stroke_prefix: normalize_prefix(&self.stroke_prefix, "ub"),
            shape_prefix: normalize_prefix(&self.shape_prefix, "ux"),
            pinyin_prefix: normalize_prefix(&self.pinyin_prefix, "z"),
            show_main_code: self.show_main_code,
            show_toned_pinyin: self.show_toned_pinyin,
        }
    }
}

fn normalize_prefix(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_lookup_defaults_match_core() {
        let cfg = ReverseLookupConfig::default();
        let core = cfg.to_core_settings();
        assert!(core.enabled);
        assert_eq!(core.chaizi_prefix, "u");
        assert_eq!(core.stroke_prefix, "ub");
        assert_eq!(core.shape_prefix, "ux");
        assert_eq!(core.pinyin_prefix, "z");
        assert!(core.show_main_code && core.show_toned_pinyin);
    }
}
