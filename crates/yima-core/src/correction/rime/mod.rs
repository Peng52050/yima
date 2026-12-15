//! 在内置全拼音节表上预展开 Rime derive；仅导入可反转的字面纠错。

mod issue;
mod replacement;
mod report;

use std::collections::{BTreeMap, BTreeSet};

use regex::RegexBuilder;

pub use issue::RimeRuleIssue;
pub use report::{RimeDerivations, RimeRuleError, RimeRuleWarning};

use super::rule::{MAX_EXPANDED_SPELLING_RULES, MAX_KEYS, SpellingRule};

const MAX_SOURCE_BYTES: usize = 32 * 1024;
const MAX_LINES: usize = 1024;
const MAX_PATTERNS: usize = 128;
const MAX_PATTERN_BYTES: usize = 384;
const MAX_REPLACEMENT_BYTES: usize = 384;
const MAX_CAPTURE_GROUPS: usize = 32;
const MAX_REGEX_SIZE: usize = 256 * 1024;
const MAX_REGEX_NESTING: u32 = 32;
const MAX_GENERATED: usize = 8192;

type Targets = BTreeMap<&'static str, usize>;

/// 输入切片的第一个元素对应行号 1。只解析 slash 形式的 derive，其他指令不参与映射。
pub fn compile_rime_derivations(lines: &[&str]) -> Result<RimeDerivations, RimeRuleError> {
    compile(lines, false)
}

/// Compile the supported Rime derive rows as single-syllable aliases. Normal
/// syllables retain their spelling; an alias may also have a multi-syllable parse.
pub fn compile_rime_tolerant_derivations(lines: &[&str]) -> Result<RimeDerivations, RimeRuleError> {
    compile(lines, true)
}

fn compile(lines: &[&str], tolerant: bool) -> Result<RimeDerivations, RimeRuleError> {
    let mut pending: BTreeMap<String, Targets> = BTreeMap::new();
    let mut warnings: BTreeMap<(usize, RimeRuleIssue), usize> = BTreeMap::new();
    let mut patterns = 0;
    let mut source_size = 0usize;
    let mut generated = 0;
    for (index, raw) in lines.iter().enumerate() {
        let line = index + 1;
        let error = |kind| RimeRuleError { line, kind };
        source_size = source_size.saturating_add(raw.len() + 1);
        if line > MAX_LINES || source_size > MAX_SOURCE_BYTES {
            return Err(error(RimeRuleIssue::Budget));
        }
        let raw = raw.trim().trim_start_matches('\u{feff}').trim_start();
        if raw.is_empty() || raw.starts_with('#') {
            continue;
        }
        let body = raw
            .strip_prefix('-')
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .unwrap_or(raw)
            .trim_start();
        let quoted = body
            .chars()
            .next()
            .filter(|quote| matches!(quote, '\'' | '"'));
        let body = if let Some(quote) = quoted {
            let inner = &body[1..];
            let Some(close) = closing_quote(inner, quote) else {
                return Err(error(RimeRuleIssue::Malformed));
            };
            if !comment_or_empty(&inner[close + 1..]) {
                return Err(error(RimeRuleIssue::Malformed));
            }
            &inner[..close]
        } else {
            body
        };
        let Some(body) = body.strip_prefix("derive/") else {
            if body.starts_with("derive")
                && !body.as_bytes().get(6).is_some_and(u8::is_ascii_alphabetic)
            {
                return Err(error(RimeRuleIssue::Malformed));
            }
            warn(&mut warnings, line, RimeRuleIssue::Unsupported);
            continue;
        };
        let (pattern, remaining) =
            slash_field(body).ok_or_else(|| error(RimeRuleIssue::Malformed))?;
        // Rime 也接受末尾省略分隔符；此时注释中出现的斜杠不是分隔符。
        let replacement = terminal_template(remaining);
        let template = match slash_field(replacement) {
            Some((template, "")) => template,
            Some(_) => return Err(error(RimeRuleIssue::Malformed)),
            None => replacement,
        };
        if pattern.is_empty() {
            return Err(error(RimeRuleIssue::Malformed));
        }
        if pattern.len() > MAX_PATTERN_BYTES {
            return Err(error(RimeRuleIssue::RegexTooLong));
        }
        if template.len() > MAX_REPLACEMENT_BYTES {
            return Err(error(RimeRuleIssue::InvalidReplacement));
        }
        patterns += 1;
        if patterns > MAX_PATTERNS {
            return Err(error(RimeRuleIssue::Budget));
        }
        // Rust regex 不支持回溯型机制；另外限制语法嵌套和编译后的 NFA/DFA。
        let pattern = pattern.replace("\\/", "/");
        let regex = RegexBuilder::new(&pattern)
            .nest_limit(MAX_REGEX_NESTING)
            .size_limit(MAX_REGEX_SIZE)
            .dfa_size_limit(MAX_REGEX_SIZE)
            .build()
            .map_err(|_| error(RimeRuleIssue::InvalidRegex))?;
        if regex.captures_len() > MAX_CAPTURE_GROUPS {
            return Err(error(RimeRuleIssue::InvalidRegex));
        }
        let pieces = replacement::parse(template, &regex)
            .ok_or_else(|| error(RimeRuleIssue::InvalidReplacement))?;
        let mut matched = false;
        for &syllable in crate::parser::SYLLABLES {
            let Some(alias) = replacement::expand(&regex, &pieces, syllable, MAX_KEYS) else {
                continue;
            };
            matched = true;
            if alias == syllable {
                warn(&mut warnings, line, RimeRuleIssue::NoEffect);
                continue;
            }
            if alias.is_empty()
                || alias.len()
                    > if tolerant {
                        crate::MAX_TOLERANT_ALIAS_LEN
                    } else {
                        MAX_KEYS
                    }
                || !alias.bytes().all(|b| b.is_ascii_lowercase())
            {
                warn(&mut warnings, line, RimeRuleIssue::InvalidOutput);
                continue;
            }
            generated += 1;
            if generated > MAX_GENERATED {
                return Err(error(RimeRuleIssue::Budget));
            }
            // 字典正音→别名是输入形态；引擎的方向相反。任何正拼都不能被逆向覆盖。
            if if tolerant {
                crate::parser::is_syllable(&alias)
            } else {
                crate::parser::is_fully_segmentable(&alias)
            } {
                warn(&mut warnings, line, RimeRuleIssue::AlreadyValid);
                continue;
            }
            pending
                .entry(alias)
                .or_default()
                .entry(syllable)
                .or_insert(line);
        }
        if !matched {
            warn(&mut warnings, line, RimeRuleIssue::NoEffect);
        }
    }

    let mut rules = Vec::new();
    let mut ambiguous = 0;
    for (from, targets) in pending {
        if targets.len() > 1 {
            ambiguous += 1;
            // 同一错拼仅计一次，不对不同目标做任意选择；保留出现位置。
            for line in targets.values().copied().collect::<BTreeSet<_>>() {
                warn(&mut warnings, line, RimeRuleIssue::Ambiguous);
            }
        } else if let Some((&to, &line)) = targets.first_key_value() {
            if rules.len() == MAX_EXPANDED_SPELLING_RULES {
                return Err(RimeRuleError {
                    line,
                    kind: RimeRuleIssue::Budget,
                });
            }
            rules.push(SpellingRule {
                from,
                to: to.to_owned(),
            });
        }
    }
    let skipped = warnings
        .iter()
        .filter(|((_, kind), _)| *kind != RimeRuleIssue::Ambiguous)
        .map(|(_, count)| count)
        .sum();
    let warnings = warnings
        .into_iter()
        .map(|((line, kind), count)| RimeRuleWarning { line, kind, count })
        .collect();
    Ok(RimeDerivations {
        rules,
        ambiguous,
        skipped,
        warnings,
    })
}

fn warn(map: &mut BTreeMap<(usize, RimeRuleIssue), usize>, line: usize, kind: RimeRuleIssue) {
    *map.entry((line, kind)).or_default() += 1;
}

fn comment_or_empty(rest: &str) -> bool {
    let trimmed = rest.trim_start();
    trimmed.is_empty() || (trimmed.len() < rest.len() && trimmed.starts_with('#'))
}

fn terminal_template(rest: &str) -> &str {
    for (i, c) in rest.char_indices() {
        if c == '#' && rest[..i].ends_with(char::is_whitespace) {
            return rest[..i].trim_end();
        }
    }
    rest.trim_end()
}

fn closing_quote(body: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (pos, c) in body.char_indices() {
        if !escaped && c == quote {
            return Some(pos);
        }
        escaped = !escaped && c == '\\';
    }
    None
}

fn slash_field(body: &str) -> Option<(&str, &str)> {
    let mut escaped = false;
    for (pos, b) in body.bytes().enumerate() {
        if !escaped && b == b'/' {
            return Some((&body[..pos], &body[pos + 1..]));
        }
        escaped = !escaped && b == b'\\';
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{RimeRuleIssue, compile_rime_derivations};
    use crate::correction::validate_spelling_rules;

    #[test]
    fn reverses_forward_rime_rules_and_handles_unbraced_capture_suffix() {
        let report = compile_rime_derivations(&[
            "# comment / does not count",
            "    - derive/([zcs])h([aeiu])$/$1$2h/ # 错拼键",
            r#"- 'derive/([zcs])h([aeiu])$/h${1}${2}/' # YAML single quotes"#,
            "- derive/^([jqxy])u/$1v/ # no hard end anchor",
            "- erase/^n$/",
            "- abbrev/^(.).+$/$1/",
            "- xform/^hu$/fu/",
            "- derive/^hu$/fu/",
        ])
        .unwrap();
        for (from, to) in [
            ("zih", "zhi"),
            ("hzi", "zhi"),
            ("cih", "chi"),
            ("hsi", "shi"),
        ] {
            assert!(
                report
                    .rules
                    .iter()
                    .any(|rule| rule.from == from && rule.to == to),
                "{from}"
            );
        }
        assert!(
            report
                .rules
                .iter()
                .all(|rule| rule.from != "fu" && rule.from != "jvan")
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.line == 8 && w.kind == RimeRuleIssue::AlreadyValid)
        );
        assert_eq!(
            report
                .warnings
                .iter()
                .filter(|w| w.kind == RimeRuleIssue::Unsupported)
                .count(),
            3
        );
        validate_spelling_rules(&report.rules).unwrap();
    }

    #[test]
    fn ambiguous_aliases_are_not_arbitrarily_selected_and_identical_derives_dedup() {
        let line = "- derive/([qwrtypsdfghjklzxcbnm])([aeio])ng$/$1ng/";
        let report = compile_rime_derivations(&[
            line,
            "derive/^zhi$/hzih/",
            "derive/^zhi$/hzih/",
            "derive/^chi$/hzih/", // cross-rule conflict
            "derive/^shi$/shhii/",
            "derive/^shi$/shhii/", // same target, not ambiguous
        ])
        .unwrap();
        assert!(report.ambiguous > 2);
        assert!(
            report
                .rules
                .iter()
                .all(|rule| rule.from != "lng" && rule.from != "hzih")
        );
        assert_eq!(
            report
                .rules
                .iter()
                .filter(|rule| rule.from == "shhii")
                .count(),
            1
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.line == 2 && w.kind == RimeRuleIssue::Ambiguous)
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.line == 4 && w.kind == RimeRuleIssue::Ambiguous)
        );
        validate_spelling_rules(&report.rules).unwrap();
    }

    #[test]
    fn unsupported_ops_remain_warnings_but_malformed_derive_is_a_located_error() {
        let error = compile_rime_derivations(&[
            "  algebra:",
            "  - erase/^hm$/ # comment",
            "  - derive/(zhi)/$4/",
        ])
        .unwrap_err();
        assert_eq!(error.line, 3);
        assert_eq!(error.kind, RimeRuleIssue::InvalidReplacement);
        assert_eq!(
            compile_rime_derivations(&["derive/(a)\\1/$1/"])
                .unwrap_err()
                .kind,
            RimeRuleIssue::InvalidRegex
        );
        assert_eq!(
            compile_rime_derivations(&["derive/^zhi$/ZIH/"])
                .unwrap_err()
                .kind,
            RimeRuleIssue::InvalidReplacement
        );
        assert_eq!(
            compile_rime_derivations(&["derive/^zhi$/zih/nope"])
                .unwrap_err()
                .kind,
            RimeRuleIssue::Malformed
        );
        let report = compile_rime_derivations(&["derive/^zhi$//", "derive/^nü$/nv/"]).unwrap();
        assert!(report.rules.is_empty());
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.kind == RimeRuleIssue::InvalidOutput)
        );
    }

    #[test]
    fn optional_closing_slash_accepts_comment_after_replacement() {
        let report = compile_rime_derivations(&[
            "derive/^zhi$/zih  # 用户规则省略末尾斜杠 / 注释不参与",
            "derive/^(?:chi|#)$/cih # 只有 replacement 后才把 # 当注释",
        ])
        .unwrap();
        assert_eq!(report.rules.len(), 2);
        assert!(
            report
                .rules
                .iter()
                .any(|rule| rule.from == "zih" && rule.to == "zhi")
        );
    }

    #[test]
    fn regex_budgets_are_enforced_and_hash_inside_regex_is_not_a_comment() {
        let pattern = "a".repeat(385);
        let too_long = format!("derive/{pattern}/xx/");
        assert_eq!(
            compile_rime_derivations(&[&too_long]).unwrap_err().kind,
            RimeRuleIssue::RegexTooLong
        );
        let report = compile_rime_derivations(&["- derive/^(?:zhi|#)$/zih/ # 外部注释"]).unwrap();
        assert_eq!(report.rules[0].from, "zih");
        let empty_source = vec!["# comment"; 1025];
        assert_eq!(
            compile_rime_derivations(&empty_source).unwrap_err().kind,
            RimeRuleIssue::Budget
        );
    }
}
