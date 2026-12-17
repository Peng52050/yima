//! 形码设置中的只读编码示意，不加载模型或模拟对应用上屏。

use bamboo_slip::taffy::NodeId;
use bamboo_slip::{RenderError, SettingRow, TextField, Ui, paragraph};
use yima_core::{CodeInputMode, DingRule};
use yima_platform::code_schemes::CodeSchemeEntry;

use crate::i18n::{tr, tr_args};
use crate::message::Message;
use crate::view::Page;
use crate::view::parts::branch::{branch, nested};

pub(super) fn rows(
    ui: &mut Ui<Message>,
    page: &Page,
    entry: Option<&CodeSchemeEntry>,
) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let head = SettingRow::new(tr("ding_preview.title"))
        .info(tr("ding_preview.info"))
        .build(ui, theme)?;
    let preview = branch(ui, page, "ding-preview", head, |ui| {
        let mut rows = Vec::new();
        if let Some(entry) = entry {
            if !entry.table.is_file() {
                rows.push(paragraph(ui, theme, tr("ding_preview.missing"), None)?);
            }
            match entry.input_mode {
                CodeInputMode::DingNoPattern => {
                    rows.push(paragraph(ui, theme, tr("ding_preview.no_pattern"), None)?);
                }
                CodeInputMode::DingSet
                    if entry.ding_rule.category == yima_core::DingCategory::NoPattern =>
                {
                    rows.push(paragraph(ui, theme, tr("ding_preview.no_pattern"), None)?);
                }
                CodeInputMode::DingSet
                    if entry.ding_42
                        && matches!(entry.id.as_str(), "yima_easy" | "yima_yi")
                        && entry.ding_rule.category == yima_core::DingCategory::Hybrid
                        && entry.ding_rule.normalized().pattern == "AUBB" =>
                {
                    rows.push(paragraph(ui, theme, tr("ding_preview.active_42"), None)?);
                }
                CodeInputMode::DingSet => {
                    let rule = entry.ding_rule.normalized();
                    let active = tr_args(
                        "ding_preview.active",
                        &[
                            ("a", &rule.major_keys),
                            ("b", &rule.minor_keys),
                            ("pattern", &rule.pattern),
                        ],
                    );
                    rows.push(paragraph(ui, theme, &active, None)?);
                    if let Some(trace) = template_example(&rule) {
                        rows.push(paragraph(ui, theme, &trace, None)?);
                    }
                }
                CodeInputMode::Fixed3 => {
                    rows.push(paragraph(ui, theme, tr("ding_preview.fixed3"), None)?);
                }
                _ => {}
            }
        } else {
            rows.push(paragraph(ui, theme, tr("ding_preview.missing"), None)?);
        }
        let selected = page.settings.config.general.code();
        if let Some(id) = selected.as_deref()
            && entry.is_none_or(|entry| {
                entry.bundled
                    && yima_platform::code_schemes::SingleTable::Primary
                        .override_path(entry)
                        .is_none()
                    && yima_platform::code_schemes::SingleTable::Fixed3
                        .override_path(entry)
                        .is_none()
            })
            && let Some((index, example_hint, example_keys)) = match id {
                "yima" => Some((0, "ding_preview.v20", "wjiii · hkouuu")),
                "yima_easy" => Some((1, "ding_preview.easy", "nsjd")),
                "yima_yi" => Some((2, "ding_preview.grand", "kdva")),
                _ => None,
            }
        {
            rows.push(paragraph(ui, theme, tr(example_hint), None)?);
            let field = &page.settings.aux_preview.ding[index];
            rows.push(
                TextField::new(field)
                    .raw_keys()
                    .placeholder(example_keys)
                    .stretch()
                    .build(
                        ui,
                        theme,
                        ("ding-example-keys", index),
                        move |edit| Message::EditDingPreview(index, edit),
                        None,
                        Some(Message::ResetDingPreview(index)),
                    )?,
            );
            if !field.text().is_empty() {
                let progress = reference_progress(id, field.text());
                let text = progress.unwrap_or_else(|| tr("ding_preview.reference_only").to_owned());
                rows.push(paragraph(ui, theme, &text, Some(theme.colors.text))?);
            }
        }
        for key in [
            "ding_preview.first",
            "ding_preview.second",
            "ding_preview.third",
            "ding_preview.fourth",
            "ding_preview.two_four",
            "ding_preview.four_two",
            "ding_preview.mixed",
            "ding_preview.prefix",
            "ding_preview.sparse",
        ] {
            rows.push(paragraph(ui, theme, tr(key), None)?);
        }
        Ok(rows)
    })?;
    Ok(vec![nested(ui, page, vec![preview])?])
}

/// 只回放报告中的公开示意，不导入或声明已验证发布码表。
fn reference_progress(scheme: &str, typed: &str) -> Option<String> {
    let steps: &[(&str, &str)] = match scheme {
        "yima" if "wjiiidk".starts_with(typed) => &[
            ("w", "—"),
            ("wj", "时"),
            ("wji", "显"),
            ("wjii", "申"),
            ("wjiii", "丫"),
            ("wjiiid", "丫 ｜ d"),
            ("wjiiidk", "丫 ｜ dk → 的"),
        ],
        "yima" if "hkouuu".starts_with(typed) => &[
            ("h", "—"),
            ("hk", "—"),
            ("hko", "脱"),
            ("hkou", "祝"),
            ("hkouu", "竞"),
            ("hkouuu", "悦"),
        ],
        "yima_easy" if "nsjd".starts_with(typed) => &[
            ("n", "—"),
            ("ns", "和"),
            ("nsj", "种"),
            ("nsjd", "和 ｜ jd → 他"),
        ],
        "yima_yi" if "kdva".starts_with(typed) => {
            &[("k", "—"), ("kd", "大"), ("kdv", "筲"), ("kdva", "")]
        }
        _ => return None,
    };
    let displayed: Vec<_> = steps
        .iter()
        .take_while(|(keys, _)| typed.starts_with(keys))
        .map(|(keys, values)| {
            let values = if *keys == "kdva" {
                tr("ding_preview.grand_result")
            } else {
                values
            };
            format!("{keys} → {values}")
        })
        .collect();
    (!displayed.is_empty()).then(|| displayed.join("；"))
}

fn template_example(rule: &DingRule) -> Option<String> {
    if rule.validate().is_err() {
        return None;
    }
    let major = rule.major_keys.chars().next()?;
    let minor = rule.minor_keys.chars().next()?;
    let mut shown = String::new();
    let mut steps = Vec::new();
    let repeated = rule.pattern.strip_suffix("B*").map(|prefix| {
        format!(
            "{prefix}{}",
            "B".repeat(6_usize.saturating_sub(prefix.len()).max(1))
        )
    });
    let pattern = repeated.as_deref().unwrap_or(&rule.pattern);
    for (index, slot) in pattern.chars().take(16).enumerate() {
        let key = if slot == 'B' { minor } else { major };
        if !rule.allows(index, key) {
            return None;
        }
        shown.push(key);
        steps.push(shown.clone());
    }
    Some(tr_args(
        "ding_preview.trace",
        &[("steps", &steps.join(" → "))],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_keep_long_v20_keys_and_separate_42_from_fixed3() {
        assert!(
            reference_progress("yima", "wjiii")
                .unwrap()
                .contains("wjiii → 丫")
        );
        assert!(
            reference_progress("yima", "hkouuu")
                .unwrap()
                .contains("hkouuu → 悦")
        );
        assert!(
            reference_progress("yima_easy", "nsjd")
                .unwrap()
                .contains("和 ｜ jd → 他")
        );
        let grand = reference_progress("yima_yi", "kdva").unwrap();
        assert!(grand.contains("大 ｜ va → 脚"));
        assert!(grand.contains("筲 ｜ a"));
        assert!(reference_progress("yima_easy", "kdva").is_none());
    }

    #[test]
    fn trace_uses_effective_keys_and_distinguishes_two_templates() {
        let mut rule = DingRule {
            major_keys: "bd".into(),
            minor_keys: "ai".into(),
            pattern: "AUBB".into(),
            ..DingRule::default()
        };
        let standard = template_example(&rule).unwrap();
        assert!(standard.contains("b → bb → bba → bbaa"));
        rule.pattern = "AUB*".into();
        let repeated = template_example(&rule).unwrap();
        assert!(repeated.contains("b → bb → bba → bbaa → bbaaa → bbaaaa"));
        rule.pattern = "AUBU".into();
        let compatible = template_example(&rule).unwrap();
        assert!(compatible.contains("b → bb → bba → bbab"));
        rule.minor_keys = "bi".into();
        assert!(template_example(&rule).is_none());
    }
}
