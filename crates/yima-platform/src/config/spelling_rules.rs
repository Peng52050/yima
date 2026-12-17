//! 用户自定义的全拼拼写纠错规则。坏规则只停用自定义层，不影响配置的其余设置。

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use yima_core::{
    DEFAULT_RIME_SUPER_ABBREV_RULES, SpellingRule, SuperAbbrevProfile, compile_rime_derivations,
    compile_rime_super_abbrev, compile_rime_tolerant_derivations, validate_spelling_rules,
    validate_tolerant_spelling_rules,
};

/// 限制编辑框与手改配置的输入大小，避免在热加载时反复处理超大文本。
pub const MAX_SPELLING_RULE_BYTES: usize = 16 * 1024;
const MAX_RULES: usize = 128;
const MAX_KEY_BYTES: usize = 48;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpellingRulesConfig {
    /// 默认关闭；关闭时保留规则内容。
    pub enabled: bool,

    /// 一行一条：`错拼 = 正确全拼`。
    pub rules: String,
}

/// Rime 超级简拼规则集（`erase/` + `abbrev/`），缺省内置标准 8 条规则。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SuperAbbrevRulesConfig {
    pub enabled: bool,
    pub rules: String,
}

impl Default for SuperAbbrevRulesConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            rules: DEFAULT_RIME_SUPER_ABBREV_RULES.to_owned(),
        }
    }
}

impl fmt::Debug for SuperAbbrevRulesConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SuperAbbrevRulesConfig")
            .field("enabled", &self.enabled)
            .field("has_rules", &!self.rules.is_empty())
            .finish()
    }
}

impl SuperAbbrevRulesConfig {
    pub fn effective_profile(&self) -> SuperAbbrevProfile {
        if !self.enabled {
            return SuperAbbrevProfile::default();
        }
        let lines: Vec<&str> = self.rules.lines().collect();
        compile_rime_super_abbrev(&lines).unwrap_or_default()
    }
}

impl fmt::Debug for SpellingRulesConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SpellingRulesConfig")
            .field("enabled", &self.enabled)
            .field("has_rules", &!self.rules.is_empty())
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellingInputError {
    TooLong,
    TooMany,
    Format(usize),
    Same(usize),
    Duplicate(usize),
    Target(usize),
    Chain(usize),
    TargetOrChain,
    Rime(usize),
}

/// 导入后的计数，不含原始输入或个人规则文本。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpellingRulesSummary {
    pub literal: usize,
    pub derived: usize,
    pub skipped: usize,
    pub ambiguous: usize,
}

impl SpellingRulesConfig {
    /// 设置页和宿主均用这一个入口，不在错误中回显用户的字段内容。
    pub fn parse(source: &str) -> Result<Vec<SpellingRule>, SpellingInputError> {
        Self::analyze(source).map(|(rules, _)| rules)
    }

    pub fn analyze(
        source: &str,
    ) -> Result<(Vec<SpellingRule>, SpellingRulesSummary), SpellingInputError> {
        Self::analyze_kind(source, false)
    }

    pub fn analyze_tolerant(
        source: &str,
    ) -> Result<(Vec<SpellingRule>, SpellingRulesSummary), SpellingInputError> {
        Self::analyze_kind(source, true)
    }

    fn analyze_kind(
        source: &str,
        tolerant: bool,
    ) -> Result<(Vec<SpellingRule>, SpellingRulesSummary), SpellingInputError> {
        let heading = if tolerant {
            tolerant_heading
        } else {
            correction_heading
        };
        let validate = if tolerant {
            validate_tolerant_spelling_rules
        } else {
            validate_spelling_rules
        };
        let compile = if tolerant {
            compile_rime_tolerant_derivations
        } else {
            compile_rime_derivations
        };
        if source.len() > MAX_SPELLING_RULE_BYTES {
            return Err(SpellingInputError::TooLong);
        }
        let mut rules = Vec::new();
        let mut line_numbers = Vec::new();
        let mut seen = HashSet::new();
        let has_marked_section = source.lines().any(heading);
        let mut in_correction = !has_marked_section;
        let mut rime_rows = Vec::new();
        let mut outside = 0;
        for (index, original) in source.lines().enumerate() {
            let number = index + 1;
            let line = original.trim().trim_start_matches('\u{feff}').trim_start();
            if line.starts_with('#') && line.contains("=====") {
                in_correction = heading(line) || !has_marked_section;
            }
            rime_rows.push("");
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(directive) = rime_directive(line) {
                if in_correction {
                    rime_rows[index] = directive;
                } else {
                    outside += 1;
                }
                continue;
            }
            // 允许粘贴带 speller/algebra 外壳的文档，但不是通用 YAML 导入器。
            if matches!(
                line,
                "speller:" | "algebra:" | "patch:" | "speller/algebra:"
            ) {
                continue;
            }
            let Some((from, to)) = line.split_once('=') else {
                return Err(SpellingInputError::Format(number));
            };
            let (from, to) = (from.trim(), to.trim());
            if !spelling_text_valid(from) || !spelling_text_valid(to) {
                return Err(SpellingInputError::Format(number));
            }
            if from == to {
                return Err(SpellingInputError::Same(number));
            }
            if !seen.insert(from) {
                return Err(SpellingInputError::Duplicate(number));
            }
            if rules.len() == MAX_RULES {
                return Err(SpellingInputError::TooMany);
            }
            line_numbers.push(number);
            rules.push(SpellingRule {
                from: from.to_owned(),
                to: to.to_owned(),
            });
        }
        if validate(&rules).is_err() {
            for (rule, line) in rules.iter().zip(line_numbers) {
                if validate(std::slice::from_ref(rule)).is_err() {
                    return Err(SpellingInputError::Target(line));
                }
                if seen.contains(rule.to.as_str()) {
                    return Err(SpellingInputError::Chain(line));
                }
            }
            return Err(SpellingInputError::TargetOrChain);
        }
        let literal = rules.len();
        let mut summary = SpellingRulesSummary {
            literal,
            skipped: outside,
            ..Default::default()
        };
        if rime_rows.iter().any(|line| !line.is_empty()) {
            let inferred =
                compile(&rime_rows).map_err(|error| SpellingInputError::Rime(error.line))?;
            let mut aliases = inferred.rules;
            // 显式写的字面规则优先；派生规则不得引入链式改写。
            let expanded_count = aliases.len();
            let wanted: HashSet<_> = rules.iter().map(|rule| rule.to.as_str()).collect();
            aliases.retain(|rule| {
                !seen.contains(rule.from.as_str())
                    && !seen.contains(rule.to.as_str())
                    && !wanted.contains(rule.from.as_str())
            });
            summary.derived = aliases.len();
            summary.ambiguous = inferred.ambiguous;
            summary.skipped += inferred.skipped + expanded_count - aliases.len();
            rules.extend(aliases);
            if validate(&rules).is_err() {
                return Err(SpellingInputError::TargetOrChain);
            }
        }
        Ok((rules, summary))
    }

    pub fn effective_tolerant(&self) -> Vec<SpellingRule> {
        if self.enabled {
            Self::analyze_tolerant(&self.rules)
                .map(|(rules, _)| rules)
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    }

    /// 未开启或手改文件留下了坏规则时，使用空表，保留内置纠错能力。
    pub fn effective(&self) -> Vec<SpellingRule> {
        if !self.enabled {
            return Vec::new();
        }
        Self::parse(&self.rules).unwrap_or_default()
    }
}

fn tolerant_heading(line: &str) -> bool {
    let line = line.trim();
    line.starts_with('#')
        && line.contains("=====")
        && (line.contains("容错拼写") || line.contains("容錯拼寫"))
}

fn correction_heading(line: &str) -> bool {
    let line = line.trim();
    line.starts_with('#')
        && line.contains("=====")
        && (line.contains("自动纠错") || line.contains("自動糾錯") || line.contains("自動糾正"))
}

fn rime_directive(line: &str) -> Option<&str> {
    let directive = line.strip_prefix('-').map(str::trim_start).unwrap_or(line);
    let unquoted = directive.trim_start_matches(['\'', '"']);
    let name: String = unquoted
        .chars()
        .take_while(|ch| ch.is_ascii_alphabetic())
        .collect();
    if matches!(
        name.as_str(),
        "derive" | "abbrev" | "erase" | "xform" | "xlit" | "fuzz"
    ) && unquoted
        .as_bytes()
        .get(name.len())
        .is_some_and(|c| !c.is_ascii_whitespace())
    {
        Some(directive)
    } else {
        None
    }
}

fn spelling_text_valid(text: &str) -> bool {
    (1..=MAX_KEY_BYTES).contains(&text.len()) && text.bytes().all(|key| key.is_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_rime_algebra_and_filters_to_the_marked_correction_section() {
        let source = r#"
speller:
  algebra:
    # ===== 超级简拼 =====
    - abbrev/^(zh).+$/$1/
    # ===== 自动纠错 =====
    - 'derive/([zcs])h([aeiu])$/$1$2h/' # canonical to typo
    # ===== 容错拼写 =====
    - derive/^gun$/guen/
        "#;
        let (rules, summary) = SpellingRulesConfig::analyze(source).unwrap();
        assert!(
            rules
                .iter()
                .any(|rule| rule.from == "zih" && rule.to == "zhi")
        );
        assert!(!rules.iter().any(|rule| rule.from == "guen"));
        assert!(summary.skipped >= 2);
        assert!(summary.derived > 0);
    }

    #[test]
    fn tolerant_import_ignores_other_sections_collisions_and_standard_syllables() {
        let source = r#"
patch:
  speller/algebra:
    # ===== 自动纠错 =====
    - derive/^zhi$/zih/
    # ===== 容錯拼寫 =====
    - derive/^dang$/dagn/
    - derive/^dan$/dense/
    - derive/^dai$/dense/
    - derive/^dang$/dan/
    - xform/^dang$/dag/
    gzzz = gun
"#;
        let (rules, summary) = SpellingRulesConfig::analyze_tolerant(source).unwrap();
        assert_eq!(
            rules
                .iter()
                .map(|r| (r.from.as_str(), r.to.as_str()))
                .collect::<Vec<_>>(),
            [("gzzz", "gun"), ("dagn", "dang")]
        );
        assert_eq!(summary.literal, 1);
        assert_eq!(summary.derived, 1);
        assert_eq!(summary.ambiguous, 1);
        assert!(summary.skipped >= 3);
        assert_eq!(
            SpellingRulesConfig::analyze_tolerant("xzz = nihao"),
            Err(SpellingInputError::Target(1)),
        );
        assert_eq!(
            SpellingRulesConfig::analyze_tolerant("qu = ni"),
            Err(SpellingInputError::Target(1)),
        );
    }

    #[test]
    fn badly_formed_rime_reports_physical_line() {
        assert_eq!(
            SpellingRulesConfig::parse("# 注释\n- derive/(broken/$1/"),
            Err(SpellingInputError::Rime(2))
        );
    }

    #[test]
    fn opt_in_and_invalid_rules_are_fail_closed() {
        let mut config = SpellingRulesConfig {
            rules: "# 只在本机保存\n nihooma = nihaoma\r\n\n".into(),
            ..SpellingRulesConfig::default()
        };
        assert!(config.effective().is_empty());
        config.enabled = true;
        let rules = config.effective();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].from, "nihooma");
        assert_eq!(rules[0].to, "nihaoma");
        assert!(!format!("{config:?}").contains("nihooma"));
        config.rules.push_str("wrong");
        assert!(config.effective().is_empty());
    }

    #[test]
    fn rules_round_trip_as_text_in_the_desktop_config() {
        let mut config: super::super::Config = toml::from_str("[general]\n").unwrap();
        assert!(!config.spelling_rules.enabled);
        config.spelling_rules = SpellingRulesConfig {
            enabled: true,
            rules: "# 本机规则\nnihooma = nihaoma\n".into(),
        };
        let restored: super::super::Config =
            toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        assert_eq!(restored.spelling_rules, config.spelling_rules);
        assert_eq!(restored.spelling_rules.effective().len(), 1);
    }

    #[test]
    fn diagnoses_invalid_targets_and_chains_on_physical_lines() {
        assert_eq!(
            SpellingRulesConfig::parse("# 注释\nnihooma = qzx"),
            Err(SpellingInputError::Target(2))
        );
        assert_eq!(
            SpellingRulesConfig::parse("# 注释\nnihooma = nihaoma\nnihaoma = nihao"),
            Err(SpellingInputError::Chain(2))
        );
        assert_eq!(
            SpellingRulesConfig::parse(&" ".repeat(MAX_SPELLING_RULE_BYTES + 1)),
            Err(SpellingInputError::TooLong)
        );
    }

    #[test]
    fn rejects_duplicate_sources_and_reports_line_without_rule_text() {
        assert_eq!(
            SpellingRulesConfig::parse("nihooma = nihaoma\n# 注释\nnihooma = nihao"),
            Err(SpellingInputError::Duplicate(3))
        );
        assert_eq!(
            SpellingRulesConfig::parse("NIHOOMA = nihaoma"),
            Err(SpellingInputError::Format(1))
        );
        assert_eq!(
            SpellingRulesConfig::parse("nihaoma = nihaoma"),
            Err(SpellingInputError::Same(1))
        );
    }
}
