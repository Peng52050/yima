//! 通用简码表（拼音 + 形码通用）：支持导入 `.txt` / `.tsv` / `.dict.yaml`，
//! 只加载当前方案，保留旧全局源文件供用户手工迁移。

use std::collections::{HashMap, HashSet};
use std::path::Path;

mod cache;

pub use cache::{ShortcodeStamp, ShortcodeUndoGeneration};
mod import;

pub use import::{ImportPreview, ShortcodeColumns};

/// 简码映射表：小写编码串 → 按导入顺序去重后的候选词列表。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShortcodeTable {
    entries: HashMap<String, Vec<String>>,
}

impl ShortcodeTable {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn preview(&self, limit: usize) -> String {
        let mut keys = self.entries.keys().collect::<Vec<_>>();
        keys.sort_unstable();
        keys.into_iter()
            .flat_map(|k| {
                self.entries[k].iter().map(move |w| {
                    format!(
                        "{} → {}",
                        k.chars().take(24).collect::<String>(),
                        w.chars().take(36).collect::<String>()
                    )
                })
            })
            .take(limit)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn len(&self) -> usize {
        self.entries.values().map(Vec::len).sum()
    }

    /// 精确查询编码 `code` 对应的简码词条（按导入顺序）。
    pub fn lookup(&self, code: &str) -> &[String] {
        let key = code.trim().to_ascii_lowercase();
        self.entries.get(&key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// `text` 是否为当前编码 `code` 的精确简码命中。
    pub fn contains(&self, code: &str, text: &str) -> bool {
        self.lookup(code).iter().any(|w| w == text)
    }

    /// 简码表中是否存在以 `prefix` 开头且包含 ASCII 标点的编码（供组句态精确判定是否把标点纳入编码）。
    pub fn has_punct_prefix(&self, prefix: &str) -> bool {
        let p = prefix.trim().to_ascii_lowercase();
        if p.is_empty() {
            return false;
        }
        self.entries.keys().any(|k| {
            k.starts_with(&p) && k.bytes().any(|b| b.is_ascii_punctuation())
        })
    }

    /// 合并另一张简码表（保持先后顺序并去重）。
    pub fn merge(&mut self, other: Self) {
        for (code, mut words) in other.entries {
            let slot = self.entries.entry(code).or_default();
            if slot.len() + words.len() > 32 && !slot.is_empty() && !words.is_empty() {
                // Hold references only while filtering; preserve old candidates and the
                // relative order of new candidates without scanning a large bucket per row.
                let prior: HashSet<_> = slot.iter().map(String::as_str).collect();
                words.retain(|word| !prior.contains(word.as_str()));
                slot.extend(words);
            } else {
                for word in words {
                    if !slot.contains(&word) {
                        slot.push(word);
                    }
                }
            }
        }
    }

    /// 解析 `.txt` / `.tsv` / `.dict.yaml` 简码文本。
    /// 自动识别 `编码\t词条` 与 `词条\t编码` 两种列序，忽略注释与 YAML 头。
    pub fn parse_text(raw: &str) -> Self {
        if import::is_canonical(raw) {
            return Self::preview_import(raw, ShortcodeColumns::CodeFirst).table;
        }
        let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut in_body = !text.lines().any(|l| l.trim() == "...");
        let mut weighted: HashMap<String, Vec<(u32, usize, String)>> = HashMap::new();
        let mut seq = 0usize;
        for line in text.lines() {
            let trimmed = line.trim();
            if !in_body {
                if trimmed == "..." {
                    in_body = true;
                }
                continue;
            }
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = if trimmed.contains('\t') {
                trimmed
                    .split('\t')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect()
            } else {
                trimmed.split_whitespace().collect()
            };
            if cols.len() < 2 {
                continue;
            }
            let (code_raw, word) = if looks_like_code(cols[0]) && !looks_like_code(cols[1]) {
                (cols[0], cols[1])
            } else if looks_like_code(cols[1]) {
                (cols[1], cols[0])
            } else {
                (cols[0], cols[1])
            };
            let weight = cols
                .get(2)
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            let code = normalize_code(code_raw);
            if code.is_empty() || word.is_empty() {
                continue;
            }
            let slot = weighted.entry(code).or_default();
            if let Some(existing) = slot.iter_mut().find(|(_, _, w)| w == word) {
                existing.0 = existing.0.max(weight);
            } else {
                slot.push((weight, seq, word.to_owned()));
                seq += 1;
            }
        }
        let mut table = Self::default();
        for (code, mut items) in weighted {
            items.sort_by_key(|(w, s, _)| (std::cmp::Reverse(*w), *s));
            table
                .entries
                .insert(code, items.into_iter().map(|(_, _, word)| word).collect());
        }
        table
    }

    /// 仅兼容旧版的当前方案文本，不再自动引入 global 词表。
    pub fn load_from_dir(dir: &Path, active_scheme: Option<&str>) -> Self {
        let mut merged = Self::default();
        if let Some(id) = active_scheme.filter(|id| Self::valid_scope(id)) {
            load_scope_files(dir, id, &mut merged);
        }
        merged
    }
}

fn load_scope_files(dir: &Path, scope: &str, out: &mut ShortcodeTable) {
    for ext in ["dict.yaml", "tsv", "txt"] {
        let file = dir.join(format!("{scope}.{ext}"));
        if file.is_file()
            && let Ok(text) = std::fs::read_to_string(&file)
        {
            out.merge(ShortcodeTable::parse_text(&text));
        }
    }
    let subdir = dir.join(scope);
    if subdir.is_dir()
        && let Ok(entries) = std::fs::read_dir(&subdir)
    {
        let mut files: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        files.sort();
        for file in files {
            if let Ok(text) = std::fs::read_to_string(&file) {
                out.merge(ShortcodeTable::parse_text(&text));
            }
        }
    }
}

fn looks_like_code(col: &str) -> bool {
    !col.is_empty()
        && col
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ';' | '/' | '\'' | '-' | '_' | ' '))
        && col.chars().any(|c| c.is_ascii_alphabetic())
}

fn normalize_code(raw: &str) -> String {
    let mut out = String::new();
    for part in raw.split_whitespace() {
        let head = part
            .split_once(|c: char| !c.is_ascii_alphanumeric())
            .map_or(part, |(h, _)| h);
        for c in head.chars() {
            if c.is_ascii_alphanumeric() {
                out.push(c.to_ascii_lowercase());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_code_word_and_rime_dict_yaml_preserving_order() {
        let tsv = "# comment\nym\t逸码\n你好\tnh\nym\t一码\n";
        let table = ShortcodeTable::parse_text(tsv);
        assert_eq!(table.lookup("ym"), &["逸码", "一码"]);
        assert_eq!(table.lookup("nh"), &["你好"]);
        assert!(table.contains("YM", "逸码"));

        let yaml = "---\nname: shortcodes\n...\n逸码输入法\tym;ab\t100\n";
        let table2 = ShortcodeTable::parse_text(yaml);
        assert_eq!(table2.lookup("ym"), &["逸码输入法"]);
    }

    #[test]
    fn loads_active_scheme_only() {
        let dir = std::env::temp_dir().join(format!("yima-shortcodes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("global.tsv"), "ym\t逸码\n").unwrap();
        std::fs::write(dir.join("wubi86.tsv"), "g\t一\n").unwrap();
        std::fs::write(dir.join("other.tsv"), "x\t别处\n").unwrap();

        let table = ShortcodeTable::load_from_dir(&dir, Some("wubi86"));
        assert!(table.lookup("ym").is_empty());
        assert!(ShortcodeTable::load_from_dir(&dir, Some("global")).is_empty());
        assert_eq!(table.lookup("g"), &["一"]);
        assert!(table.lookup("x").is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
