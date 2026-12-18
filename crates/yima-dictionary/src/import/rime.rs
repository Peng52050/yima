//! Rime `.dict.yaml` 解析与四路分流器：
//! - 完整解析 YAML 头（`name:`、`sort: by_weight|original`、`columns:`）
//! - 支持科学计数法词频（`1e5` / `2.5e3`）、带调拼音（`āáǎà`/`ü`）、`'` 隔音符、`sort: original` 按行序递减权重
//! - 四路分流：`lexicon_tsv`（标准拼音词条）、`aux_entries`（`;辅码`）、`shortcodes`（无空格简码/`mixed` 中英混词）、`semicolons`（`;` 引导符号）

use std::collections::HashSet;

/// 解析结果：逸码 TSV 文本与 YAML 头里的名字。
pub struct Parsed {
    pub tsv: String,
    pub name: Option<String>,
}

/// 四路分流结构化解析结果，供单遍归并编译使用。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RimeParsedDict {
    pub name: Option<String>,
    pub sort_original: bool,
    pub lexicon_tsv: String,
    pub aux_entries: Vec<(String, String)>,
    pub shortcodes: Vec<(String, String, u32)>,
    pub semicolons: Vec<(String, String)>,
}

/// 有 YAML 头，或第一条非注释行是 `name:` / `---` 就当 Rime 词库。
pub fn looks_like_rime(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .is_some_and(|l| l == "---" || l.starts_with("name:"))
}

pub fn to_tsv(text: &str) -> Parsed {
    let parsed = parse_entries(text);
    Parsed {
        tsv: parsed.lexicon_tsv,
        name: parsed.name,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ColKind {
    Text,
    Code,
    Weight,
    Stem,
    Ignored,
}

fn parse_weight(raw: &str) -> Option<u32> {
    let trimmed = raw.trim().trim_end_matches('%');
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(int_val) = trimmed.parse::<u32>() {
        return Some(int_val.max(1));
    }
    if let Ok(fval) = trimmed.parse::<f64>()
        && fval.is_finite()
        && fval >= 0.0
    {
        return Some(fval.round().clamp(1.0, u32::MAX as f64) as u32);
    }
    None
}

fn strip_tone_char(ch: char) -> char {
    match ch {
        'ā' | 'á' | 'ǎ' | 'à' | 'Ā' | 'Á' | 'Ǎ' | 'À' => 'a',
        'ē' | 'é' | 'ě' | 'è' | 'Ē' | 'É' | 'Ě' | 'È' => 'e',
        'ī' | 'í' | 'ǐ' | 'ì' | 'Ī' | 'Í' | 'Ǐ' | 'Ì' => 'i',
        'ō' | 'ó' | 'ǒ' | 'ò' | 'Ō' | 'Ó' | 'Ǒ' | 'Ò' => 'o',
        'ū' | 'ú' | 'ǔ' | 'ù' | 'Ū' | 'Ú' | 'Ǔ' | 'Ù' => 'u',
        'ǖ' | 'ǘ' | 'ǚ' | 'ǜ' | 'ü' | 'Ǖ' | 'Ǘ' | 'Ǚ' | 'Ǜ' | 'Ü' => 'v',
        'ń' | 'ň' | 'ǹ' | 'Ń' | 'Ň' | 'Ǹ' => 'n',
        'ḿ' | 'Ḿ' => 'm',
        other => other.to_ascii_lowercase(),
    }
}

fn normalize_phonetic_syllable(raw: &str) -> String {
    let mut s = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let low = strip_tone_char(ch);
        if low.is_ascii_lowercase() {
            s.push(low);
        } else if matches!(low, '1'..='5') {
            // 数字声调剥离（只在拼音音节尾部/内部出现）
            continue;
        }
    }
    s
}

fn is_han_char(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x323AF
    )
}

fn is_mixed_or_abbrev_code(
    dict_name: Option<&str>,
    word: &str,
    raw_code: &str,
    clean_tokens: &[String],
) -> bool {
    let is_named_abbrev_or_mixed = dict_name
        .is_some_and(|n| matches!(n.to_ascii_lowercase().as_str(), "abbrev" | "mixed"));
    let has_digit_or_upper_or_sym = raw_code
        .chars()
        .any(|c| c.is_ascii_digit() || c.is_ascii_uppercase());
    if has_digit_or_upper_or_sym {
        return true;
    }
    let han_count = word.chars().filter(|&c| is_han_char(c)).count();
    let multi_han_single_token = han_count >= 2 && clean_tokens.len() == 1;
    if multi_han_single_token {
        return true;
    }
    is_named_abbrev_or_mixed && clean_tokens.len() <= 1 && han_count >= 1
}

/// 完整解析 Rime `.dict.yaml` 并按四路输出分流结构。
pub fn parse_entries(text: &str) -> RimeParsedDict {
    let body = text.trim_start_matches('\u{feff}');
    let mut name: Option<String> = None;
    let mut sort_original = false;
    let mut columns: Vec<ColKind> = Vec::new();
    let mut in_columns = false;
    let mut columns_indent = 0usize;

    let mut in_header = false;
    let mut header_done = false;
    let mut data_rows: Vec<(String, String, Option<u32>)> = Vec::new();

    for raw in body.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim();
        if !header_done {
            if trimmed == "---" {
                in_header = true;
                continue;
            }
            if trimmed == "..." {
                header_done = true;
                in_columns = false;
                continue;
            }
            if in_header || !trimmed.contains('\t') {
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                let indent = raw.len().saturating_sub(raw.trim_start().len());
                if in_columns {
                    if indent > columns_indent
                        && let Some(item) = trimmed.strip_prefix('-').map(str::trim)
                    {
                        let key = item
                            .split('#')
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_ascii_lowercase();
                        columns.push(match key.as_str() {
                            "text" => ColKind::Text,
                            "code" => ColKind::Code,
                            "weight" => ColKind::Weight,
                            "stem" => ColKind::Stem,
                            _ => ColKind::Ignored,
                        });
                        continue;
                    }
                    if indent <= columns_indent {
                        in_columns = false;
                    }
                }
                let clean_hdr = trimmed.split('#').next().unwrap_or("").trim();
                if let Some(val) = clean_hdr.strip_prefix("name:") {
                    let v = val.trim().trim_matches(|c| c == '"' || c == '\'');
                    if !v.is_empty() {
                        name = Some(v.to_owned());
                    }
                } else if let Some(val) = clean_hdr.strip_prefix("sort:") {
                    let v = val.trim().trim_matches(|c| c == '"' || c == '\'');
                    sort_original = v.eq_ignore_ascii_case("original");
                } else if clean_hdr == "columns:" {
                    in_columns = true;
                    columns_indent = indent;
                    columns.clear();
                }
                continue;
            }
            header_done = true;
        }

        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = trimmed.split('\t').map(str::trim).collect();
        let (word_raw, code_raw, weight_raw) = if columns.is_empty() {
            (
                fields.first().copied().unwrap_or(""),
                fields.get(1).copied().unwrap_or(""),
                fields.get(2).copied(),
            )
        } else {
            let mut t = "";
            let mut c = "";
            let mut w = None;
            for (idx, kind) in columns.iter().enumerate() {
                if let Some(&val) = fields.get(idx) {
                    match kind {
                        ColKind::Text => t = val,
                        ColKind::Code => c = val,
                        ColKind::Weight => w = Some(val),
                        ColKind::Stem | ColKind::Ignored => {}
                    }
                }
            }
            (t, c, w)
        };
        if word_raw.is_empty() || code_raw.is_empty() {
            continue;
        }
        data_rows.push((
            word_raw.to_owned(),
            code_raw.to_owned(),
            weight_raw.and_then(parse_weight),
        ));
    }

    let mut lexicon_tsv = String::with_capacity(text.len());
    let mut aux_entries = Vec::new();
    let mut seen_aux = HashSet::new();
    let mut shortcodes = Vec::new();
    let mut semicolons = Vec::new();

    let total_rows = data_rows.len();
    for (row_idx, (word, code_raw, parsed_weight)) in data_rows.into_iter().enumerate() {
        let weight = match (parsed_weight, sort_original) {
            (Some(w), _) => w,
            (None, true) => {
                // `sort: original` 或无词频：按出现行序赋予平滑递减权重
                1_000_000u32
                    .saturating_sub((row_idx.min(999_990)) as u32)
                    .max((total_rows.saturating_sub(row_idx) as u32).max(1))
            }
            (None, false) => 1,
        };

        if code_raw.starts_with(';') && code_raw.len() >= 2 {
            semicolons.push((code_raw.to_ascii_lowercase(), word));
            continue;
        }

        let mut clean_tokens = Vec::new();
        let mut word_aux_parts: Vec<Option<String>> = Vec::new();
        let code_split = code_raw.replace('\'', " ");
        for seg in code_split.split_whitespace() {
            let (base, aux_opt) = if let Some((h, tail)) = seg.split_once(';') {
                (h, Some(tail.trim().to_ascii_lowercase()))
            } else if let Some((h, tail)) = seg.split_once('/') {
                (h, Some(tail.trim().to_ascii_lowercase()))
            } else {
                (seg, None)
            };
            let clean = normalize_phonetic_syllable(base);
            if !clean.is_empty() {
                clean_tokens.push(clean);
            } else if !base.is_empty() && base.bytes().all(|b| b.is_ascii_alphanumeric()) {
                clean_tokens.push(base.to_ascii_lowercase());
            }
            word_aux_parts.push(aux_opt.filter(|a| !a.is_empty() && a.bytes().all(|b| b.is_ascii_alphanumeric())));
        }

        if word.chars().count() == 1
            && let Some(Some(aux)) = word_aux_parts.first()
            && seen_aux.insert((word.clone(), aux.clone()))
        {
            aux_entries.push((word.clone(), aux.clone()));
        } else if word.chars().count() == word_aux_parts.len() {
            for (ch, aux_opt) in word.chars().zip(word_aux_parts.iter()) {
                if is_han_char(ch)
                    && let Some(aux) = aux_opt
                {
                    let ch_s = ch.to_string();
                    if seen_aux.insert((ch_s.clone(), aux.clone())) {
                        aux_entries.push((ch_s, aux.clone()));
                    }
                }
            }
        }

        if is_mixed_or_abbrev_code(name.as_deref(), &word, &code_raw, &clean_tokens) {
            let code_head = code_raw.split_once(';').map_or(code_raw.as_str(), |(h, _)| h);
            let mut joined = String::new();
            for ch in code_head.chars() {
                let low = strip_tone_char(ch);
                if low.is_ascii_alphanumeric() {
                    joined.push(low);
                }
            }
            if !joined.is_empty() {
                shortcodes.push((joined, word, weight));
            }
            continue;
        }

        if clean_tokens.is_empty() {
            continue;
        }
        lexicon_tsv.push_str(&word);
        lexicon_tsv.push('\t');
        lexicon_tsv.push_str(&clean_tokens.join(" "));
        lexicon_tsv.push('\t');
        lexicon_tsv.push_str(&weight.to_string());
        lexicon_tsv.push('\n');
    }

    RimeParsedDict {
        name,
        sort_original,
        lexicon_tsv,
        aux_entries,
        shortcodes,
        semicolons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_columns_scientific_weight_tones_aux_abbrev_mixed_and_semicolons() {
        let yaml = r#"# Rime dictionary
---
name: mixed_test
sort: original
columns:
  - code
  - text
  - weight
...
zhōng'guó	中国	1.5e4
a;ui	啊	241941
gj	感觉	
3D	3D	
A'gǔ	A股	
;;	；	
"#;
        let parsed = parse_entries(yaml);
        assert_eq!(parsed.name.as_deref(), Some("mixed_test"));
        assert!(parsed.sort_original);
        assert!(parsed.lexicon_tsv.contains("中国\tzhong guo\t15000\n"));
        assert!(parsed.lexicon_tsv.contains("啊\ta\t241941\n"));
        assert_eq!(parsed.aux_entries, vec![("啊".to_owned(), "ui".to_owned())]);
        assert!(
            parsed
                .shortcodes
                .iter()
                .any(|(c, w, _)| c == "gj" && w == "感觉")
        );
        assert!(
            parsed
                .shortcodes
                .iter()
                .any(|(c, w, _)| c == "3d" && w == "3D")
        );
        assert!(
            parsed
                .shortcodes
                .iter()
                .any(|(c, w, _)| c == "agu" && w == "A股")
        );
        assert_eq!(parsed.semicolons, vec![(";;".to_owned(), "；".to_owned())]);
    }
}
