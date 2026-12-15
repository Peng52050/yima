//! 用户明确配置的整段全拼映射，只接受有限长度的字面 ASCII 键串。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

/// 加载时展开的 Rime 纠错表与手填字面规则合计上限。
pub const MAX_EXPANDED_SPELLING_RULES: usize = 1024;
pub(super) const MAX_KEYS: usize = 48;

/// 将一个完整误拼键串提示为指定全拼。规则不是表达式，也不串联。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpellingRule {
    pub from: String,
    pub to: String,
}

/// 验证整张规则表。错误只指出规则序号或限制，不回显用户的内容。
pub fn validate_spelling_rules(rules: &[SpellingRule]) -> Result<(), String> {
    if rules.len() > MAX_EXPANDED_SPELLING_RULES {
        return Err(format!(
            "At most {MAX_EXPANDED_SPELLING_RULES} spelling rules are allowed"
        ));
    }
    let mut sources = HashSet::with_capacity(rules.len());
    for (index, rule) in rules.iter().enumerate() {
        let row = index + 1;
        if [&rule.from, &rule.to].into_iter().any(|keys| {
            !(1..=MAX_KEYS).contains(&keys.len()) || !keys.bytes().all(|b| b.is_ascii_lowercase())
        }) {
            return Err(format!(
                "Rule {row}: both sides must be 1–{MAX_KEYS} lowercase ASCII letters"
            ));
        }
        if rule.from == rule.to {
            return Err(format!("Rule {row}: source and target must differ"));
        }
        if !sources.insert(rule.from.as_str()) {
            return Err(format!("Rule {row}: duplicate source"));
        }
        if super::complete_segmentation(&rule.to).is_none() {
            return Err(format!("Rule {row}: target must be complete full pinyin"));
        }
    }
    for (index, rule) in rules.iter().enumerate() {
        if sources.contains(rule.to.as_str()) {
            return Err(format!("Rule {}: chained rules are not allowed", index + 1));
        }
    }
    Ok(())
}
