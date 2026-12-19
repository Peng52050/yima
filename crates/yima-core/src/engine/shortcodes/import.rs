//! 导入预览与无歧义的源表序列化。

use super::ShortcodeTable;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

const HEADER: &str = "# yima-shortcodes-v1 ";

/// 没有表头或字符特征可推断时，两列的解释方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcodeColumns {
    Auto,
    CodeFirst,
    WordFirst,
}

#[derive(Debug)]
pub struct ImportPreview {
    pub table: ShortcodeTable,
    pub duplicates: usize,
    pub invalid: usize,
    pub ambiguous: usize,
}

pub(super) fn is_canonical(raw: &str) -> bool {
    raw.starts_with(HEADER)
}

impl ShortcodeTable {
    /// 显式列序只解决两列均可能是编码的行，不改已经能确定列序的行。
    pub fn preview_import(raw: &str, columns: ShortcodeColumns) -> ImportPreview {
        Self::preview_impl(raw, columns, false)
    }

    /// 自动预览。需要选择列序时只返回歧义行数，不构建随后会被丢弃的表。
    pub fn preview_import_auto(raw: &str) -> Result<ImportPreview, usize> {
        let preview = Self::preview_impl(raw, ShortcodeColumns::Auto, true);
        if preview.ambiguous == 0 {
            Ok(preview)
        } else {
            Err(preview.ambiguous)
        }
    }

    fn preview_impl(raw: &str, columns: ShortcodeColumns, defer_ambiguous: bool) -> ImportPreview {
        let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let first = text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'));
        let rime = first == Some("---") && text.lines().any(|l| l.trim() == "...");
        let mut in_body = !rime;
        let mut out = ImportPreview {
            table: Self::default(),
            duplicates: 0,
            invalid: 0,
            ambiguous: 0,
        };
        // Most code buckets are small; allocate an index only for exceptionally
        // crowded codes, keeping the common case allocation-light.
        const LINEAR_LIMIT: usize = 32;
        let mut weighted: HashMap<String, Vec<(u32, usize, String)>> = HashMap::new();
        let mut seen: HashMap<String, HashSet<Box<str>>> = HashMap::new();
        let mut seq = 0usize;
        let canonical = is_canonical(text);
        for line in text.lines() {
            let trimmed = line.trim();
            if !in_body {
                in_body = trimmed == "...";
                continue;
            }
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let (cols, weight) = if line.contains('\t') {
                let mut cols = line.split('\t').map(str::trim);
                let pair = cols.next().zip(cols.next());
                let w = cols.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                (pair, w)
            } else {
                let mut cols = trimmed.split_whitespace();
                let pair = cols.next().zip(cols.next());
                let w = cols.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                (pair, w)
            };
            let Some((a, b)) = cols else {
                out.invalid += 1;
                continue;
            };
            if defer_ambiguous && out.ambiguous > 0 {
                if valid_code(a) && valid_code(b) {
                    out.ambiguous += 1;
                }
                continue;
            }
            let (code, word) = if canonical {
                (a, b)
            } else if rime {
                (b, a)
            } else {
                match (valid_code(a), valid_code(b)) {
                    (true, false) => (a, b),
                    (false, true) => (b, a),
                    (true, true) => match columns {
                        ShortcodeColumns::Auto => {
                            out.ambiguous += 1;
                            if defer_ambiguous {
                                weighted.clear();
                                seen.clear();
                            }
                            continue;
                        }
                        ShortcodeColumns::CodeFirst => (a, b),
                        ShortcodeColumns::WordFirst => (b, a),
                    },
                    _ => {
                        out.invalid += 1;
                        continue;
                    }
                }
            };
            if !valid_code(code) || word.is_empty() || word.chars().any(char::is_control) {
                out.invalid += 1;
                continue;
            }
            let code = code.to_ascii_lowercase();
            let slot = weighted.entry(code.clone()).or_default();
            let duplicate = if slot.len() < LINEAR_LIMIT {
                if let Some(existing) = slot.iter_mut().find(|(_, _, w)| w == word) {
                    existing.0 = existing.0.max(weight);
                    true
                } else {
                    false
                }
            } else {
                let indexed = seen
                    .entry(code)
                    .or_insert_with(|| slot.iter().map(|(_, _, s)| Box::from(s.as_str())).collect());
                if indexed.contains(word) {
                    true
                } else {
                    indexed.insert(Box::from(word));
                    false
                }
            };
            if duplicate {
                out.duplicates += 1;
            } else {
                slot.push((weight, seq, word.to_owned()));
                seq += 1;
            }
        }
        for (code, mut items) in weighted {
            // 词频优先（降序），同词频严格保持导入文件原始排列顺序
            items.sort_by_key(|(w, s, _)| (std::cmp::Reverse(*w), *s));
            out.table
                .entries
                .insert(code, items.into_iter().map(|(_, _, w)| w).collect());
        }
        out
    }

    /// 源表头含内容指纹；即使在粗粒度时间戳的盘上也能识别同长度导入。
    pub(super) fn canonical_source(&self) -> String {
        let mut keys: Vec<_> = self.entries.keys().collect();
        keys.sort_unstable();
        let mut body = String::new();
        for key in keys {
            for word in &self.entries[key] {
                body.push_str(key);
                body.push('\t');
                body.push_str(word);
                body.push('\n');
            }
        }
        let mut source = String::from(HEADER);
        for byte in Sha256::digest(body.as_bytes()) {
            write!(source, "{byte:02x}").expect("writing to a String cannot fail");
        }
        source.push('\n');
        source.push_str(&body);
        source
    }
}

fn valid_code(code: &str) -> bool {
    !code.is_empty()
        && code.bytes().any(|b| b.is_ascii_alphabetic())
        && code.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'\'' | b';' | b',' | b'.' | b'/' | b'-' | b'_')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_distinguishes_invalid_duplicate_and_ambiguous_rows() {
        let raw = "\u{feff}# TSV\nYm\t逸码\n逸码\tym\nym\t易码\nzy\tEnglish\nx\t\n乱\t!\n";
        let preview = ShortcodeTable::preview_import(raw, ShortcodeColumns::Auto);
        assert_eq!(preview.table.lookup("ym"), ["逸码", "易码"]);
        assert_eq!(
            (preview.duplicates, preview.invalid, preview.ambiguous),
            (1, 2, 1)
        );
        let resolved = ShortcodeTable::preview_import(raw, ShortcodeColumns::CodeFirst).table;
        assert_eq!(resolved.lookup("zy"), ["English"]);
        assert_eq!(
            ShortcodeTable::parse_text(&resolved.canonical_source()),
            resolved
        );
    }

    #[test]
    fn highly_colliding_import_and_merge_preserve_first_occurrence_order() {
        fn rows(entries: impl Iterator<Item = usize>) -> String {
            entries.map(|i| format!("同码{i}\txy\n")).collect()
        }
        let raw = rows((0..2048).chain((0..2048).rev()));
        let preview = ShortcodeTable::preview_import(&raw, ShortcodeColumns::Auto);
        assert_eq!(preview.duplicates, 2048);
        assert_eq!(preview.invalid + preview.ambiguous, 0);
        let mut table = preview.table;
        let extra = ShortcodeTable::preview_import(&rows(1024..3072), ShortcodeColumns::Auto);
        table.merge(extra.table);
        let expected: Vec<_> = (0..3072).map(|i| format!("同码{i}")).collect();
        assert_eq!(table.lookup("xy"), expected);
        assert_eq!(ShortcodeTable::parse_text(&table.canonical_source()), table);
    }

    #[test]
    fn automatic_prompt_counts_every_ambiguous_row_without_a_partial_preview() {
        let raw = "词条\tcode\r\nText\tkey\r\n词条\tcode\r\n---\r\nAnother\tword\r\n";
        assert_eq!(ShortcodeTable::preview_import_auto(raw).unwrap_err(), 2);
        let rime = "---\nname: test\n...\nEnglish\teng\t200\n词条\teng\n";
        let fast = ShortcodeTable::preview_import_auto(rime).unwrap();
        let normal = ShortcodeTable::preview_import(rime, ShortcodeColumns::Auto);
        assert_eq!(fast.table, normal.table);
        assert_eq!(
            (fast.duplicates, fast.invalid),
            (normal.duplicates, normal.invalid)
        );
    }

    #[test]
    fn rime_header_sets_term_first_without_guessing() {
        let raw = "\u{feff}---\nname: example\n...\nEnglish\teng\t200\n";
        let preview = ShortcodeTable::preview_import(raw, ShortcodeColumns::Auto);
        assert_eq!(preview.table.lookup("eng"), ["English"]);
        assert_eq!(preview.invalid + preview.ambiguous, 0);
    }

    #[test]
    fn sorts_by_third_column_weight_then_line_order_and_accepts_punct_codes() {
        let raw = "哎\ta\t0\n啊\ta\t2\n啊！\ta\t1\n啊？\ta\t1\n测试标点\ta'\t10\n分号简码\t;a\t5\n";
        let preview = ShortcodeTable::preview_import(raw, ShortcodeColumns::Auto);
        assert_eq!(preview.invalid + preview.ambiguous, 0);
        assert_eq!(preview.table.lookup("a"), ["啊", "啊！", "啊？", "哎"]);
        assert_eq!(preview.table.lookup("a'"), ["测试标点"]);
        assert_eq!(preview.table.lookup(";a"), ["分号简码"]);
        assert!(preview.table.has_punct_prefix("a'"));
        assert!(preview.table.has_punct_prefix(";"));
        assert!(!preview.table.has_punct_prefix("z"));
    }
}
