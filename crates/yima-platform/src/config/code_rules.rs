//! `[code.<id>]`：用户在设置里改的某套形码方案的按键规则，盖过方案 `scheme.toml` 里写的。
//!
//! 存在配置而不是写回 `scheme.toml`：随包的方案在安装目录里是只读的，用户换码表或重新导入方案时这些改动也不丢。

use serde::{Deserialize, Serialize};
use yima_core::{CodeInputMode, DingRule, EmptyCodeAction};

/// 没写的项为 `None`：纯形码按方案默认，混输规则关闭。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CodeRules {
    /// 满码唯一自动上屏。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_commit: Option<bool>,

    /// 顶字。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<bool>,

    /// 混输时满码唯一自动上屏，未配置时关闭。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mixed_auto_commit: Option<bool>,

    /// 混输时优先形码候选并在满码后顶字续输，未配置时关闭。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mixed_top: Option<bool>,

    /// 候选旁显示形码编码（纯形码与混输均生效，未配置时关闭）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_code: Option<bool>,

    /// 纯形码满码空码后再敲字母自动清空错码重起，未配置时关闭。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clear_on_empty: Option<bool>,

    /// 编码模式与顶功类型：`auto` / `fixed_3` / `fixed_4` / `ding_set` / `ding_sparse` / `no_pattern`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,

    /// 《顶功·集萃》顶功分类（`one_key`/`two_key`/`three_key`/`four_key`/`non_contiguous`/`hybrid`/`prefix_code`/`no_pattern`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ding_category: Option<String>,

    /// 《顶功·集萃》大码集合（`A`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ding_major_keys: Option<String>,

    /// 《顶功·集萃》小码集合（`B`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ding_minor_keys: Option<String>,

    /// 《顶功·集萃》逐位模板（如 `ABBB` / `AUBB` / `AUBU`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ding_pattern: Option<String>,

    /// 满几码唯一自动上屏（`0` 为沿用方案满码长度）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unique_auto_commit_len: Option<usize>,

    /// 无重码提前顶字。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_conflict_top: Option<bool>,

    /// 禁止小码起头。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forbid_minor_start: Option<bool>,

    /// 纯形码空码动作：`keep` / `clear` / `block` / `commit_prev`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty_action: Option<String>,
}

impl CodeRules {
    pub fn input_mode(&self) -> Option<CodeInputMode> {
        self.mode.as_deref().map(CodeInputMode::parse_str)
    }

    pub fn empty_action_value(&self) -> Option<EmptyCodeAction> {
        self.empty_action.as_deref().map(EmptyCodeAction::parse_str)
    }

    pub fn ding_rule(&self) -> DingRule {
        let mut base = DingRule::default();
        if let Some(category) = self.ding_category.as_deref() {
            base.pattern = yima_core::DingCategory::parse_str(category)
                .default_pattern()
                .to_owned();
        }
        self.apply_ding_rule(base)
    }

    /// 只用显式字段覆盖方案；未配置的项沿用方案原规则。
    pub fn apply_ding_rule(&self, base: DingRule) -> DingRule {
        let category = self
            .ding_category
            .as_deref()
            .map(yima_core::DingCategory::parse_str)
            .unwrap_or(base.category);
        let configured = |value: &Option<String>| {
            value
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
        };
        DingRule {
            category,
            major_keys: configured(&self.ding_major_keys).unwrap_or(base.major_keys),
            minor_keys: configured(&self.ding_minor_keys).unwrap_or(base.minor_keys),
            pattern: configured(&self.ding_pattern).unwrap_or(base.pattern),
            unique_auto_commit_len: self
                .unique_auto_commit_len
                .unwrap_or(base.unique_auto_commit_len),
            no_conflict_top: self.no_conflict_top.unwrap_or(base.no_conflict_top),
            forbid_minor_start: self.forbid_minor_start.unwrap_or(base.forbid_minor_start),
        }
        .normalized()
    }
}
