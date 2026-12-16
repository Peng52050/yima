//! 分号 `;` 词库引导表（从 `user/schemes/pinyin_phrase.txt` 加载）与 `R / U / N / V` 大写字母引导：
//! - 符号优先读取用户表；便携包未附表时提供少量基本符号。分号词库独立加载。
//! - 当词库中定义了 `;` 引导码（如 `；\t;;\t0`、`@\t;a\t0`、`@126.com\t;ae\t0`）时优先词库设定：
//!   唯一精确匹配且无更长前缀时（如 `;;`）可直接上屏 `；`，否则列出精确与前缀候选。

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use super::Engine;
use super::query::Query;
use crate::Timings;
use crate::candidate::{Candidate, CandidateKind, CandidateList};

#[derive(Debug, Default)]
pub(super) struct SemicolonPhrases {
    entries: BTreeMap<String, Vec<String>>,
}

/// 符号引导二进制文件魔数与默认文件名（存放在 `user/schemes/public/symbols.ymsym`）。
pub const SYMBOLS_BIN_FILE: &str = "symbols.ymsym";
const BASIC_SYMBOLS: &str = "'/jt': ['→', '←', '↑', '↓']\n'/xh': ['★', '☆']\n'/dh': ['✓', '✗']\n";
const SYMBOLS_BIN_MAGIC: &[u8; 8] = b"YMSYM001";

/// 可自定义引导符的符号表（从 `user/schemes/public/symbols.ymsym` 或 `symbols.yaml` 加载，默认引导符 `/`）。
#[derive(Debug)]
pub(super) struct SymbolGuide {
    /// 去掉前导 `/` 后的编码 -> 符号候选列表（如 `"bq"` -> `["😀", "😁", ...]`）
    entries: BTreeMap<String, Vec<String>>,
    /// 当前启用的引导符号（默认 `Some('/')`，`None` 表示关闭）
    trigger: Option<char>,
}

impl Default for SymbolGuide {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            trigger: Some('/'),
        }
    }
}

impl SymbolGuide {
    pub(super) fn load_dir(schemes_dir: &Path) -> Self {
        super::symbol_files::load_dir(schemes_dir)
    }

    pub(super) fn decode_bin(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 12 || &bytes[..8] != SYMBOLS_BIN_MAGIC {
            return None;
        }
        let mut pos = 8usize;
        let count = u32::from_le_bytes(bytes[pos..pos + 4].try_into().ok()?) as usize;
        pos += 4;
        let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for _ in 0..count {
            if pos + 2 > bytes.len() {
                return None;
            }
            let klen = u16::from_le_bytes(bytes[pos..pos + 2].try_into().ok()?) as usize;
            pos += 2;
            if pos + klen + 2 > bytes.len() {
                return None;
            }
            let key = std::str::from_utf8(&bytes[pos..pos + klen])
                .ok()?
                .to_owned();
            pos += klen;
            let vcount = u16::from_le_bytes(bytes[pos..pos + 2].try_into().ok()?) as usize;
            pos += 2;
            if bytes.len().saturating_sub(pos) < vcount.saturating_mul(2) {
                return None;
            }
            let mut vals = Vec::with_capacity(vcount.min(256));
            for _ in 0..vcount {
                if pos + 2 > bytes.len() {
                    return None;
                }
                let vlen = u16::from_le_bytes(bytes[pos..pos + 2].try_into().ok()?) as usize;
                pos += 2;
                if pos + vlen > bytes.len() {
                    return None;
                }
                vals.push(
                    std::str::from_utf8(&bytes[pos..pos + vlen])
                        .ok()?
                        .to_owned(),
                );
                pos += vlen;
            }
            if key.is_empty()
                || vals.is_empty()
                || vals.iter().any(String::is_empty)
                || entries.insert(key, vals).is_some()
            {
                return None;
            }
        }
        if pos != bytes.len() || entries.is_empty() {
            return None;
        }
        Some(Self {
            entries,
            trigger: Some('/'),
        })
    }

    pub(super) fn encode_bin(&self) -> std::io::Result<Vec<u8>> {
        let mut buf = Vec::with_capacity(4096);
        buf.extend_from_slice(SYMBOLS_BIN_MAGIC);
        buf.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for (key, vals) in &self.entries {
            let klen = u16::try_from(key.len()).map_err(|_| oversized_entry())?;
            buf.extend_from_slice(&klen.to_le_bytes());
            buf.extend_from_slice(key.as_bytes());
            let vcount = u16::try_from(vals.len()).map_err(|_| oversized_entry())?;
            buf.extend_from_slice(&vcount.to_le_bytes());
            for v in vals {
                let vlen = u16::try_from(v.len()).map_err(|_| oversized_entry())?;
                buf.extend_from_slice(&vlen.to_le_bytes());
                buf.extend_from_slice(v.as_bytes());
            }
        }
        Ok(buf)
    }

    pub(super) fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::parse(&text)
    }

    /// 解析 Rime `symbols.yaml`（`'/code': [a, b]`、`';code': 'a'`）以及 `符号\t/编码` TSV，
    /// 去掉前导 `/`（或 `;`）存储以便自由替换引导符。
    pub(super) fn parse(text: &str) -> Self {
        let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for raw in text.trim_start_matches('\u{feff}').lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((lhs, rhs)) =
                crate::punctuation::split_unquoted(crate::punctuation::strip_comment(line), ':')
            {
                let key_raw = lhs.trim().trim_matches(|c| c == '\'' || c == '"');
                if let Some(rest) = key_raw.strip_prefix(['/', ';']) {
                    let code = rest.trim().to_ascii_lowercase();
                    if !code.is_empty() {
                        let val = rhs.trim();
                        let mut items = Vec::new();
                        if let Some(inner) = val.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
                        {
                            for part in inner.split(',') {
                                let sym = part.trim().trim_matches(|c| c == '\'' || c == '"');
                                if !sym.is_empty() {
                                    items.push(sym.to_owned());
                                }
                            }
                        } else if let Some(obj) =
                            val.strip_prefix('{').and_then(|s| s.strip_suffix('}'))
                        {
                            // 兼容万象超级符号库成对包裹与提交模板：`{ pair: ['（', '）'] }` / `{ commit: '…' }`
                            if let Some((_, pair_rhs)) = obj.split_once("pair:")
                                && let Some(inner) = pair_rhs
                                    .trim()
                                    .strip_prefix('[')
                                    .and_then(|s| s.split(']').next())
                            {
                                let parts: Vec<&str> = inner
                                    .split(',')
                                    .map(|p| p.trim().trim_matches(|c| c == '\'' || c == '"'))
                                    .filter(|p| !p.is_empty())
                                    .collect();
                                if parts.len() == 2 {
                                    items.push(format!("{}{}", parts[0], parts[1]));
                                }
                            } else if let Some((_, commit_rhs)) = obj.split_once("commit:") {
                                let sym = commit_rhs
                                    .trim()
                                    .trim_end_matches(',')
                                    .trim()
                                    .trim_matches(|c| c == '\'' || c == '"');
                                if !sym.is_empty() {
                                    items.push(sym.to_owned());
                                }
                            }
                        } else if !val.starts_with(['[', '{']) {
                            let sym = val.trim_matches(|c| c == '\'' || c == '"');
                            if !sym.is_empty() {
                                items.push(sym.to_owned());
                            }
                        }
                        if !items.is_empty() {
                            entries.entry(code).or_default().extend(items);
                        }
                    }
                    continue;
                }
            }
            // 兼容 TSV：`符号\t/编码` 或 `符号\t编码`
            let mut cols = line.split('\t');
            if let (Some(sym), Some(code_raw)) = (cols.next(), cols.next()) {
                let sym = sym.trim();
                let code = code_raw
                    .trim()
                    .trim_start_matches(['/', ';'])
                    .to_ascii_lowercase();
                if !sym.is_empty() && !code.is_empty() {
                    let slot = entries.entry(code).or_default();
                    let owned = sym.to_owned();
                    if !slot.contains(&owned) {
                        slot.push(owned);
                    }
                }
            }
        }
        Self {
            entries,
            trigger: Some('/'),
        }
    }

    pub(super) fn with_overrides(mut self, scoped: Self) -> Self {
        self.entries.extend(scoped.entries);
        self
    }

    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn builtin() -> Self {
        Self::parse(BASIC_SYMBOLS)
    }

    pub(super) fn set_trigger(&mut self, trigger: Option<char>) {
        self.trigger = trigger;
    }

    pub(super) fn trigger(&self) -> Option<char> {
        self.trigger
    }

    pub(super) fn is_available(&self) -> bool {
        self.trigger.is_some() && !self.entries.is_empty()
    }

    pub(super) fn is_active(&self, keys: &str) -> bool {
        let Some(t) = self.trigger else {
            return false;
        };
        !self.entries.is_empty() && keys.starts_with(t)
    }

    pub(super) fn lookup(&self, keys: &str) -> Vec<Candidate> {
        let Some(t) = self.trigger else {
            return vec![make_candidate(keys, None)];
        };
        let body = keys.strip_prefix(t).unwrap_or(keys).to_ascii_lowercase();
        let mut items = Vec::new();
        if body.is_empty() {
            for (k, vals) in self.entries.iter().take(24) {
                if let Some(first) = vals.first() {
                    items.push(make_candidate(first, Some(format!("{t}{k}"))));
                }
            }
        } else {
            if let Some(exact) = self.entries.get(&body) {
                for s in exact {
                    items.push(make_candidate(s, None));
                }
            }
            for (k, vals) in self.entries.range(body.clone()..) {
                if !k.starts_with(&body) {
                    break;
                }
                if k == &body {
                    continue;
                }
                if let Some(first) = vals.first() {
                    items.push(make_candidate(first, Some(format!("{t}{k}"))));
                    if items.len() >= 36 {
                        break;
                    }
                }
            }
        }
        if items.is_empty() {
            items.push(make_candidate(keys, None));
        }
        items
    }
}

impl SemicolonPhrases {
    pub(super) fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::parse(&text)
    }

    pub(super) fn parse(text: &str) -> Self {
        let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for raw in text.lines() {
            let line = raw.trim_end();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut cols = line.split('\t');
            let (Some(word), Some(code)) = (cols.next(), cols.next()) else {
                continue;
            };
            let word = word.trim();
            let code = code.trim();
            if word.is_empty() || !code.starts_with(';') || code.len() < 2 {
                continue;
            }
            let key = code.to_ascii_lowercase();
            let slot = entries.entry(key).or_default();
            let owned = word.to_owned();
            if !slot.contains(&owned) {
                slot.push(owned);
            }
        }
        Self { entries }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn is_active(&self, keys: &str) -> bool {
        !self.entries.is_empty() && keys.starts_with(';')
    }

    /// 当 `keys` 精确命中唯一词条且没有更长前缀时（如 `;;` → `；`），返回该词供直接上屏。
    pub(super) fn exact_unique(&self, keys: &str) -> Option<&str> {
        let key = keys.to_ascii_lowercase();
        let vals = self.entries.get(&key)?;
        if vals.len() != 1 {
            return None;
        }
        let has_longer = self
            .entries
            .range(key.clone()..)
            .any(|(k, _)| k.len() > key.len() && k.starts_with(&key));
        (!has_longer).then_some(vals[0].as_str())
    }

    pub(super) fn lookup(&self, keys: &str) -> Vec<Candidate> {
        let key = keys.to_ascii_lowercase();
        let mut items = Vec::new();
        if let Some(exact) = self.entries.get(&key) {
            for w in exact {
                items.push(make_candidate(w, None));
            }
        }
        for (k, vals) in self.entries.range(key.clone()..) {
            if !k.starts_with(&key) {
                break;
            }
            if k == &key {
                continue;
            }
            if let Some(first) = vals.first() {
                items.push(make_candidate(first, Some(k.clone())));
                if items.len() >= 36 {
                    break;
                }
            }
        }
        if items.is_empty() {
            items.push(make_candidate(keys, None));
        }
        items
    }
}

fn oversized_entry() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "symbol table entry too large",
    )
}

fn make_candidate(text: &str, code: Option<String>) -> Candidate {
    Candidate {
        text: text.to_owned(),
        kind: CandidateKind::Shortcut,
        syllables: Vec::new(),
        reading: code,
        translation: None,
        aux_code: None,
    }
}

/// 万象 `R / U / N / V` 大写字母引导查询：
/// - `R1234`：中文金额大写 / 大写 / 小写；
/// - `N20260606`：指定日期（公历 + 农历 + 星期）；
/// - `V3+5`：算式计算与大写数字；
/// - `U4e2d`：Unicode 码点反查。
///
/// 未命中时原样返回输入文本（不误伤 `Rust`、`VSCode` 等普通英文词）。
pub(super) fn query_runv(keys: &str) -> Option<Vec<Candidate>> {
    let mut chars = keys.chars();
    let head = chars.next()?;
    if !matches!(head, 'R' | 'U' | 'N' | 'V') {
        return None;
    }
    let body = chars.as_str();
    let mut items = Vec::new();
    match head {
        'R' if !body.is_empty() && body.chars().all(|c| c.is_ascii_digit() || c == '.') => {
            let (int_part, frac_part) = body.split_once('.').unwrap_or((body, ""));
            if !int_part.is_empty() {
                items.push(make_candidate(
                    &crate::shortcut::amount_upper(int_part, frac_part),
                    Some("金额大写".into()),
                ));
                if frac_part.is_empty() {
                    items.push(make_candidate(
                        &crate::shortcut::chinese_upper(int_part),
                        Some("大写".into()),
                    ));
                    items.push(make_candidate(
                        &crate::shortcut::chinese_lower(int_part),
                        Some("小写".into()),
                    ));
                } else {
                    items.push(make_candidate(
                        &crate::shortcut::amount_lower(int_part, frac_part),
                        Some("金额小写".into()),
                    ));
                }
            }
        }
        'N' if body.len() >= 4 && body.chars().all(|c| c.is_ascii_digit()) => {
            let now = jiff::ZonedDateTime::now();
            if let Some(forms) = crate::shortcut::input_date_forms(body, &now) {
                for f in forms {
                    items.push(make_candidate(&f, None));
                }
            }
        }
        'V' if !body.is_empty() => {
            if let Some(val) = crate::shortcut::evaluate(body) {
                items.push(make_candidate(&val, Some(format!("{body}="))));
                items.push(make_candidate(&format!("{body}={val}"), None));
            }
        }
        'U' if !body.is_empty() => {
            if let Some(ch) = crate::shortcut::unicode_form(body) {
                items.push(make_candidate(
                    &ch,
                    Some(format!("U+{}", body.to_ascii_uppercase())),
                ));
            }
        }
        _ => {}
    }
    items.push(make_candidate(keys, None));
    Some(items)
}

impl Engine {
    /// 载入 `user/schemes/pinyin_phrase.txt` 中的 `;` 引导词库。
    pub fn with_semicolon_phrases(mut self, path: &Path) -> Self {
        self.semicolon_phrases = SemicolonPhrases::load(path);
        self
    }

    /// 从 `user/schemes/` 载入符号引导表（优先 `symbols.ymsym` 二进制，回退 `symbols.yaml`）。
    pub fn with_symbols_dir(mut self, schemes_dir: &Path) -> Self {
        let trigger = self.symbol_guide.trigger();
        self.symbol_guide = SymbolGuide::load_dir(schemes_dir);
        self.symbol_guide.set_trigger(trigger);
        self
    }

    /// 热重载 `user/schemes/` 下的符号引导表（保持当前引导符配置）。
    pub fn reload_symbols_dir(&mut self, schemes_dir: &Path) {
        let trigger = self.symbol_guide.trigger();
        self.symbol_guide = SymbolGuide::load_dir(schemes_dir);
        self.symbol_guide.set_trigger(trigger);
    }

    /// 载入单个 `symbols.yaml` 符号引导表。
    pub fn with_symbols_yaml(mut self, path: &Path) -> Self {
        let trigger = self.symbol_guide.trigger();
        self.symbol_guide = SymbolGuide::load(path);
        self.symbol_guide.set_trigger(trigger);
        self
    }

    /// 设置符号引导键（`None` 关闭，默认 `Some('/')`）。
    pub fn set_symbol_guide_key(&mut self, key: Option<char>) {
        self.symbol_guide.set_trigger(key);
    }

    pub fn symbol_guide_key(&self) -> Option<char> {
        self.symbol_guide.trigger()
    }

    pub fn has_symbol_guide(&self) -> bool {
        let Some(key) = self.symbol_guide.trigger() else {
            return false;
        };
        // 和 Windows 按键分派保持一致，不能把注音或方案本身的编码解释成引导符。
        self.symbol_guide.is_available()
            && !(self.zhuyin && matches!(key, '-' | ';' | ',' | '.' | '/'))
            && !self.code_accepts_extra_key(key)
            && !(key == ';' && self.has_semicolon_phrases())
    }

    pub fn in_symbol_guide(&self) -> bool {
        self.has_symbol_guide() && self.symbol_guide.is_active(self.composition.scope())
    }

    pub(super) fn query_symbol_guide(&self, keys: &str, rest: String, start: Instant) -> Query {
        let items = self.symbol_guide.lookup(keys);
        self.build_shortcut_query(keys, rest, items, start)
    }

    /// 是否已载入 `;` 引导词库。
    pub fn has_semicolon_phrases(&self) -> bool {
        !self.semicolon_phrases.is_empty()
    }

    /// 当前组句是否处于 `;` 引导词库态。
    pub fn in_semicolon_phrase(&self) -> bool {
        self.semicolon_phrases.is_active(self.composition.scope())
    }

    /// `;` 引导词库唯一精确匹配（如 `;;` → `；`）时直接返回上屏文本。
    pub fn semicolon_exact_unique(&self) -> Option<String> {
        self.semicolon_phrases
            .exact_unique(self.composition.scope())
            .map(str::to_owned)
    }

    pub fn set_letter_guide_runv(&mut self, enabled: bool) {
        self.letter_guide_runv = enabled;
    }

    pub fn letter_guide_runv_enabled(&self) -> bool {
        self.letter_guide_runv
    }

    pub(super) fn query_semicolon_phrases(
        &self,
        keys: &str,
        rest: String,
        start: Instant,
    ) -> Query {
        let items = self.semicolon_phrases.lookup(keys);
        self.build_shortcut_query(keys, rest, items, start)
    }

    pub(super) fn query_runv_mode(
        &self,
        keys: &str,
        rest: String,
        items: Vec<Candidate>,
        start: Instant,
    ) -> Query {
        self.build_shortcut_query(keys, rest, items, start)
    }

    pub(super) fn query_rime_punctuation_choices(
        &self,
        keys: &str,
        rest: String,
        start: Instant,
    ) -> Option<Query> {
        let items = self
            .rime_choices()?
            .iter()
            .map(|text| make_candidate(text, None))
            .collect();
        Some(self.build_shortcut_query(keys, rest, items, start))
    }

    fn build_shortcut_query(
        &self,
        keys: &str,
        rest: String,
        items: Vec<Candidate>,
        start: Instant,
    ) -> Query {
        Query {
            segmentations: Vec::new(),
            spelled: 0,
            candidates: CandidateList { items },
            tail: keys.to_owned(),
            text: self.composition.text().to_owned(),
            cursor: self.composition.cursor(),
            rest,
            decoded_keys: false,
            shuangpin_raw_preedit: false,
            shuangpin_raw_window: false,
            typed_display: None,
            typed_case: None,
            pinyin_choices: Vec::new(),
            correction: None,
            aux: None,
            syllable_aux: Vec::new(),
            held: String::new(),
            reranked: Vec::new(),
            timings: Timings {
                parse: std::time::Duration::ZERO,
                lookup: std::time::Duration::ZERO,
                rank: start.elapsed(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_symbol_defaults_and_bom() {
        let mut guide = SymbolGuide::parse(BASIC_SYMBOLS);
        assert_eq!(guide.entries["jt"], ["→", "←", "↑", "↓"]);
        guide.set_trigger(None);
        assert!(!guide.is_active("/jt"));
        let imported = SymbolGuide::parse("\u{feff}'/jt': ['⇒']\n");
        assert_eq!(imported.entries["jt"], ["⇒"]);
    }

    #[test]
    fn parses_pinyin_phrase_semicolon_entries_and_commits_double_semicolon() {
        let txt = "# Rime table\n；\t;;\t0\n@\t;a\t0\n@126.com\t;ae\t0\n→\t;j\t0\n按道理\tadl\t0\n";
        let table = SemicolonPhrases::parse(txt);
        assert_eq!(table.exact_unique(";;"), Some("；"));
        assert_eq!(table.exact_unique(";j"), Some("→"));
        // `;a` 还有更长前缀 `;ae`，不直接顶屏而是出候选
        assert_eq!(table.exact_unique(";a"), None);
        let a_list: Vec<String> = table.lookup(";a").into_iter().map(|c| c.text).collect();
        assert_eq!(a_list, vec!["@", "@126.com"]);
        let r = query_runv("R1234").unwrap();
        assert!(r[0].text.contains("壹仟贰佰叁拾肆"));
    }
}
