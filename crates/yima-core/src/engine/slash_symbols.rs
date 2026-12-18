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

#[derive(Debug, Default, Clone)]
pub(super) struct SemicolonPhrases {
    pub(super) entries: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum YamlSymSection {
    Top,
    Punctuator,
    IgnoredSub,
    Symbols,
}

#[derive(Debug, Default)]
pub(super) struct YamlSectionTracker {
    punctuator_indent: Option<usize>,
    sub: Option<(YamlSymSection, usize)>,
}

impl YamlSectionTracker {
    pub(super) fn section(&self) -> YamlSymSection {
        if let Some((sec, _)) = self.sub {
            sec
        } else if self.punctuator_indent.is_some() {
            YamlSymSection::Punctuator
        } else {
            YamlSymSection::Top
        }
    }

    pub(super) fn allow_entries(&self) -> bool {
        self.section() != YamlSymSection::IgnoredSub
    }

    pub(super) fn advance(&mut self, raw: &str) -> bool {
        let indent = raw.len() - raw.trim_start().len();
        let line = raw.trim();
        if let Some(p_ind) = self.punctuator_indent
            && indent <= p_ind
        {
            self.punctuator_indent = None;
            self.sub = None;
        }
        if let Some((_, s_ind)) = self.sub
            && indent <= s_ind
        {
            self.sub = None;
        }
        let cleaned = crate::punctuation::strip_comment(line);
        let Some((lhs, rhs)) = crate::punctuation::split_unquoted(cleaned, ':') else {
            return false;
        };
        let key = lhs.trim().trim_matches(|c| c == '\'' || c == '"');
        let val = rhs.trim();
        if val.is_empty() && !key.starts_with(['/', ';']) {
            if key == "punctuator" {
                self.punctuator_indent = Some(indent);
                self.sub = None;
                return true;
            }
            if matches!(key, "symbols" | "punctuator/symbols") {
                self.sub = Some((YamlSymSection::Symbols, indent));
                return true;
            }
            if matches!(key, "full_shape" | "half_shape")
                || key.starts_with("punctuator/")
                || (self.punctuator_indent.is_none()
                    && matches!(
                        key,
                        "schema"
                            | "switches"
                            | "engine"
                            | "speller"
                            | "translator"
                            | "add_user_dict"
                            | "custom_phrase"
                            | "abbrev_phrase"
                            | "ym_english"
                            | "ym_mixedcode"
                            | "ym_reverse"
                            | "ym_lookup"
                            | "recognizer"
                            | "key_binder"
                            | "menu"
                            | "style"
                            | "charset"
                            | "quick_symbol_text"
                            | "paired_symbols"
                    ))
            {
                self.sub = Some((YamlSymSection::IgnoredSub, indent));
                return true;
            }
        }
        false
    }
}

/// 符号引导二进制文件魔数与默认文件名（存放在 `user/schemes/public/symbols.ymsym`）。
pub const SYMBOLS_BIN_FILE: &str = "symbols.ymsym";
const BASIC_SYMBOLS: &str = "\
'/jt': ['→', '←', '↑', '↓']
'/fx': ['⇒', '⇐', '↔', '↕']
'/xh': ['★', '☆', '✦', '✧', '✿', '❀']
'/dh': ['✓', '✗', '✔', '✘']
'/bd': ['，', '。', '、', '；', '：', '？', '！', '“', '”', '‘', '’', '—', '…']
'/fh': ['※', '§', '№', '°', '℃', '℉', '‰', '™', '©', '®']
'/sx': ['±', '×', '÷', '≈', '≠', '≤', '≥', '∞', '∑', '√', 'π']
'/dw': ['㎜', '㎝', '㎞', '㎡', '㎥', '㎏', '㎖', '℃']
'/sz': ['①', '②', '③', '④', '⑤', '⑥', '⑦', '⑧', '⑨', '⑩']
";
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
        decode_entries_bin(bytes).map(|entries| Self {
            entries,
            trigger: Some('/'),
        })
    }

    pub(super) fn encode_bin(&self) -> std::io::Result<Vec<u8>> {
        encode_entries_bin(&self.entries)
    }

    pub(super) fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::parse(&text)
    }

    /// 解析 Rime `symbols.yaml`（支持三层 `patch/punctuator/symbols`、单行/多行 YAML 列表、`{ pair: ... }`、`{ commit: ... }`、制表符 `'/tab'`）以及 TSV（`符号\t/编码` / `符号\t;编码`），
    /// 自动隔离 `full_shape` / `half_shape` 直输标点段；`/` 规则去掉前导 `/` 存储，`;` 规则保留前导 `;` 以便在默认 `/` 模式下同时响应 `;` 引导。
    pub(super) fn parse(text: &str) -> Self {
        let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut pending_list_code: Option<(String, usize)> = None;
        let mut pending_bracket: Option<(String, String)> = None;
        let mut sections = YamlSectionTracker::default();

        for raw in text.trim_start_matches('\u{feff}').lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let indent = raw.len() - raw.trim_start().len();

            if let Some((code, mut buf)) = pending_bracket.take() {
                buf.push(' ');
                buf.push_str(crate::punctuation::strip_comment(line));
                if let Some(end_idx) = find_closing_bracket(&buf) {
                    let inner = &buf[..end_idx];
                    let items = parse_yaml_bracket_items(inner);
                    if !items.is_empty() {
                        push_unique_items(&mut entries, &code, items);
                    }
                } else {
                    pending_bracket = Some((code, buf));
                }
                continue;
            }

            if let Some((ref list_code, list_indent)) = pending_list_code {
                if indent > list_indent
                    && let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix('-'))
                {
                    let items = parse_yaml_value(item.trim());
                    if !items.is_empty() {
                        push_unique_items(&mut entries, list_code, items);
                    }
                    continue;
                }
                pending_list_code = None;
            }

            if sections.advance(raw) || !sections.allow_entries() {
                continue;
            }

            if let Some((lhs, rhs)) =
                crate::punctuation::split_unquoted(crate::punctuation::strip_comment(line), ':')
            {
                let key_raw = lhs.trim().trim_matches(|c| c == '\'' || c == '"');
                let normalized_code = normalize_symbol_key(key_raw);
                if let Some(code) = normalized_code {
                    let val = rhs.trim();
                    if val.is_empty() {
                        pending_list_code = Some((code, indent));
                    } else if val.starts_with('[') && find_closing_bracket(&val[1..]).is_none() {
                        let inner = val.strip_prefix('[').unwrap_or(val).to_owned();
                        pending_bracket = Some((code, inner));
                    } else {
                        let items = parse_yaml_value(val);
                        if !items.is_empty() {
                            push_unique_items(&mut entries, &code, items);
                        }
                    }
                    continue;
                }
            }
            // 兼容自定义文本：TSV（`符号\t/编码` / `/编码\t符号` / `符号\t;编码` / `;编码\t符号`）、
            // 空白分隔（带显式 `/` 或 `;` 编码前缀）以及 `key=value` 格式
            if let Some((sym, code)) = parse_plain_symbol_line(line) {
                push_unique_items(&mut entries, &code, vec![sym]);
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

    pub(super) fn accepts_next_char(&self, keys: &str, c: char) -> bool {
        if !c.is_ascii_graphic() {
            return false;
        }
        let Some(t) = self.trigger else {
            return false;
        };
        let Some(body) = keys.strip_prefix(t) else {
            return false;
        };
        let allow_semicolon_key = t == ';';
        if !c.is_ascii_digit() {
            return true;
        }
        let next = format!("{}{}", body.to_ascii_lowercase(), c.to_ascii_lowercase());
        self.entries.keys().any(|k| {
            if !allow_semicolon_key && k.starts_with(';') {
                return false;
            }
            let display_key = k.strip_prefix(';').unwrap_or(k);
            display_key.starts_with(&next)
        })
    }

    pub(super) fn lookup_entries(&self, keys: &str) -> Vec<Candidate> {
        let Some(t) = self.trigger else {
            return Vec::new();
        };
        let body = keys.strip_prefix(t).unwrap_or(keys).to_ascii_lowercase();
        let allow_semicolon_key = t == ';';
        let mut items = Vec::new();
        if body.is_empty() {
            for (k, vals) in self.entries.iter() {
                if !allow_semicolon_key && k.starts_with(';') {
                    continue;
                }
                let display_key = k.strip_prefix(';').unwrap_or(k);
                if let Some(first) = vals.first() {
                    items.push(make_candidate(first, Some(format!("{t}{display_key}"))));
                    if items.len() >= 24 {
                        break;
                    }
                }
            }
        } else {
            if let Some(exact) = self.entries.get(&body).or_else(|| {
                allow_semicolon_key
                    .then(|| self.entries.get(&format!(";{body}")))
                    .flatten()
            }) {
                for s in exact {
                    items.push(make_candidate(s, None));
                }
            }
            for (k, vals) in self.entries.iter() {
                if !allow_semicolon_key && k.starts_with(';') {
                    continue;
                }
                let display_key = k.strip_prefix(';').unwrap_or(k);
                if display_key == body || !display_key.starts_with(&body) {
                    continue;
                }
                if let Some(first) = vals.first() {
                    items.push(make_candidate(first, Some(format!("{t}{display_key}"))));
                    if items.len() >= 36 {
                        break;
                    }
                }
            }
        }
        items
    }

    pub(super) fn has_semicolon_entries(&self) -> bool {
        self.entries.keys().any(|k| k.starts_with(';'))
    }

    pub(super) fn is_semicolon_only(&self) -> bool {
        !self.entries.is_empty() && self.entries.keys().all(|k| k.starts_with(';'))
    }

    /// 将同一份源表中的 `/` 引导条目与 `;` 分号条目拆分，避免导入彼此覆盖。
    pub(super) fn split_semicolon(self) -> (Self, SemicolonPhrases) {
        let mut slash = BTreeMap::new();
        let mut semi = BTreeMap::new();
        for (k, v) in self.entries {
            if k.starts_with(';') {
                semi.insert(k, v);
            } else {
                slash.insert(k, v);
            }
        }
        (
            Self {
                entries: slash,
                trigger: self.trigger,
            },
            SemicolonPhrases { entries: semi },
        )
    }

    pub(super) fn semicolon_exact_unique(&self, keys: &str) -> Option<&str> {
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

    pub(super) fn lookup_semicolon(&self, keys: &str) -> Vec<Candidate> {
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
            for w in vals {
                items.push(make_candidate(w, Some(k.clone())));
                if items.len() >= 36 {
                    return items;
                }
            }
        }
        items
    }
}

fn normalize_symbol_key(key_raw: &str) -> Option<String> {
    if let Some(rest) = key_raw.strip_prefix('/') {
        let code = rest.trim().to_ascii_lowercase();
        (!code.is_empty()).then_some(code)
    } else if key_raw.starts_with(';') && key_raw.len() >= 2 {
        Some(key_raw.trim().to_ascii_lowercase())
    } else {
        None
    }
}

fn push_unique_items(
    entries: &mut BTreeMap<String, Vec<String>>,
    code: &str,
    items: Vec<String>,
) {
    let slot = entries.entry(code.to_owned()).or_default();
    for item in items {
        if !item.is_empty() && !slot.contains(&item) {
            slot.push(item);
        }
    }
}

fn parse_plain_symbol_line(line: &str) -> Option<(String, String)> {
    if line.contains('\t') {
        let mut cols = line.split('\t');
        let a = cols.next()?.trim();
        let b = cols.next()?.trim();
        if a.is_empty() || b.is_empty() {
            return None;
        }
        if let Some(code) = normalize_symbol_key(b) {
            return Some((a.to_owned(), code));
        }
        if let Some(code) = normalize_symbol_key(a) {
            return Some((b.to_owned(), code));
        }
        return Some((a.to_owned(), b.to_ascii_lowercase()));
    }
    if let Some((lhs, rhs)) = line.split_once('=') {
        let a = lhs.trim();
        let b = rhs.trim();
        if !a.is_empty() && !b.is_empty() {
            if let Some(code) = normalize_symbol_key(a) {
                return Some((unquote_scalar(b), code));
            }
            if let Some(code) = normalize_symbol_key(b) {
                return Some((unquote_scalar(a), code));
            }
        }
    }
    let cols: Vec<&str> = line.split_whitespace().collect();
    if cols.len() >= 2 {
        let (a, b) = (cols[0], cols[1]);
        if let Some(code) = normalize_symbol_key(b) {
            return Some((a.to_owned(), code));
        }
        if let Some(code) = normalize_symbol_key(a) {
            return Some((b.to_owned(), code));
        }
    }
    None
}

pub(super) fn find_closing_bracket(text: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut chars = text.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        match quote {
            Some('\'') if ch == '\'' && chars.peek().is_some_and(|(_, next)| *next == '\'') => {
                chars.next();
            }
            Some('"') if ch == '\\' => {
                chars.next();
            }
            Some(mark) if ch == mark => quote = None,
            Some(_) => {}
            None if ch == ']' => return Some(idx),
            None if matches!(ch, '\'' | '"') => quote = Some(ch),
            None => {}
        }
    }
    None
}

fn unquote_scalar(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        s[1..s.len() - 1].replace("''", "'")
    } else if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let inner = &s[1..s.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('t') => out.push('\t'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some(other) => out.push(other),
                    None => break,
                }
            } else {
                out.push(ch);
            }
        }
        out
    } else {
        s.to_owned()
    }
}

fn parse_yaml_bracket_items(inner: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut quote: Option<char> = None;
    let mut cur = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some('\'') if ch == '\'' && chars.peek() == Some(&'\'') => {
                chars.next();
                cur.push('\'');
                cur.push('\'');
            }
            Some('"') if ch == '\\' => {
                cur.push('\\');
                if let Some(esc) = chars.next() {
                    cur.push(esc);
                }
            }
            Some(q) if ch == q => {
                quote = None;
                cur.push(ch);
            }
            Some(_) => cur.push(ch),
            None if matches!(ch, '\'' | '"') => {
                quote = Some(ch);
                cur.push(ch);
            }
            None if ch == ',' => {
                let sym = unquote_scalar(&cur);
                if !sym.is_empty() {
                    items.push(sym);
                }
                cur.clear();
            }
            None => cur.push(ch),
        }
    }
    let sym = unquote_scalar(&cur);
    if !sym.is_empty() {
        items.push(sym);
    }
    items
}

fn parse_yaml_value(val: &str) -> Vec<String> {
    let mut items = Vec::new();
    if let Some(inner) = val.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        items.extend(parse_yaml_bracket_items(inner));
    } else if let Some(obj) = val.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        if let Some((_, pair_rhs)) = obj.split_once("pair:")
            && let Some(inner) = pair_rhs
                .trim()
                .strip_prefix('[')
                .and_then(|s| find_closing_bracket(s).map(|end| &s[..end]))
        {
            let parts = parse_yaml_bracket_items(inner);
            if parts.len() == 2 {
                items.push(format!("{}{}", parts[0], parts[1]));
            }
        } else if let Some((_, commit_rhs)) = obj.split_once("commit:") {
            let sym = unquote_scalar(commit_rhs.trim().trim_end_matches(','));
            if !sym.is_empty() {
                items.push(sym);
            }
        }
    } else if !val.starts_with(['[', '{']) {
        let sym = unquote_scalar(val);
        if !sym.is_empty() {
            items.push(sym);
        }
    }
    items
}

fn decode_entries_bin(bytes: &[u8]) -> Option<BTreeMap<String, Vec<String>>> {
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
    Some(entries)
}

fn encode_entries_bin(entries: &BTreeMap<String, Vec<String>>) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(4096);
    buf.extend_from_slice(SYMBOLS_BIN_MAGIC);
    buf.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (key, vals) in entries {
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

impl SemicolonPhrases {
    pub(super) fn encode_bin(&self) -> std::io::Result<Vec<u8>> {
        encode_entries_bin(&self.entries)
    }

    pub(super) fn decode_bin(bytes: &[u8]) -> Option<Self> {
        let entries = decode_entries_bin(bytes)?;
        entries
            .keys()
            .all(|k| k.starts_with(';'))
            .then_some(Self { entries })
    }

    pub(super) fn decode_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(SYMBOLS_BIN_MAGIC) {
            return Self::decode_bin(bytes);
        }
        let text = std::str::from_utf8(bytes).ok()?;
        let parsed = Self::parse(text);
        (!parsed.is_empty()).then_some(parsed)
    }

    pub(super) fn load(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        if bytes.starts_with(SYMBOLS_BIN_MAGIC) {
            return Self::decode_bin(&bytes).unwrap_or_default();
        }
        String::from_utf8(bytes)
            .map(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    /// 双作用域加载：`全局通用`（`public/pinyin_phrase.txt` 或兼容 `schemes/pinyin_phrase.txt`）打底，
    /// 再叠加 `方案专用`（`<scope>/pinyin_phrase.txt`），同键以方案专用优先。
    pub(super) fn load_for_scheme(schemes_dir: &Path, scope: Option<&str>) -> Self {
        let global_path = super::symbol_files::semicolon_global_read_path(schemes_dir);
        let mut table = global_path
            .as_deref()
            .map(Self::load)
            .unwrap_or_default();
        if let Some(id) = scope
            && super::ShortcodeTable::valid_scope(id)
            && !id.eq_ignore_ascii_case(super::SYMBOLS_SHARED_DIR)
            && let Some(scoped_path) = super::symbol_files::semicolon_scoped_read_path(schemes_dir, id)
        {
            let scoped = Self::load(&scoped_path);
            for (code, words) in scoped.entries {
                table.entries.insert(code, words);
            }
        }
        table
    }

    pub(super) fn len(&self) -> usize {
        self.entries.values().map(Vec::len).sum()
    }

    pub(super) fn merge(&mut self, other: Self) {
        for (code, words) in other.entries {
            let slot = self.entries.entry(code).or_default();
            for word in words {
                if !slot.contains(&word) {
                    slot.push(word);
                }
            }
        }
    }

    pub(super) fn parse(text: &str) -> Self {
        let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let body = text.trim_start_matches('\u{feff}');
        let mut in_body = !body.lines().any(|l| l.trim() == "...");
        for raw in body.lines() {
            let line = raw.trim();
            if !in_body {
                if line == "..." {
                    in_body = true;
                }
                continue;
            }
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((lhs, rhs)) =
                crate::punctuation::split_unquoted(crate::punctuation::strip_comment(line), ':')
            {
                let key_raw = lhs.trim().trim_matches(|c| c == '\'' || c == '"');
                if key_raw.starts_with(';') && key_raw.len() >= 2 {
                    let items = parse_yaml_value(rhs.trim());
                    if !items.is_empty() {
                        let key = key_raw.to_ascii_lowercase();
                        let slot = entries.entry(key).or_default();
                        for word in items {
                            if !word.is_empty() && !slot.contains(&word) {
                                slot.push(word);
                            }
                        }
                        continue;
                    }
                }
            }
            let (word, code) = if line.contains('\t') {
                let mut cols = line.split('\t');
                let (Some(a), Some(b)) = (cols.next(), cols.next()) else {
                    continue;
                };
                let a = a.trim();
                let b = b.trim();
                if b.starts_with(';') && b.len() >= 2 && !a.is_empty() {
                    (a.to_owned(), b.to_owned())
                } else if a.starts_with(';') && a.len() >= 2 && !b.is_empty() {
                    (b.to_owned(), a.to_owned())
                } else {
                    continue;
                }
            } else if let Some((lhs, rhs)) = line.split_once('=') {
                let a = lhs.trim();
                let b = rhs.trim();
                if a.starts_with(';') && a.len() >= 2 && !b.is_empty() {
                    (unquote_scalar(b), a.to_owned())
                } else if b.starts_with(';') && b.len() >= 2 && !a.is_empty() {
                    (unquote_scalar(a), b.to_owned())
                } else {
                    continue;
                }
            } else {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() < 2 {
                    continue;
                }
                let (a, b) = (cols[0], cols[1]);
                if b.starts_with(';') && b.len() >= 2 && !a.is_empty() {
                    (a.to_owned(), b.to_owned())
                } else if a.starts_with(';') && a.len() >= 2 && !b.is_empty() {
                    (b.to_owned(), a.to_owned())
                } else {
                    continue;
                }
            };
            let key = code.to_ascii_lowercase();
            let slot = entries.entry(key).or_default();
            if !word.is_empty() && !slot.contains(&word) {
                slot.push(word);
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

    /// 双作用域载入 `;` 引导词库（`方案专用 > 全局通用`）。
    pub fn with_semicolon_phrases_dir(mut self, schemes_dir: &Path, scope: &str) -> Self {
        self.semicolon_phrases = SemicolonPhrases::load_for_scheme(schemes_dir, Some(scope));
        self
    }

    /// 热重载双作用域 `;` 引导词库（`方案专用 > 全局通用`）。
    pub fn reload_semicolon_phrases_dir(&mut self, schemes_dir: &Path, scope: &str) {
        self.semicolon_phrases = SemicolonPhrases::load_for_scheme(schemes_dir, Some(scope));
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

    /// 引导符态下下一字符是否应当继续进入缓冲区（如 `/1`、`/10`，而非把 `1` 当选词键）。
    pub fn symbol_guide_accepts_next_char(&self, c: char) -> bool {
        self.in_symbol_guide()
            && self
                .symbol_guide
                .accepts_next_char(self.composition.scope(), c)
    }

    pub(super) fn query_symbol_guide(&self, keys: &str, rest: String, start: Instant) -> Query {
        let mut items = self.symbol_guide.lookup_entries(keys);
        if self.slash_dynamic_time
            && let Some(t) = self.symbol_guide.trigger()
            && let Some(body) = keys.strip_prefix(t)
            && !body.is_empty()
        {
            let lower = body.to_ascii_lowercase();
            let now = jiff::ZonedDateTime::now();
            if let Some(forms) = crate::shortcut::calendar_forms(&lower, &now) {
                for form in forms {
                    if !items.iter().any(|c| c.text == form) {
                        items.push(make_candidate(&form, Some(format!("{t}{lower}"))));
                    }
                }
            }
        }
        if items.is_empty() {
            items.push(make_candidate(keys, None));
        }
        self.build_shortcut_query(keys, rest, items, start)
    }

    /// 是否已载入 `;` 引导词库（`pinyin_phrase.txt` 只读兜底或符号表中的 `;` 规则）。
    pub fn has_semicolon_phrases(&self) -> bool {
        !self.semicolon_phrases.is_empty()
            || (self.symbol_guide.trigger() != Some(';')
                && self.symbol_guide.has_semicolon_entries())
    }

    /// 当前组句是否处于 `;` 引导词库态。
    pub fn in_semicolon_phrase(&self) -> bool {
        let scope = self.composition.scope();
        self.semicolon_phrases.is_active(scope)
            || (self.symbol_guide.trigger() != Some(';')
                && self.symbol_guide.has_semicolon_entries()
                && scope.starts_with(';'))
    }

    /// `;` 引导词库唯一精确匹配（如 `;;` → `；`）时直接返回上屏文本。
    pub fn semicolon_exact_unique(&self) -> Option<String> {
        let scope = self.composition.scope();
        self.semicolon_phrases
            .exact_unique(scope)
            .or_else(|| self.symbol_guide.semicolon_exact_unique(scope))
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
        let mut items = self.semicolon_phrases.lookup(keys);
        for extra in self.symbol_guide.lookup_semicolon(keys) {
            if !items.iter().any(|c| c.text == extra.text) {
                items.push(extra);
            }
        }
        if items.is_empty() {
            items.push(make_candidate(keys, None));
        }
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

    #[test]
    fn parses_multiline_yaml_and_semicolon_symbol_entries_round_trip() {
        let yaml = r#"
symbols:
  '/bd':
    - '，'
    - '。'
  '/fh': [
    '※',
    '§',
  ]
  ';;': '；'
  ';j': ['→']
"#;
        let guide = SymbolGuide::parse(yaml);
        assert_eq!(guide.entries["bd"], ["，", "。"]);
        assert_eq!(guide.entries["fh"], ["※", "§"]);
        assert!(guide.has_semicolon_entries());
        let encoded = guide.encode_bin().unwrap();
        let decoded = SymbolGuide::decode_bin(&encoded).unwrap();
        assert_eq!(decoded.entries["bd"], ["，", "。"]);
        assert_eq!(decoded.semicolon_exact_unique(";;"), Some("；"));
        let semi = decoded.lookup_semicolon(";j");
        assert_eq!(semi[0].text, "→");
    }

    #[test]
    fn parses_patch_symbols_yaml_with_tab_and_ignores_punctuator_shapes() {
        let yaml = "config_version: '1.3'\npatch:\npunctuator:\n  full_shape:\n    '/' : [ ／, ÷ ]\n    ';' : { commit: ； }\n  half_shape:\n    '/' : [ 、, '/', ／ ]\n  symbols:\n    '/tab' : '\t'\n    '/zxh' : [ '*', ＊, ',', '\"' ] # 星号\n    '/bd' : [\n      '，',\n      '。'\n    ]\n";
        let guide = SymbolGuide::parse(yaml);
        assert_eq!(guide.entries.get("tab").map(Vec::as_slice), Some(["\t".into()].as_slice()));
        assert_eq!(guide.entries["zxh"], ["*", "＊", ",", "\""]);
        assert_eq!(guide.entries["bd"], ["，", "。"]);
        assert!(!guide.entries.contains_key(""));
    }

    #[test]
    fn slash_guide_accepts_digit_keys_and_prioritizes_imported_over_dynamic() {
        let mut engine = Engine::new(yima_dictionary::Dictionary::parse("你\tni\t10\n").unwrap());
        engine.symbol_guide = SymbolGuide::parse(
            "'/0': ['零', '〇']\n'/1': ['①', '②']\n'/10': ['⑩']\n'/sj': ['⚡']\n",
        );
        engine.push('/');
        assert!(engine.symbol_guide_accepts_next_char('1'));
        assert!(engine.symbol_guide_accepts_next_char('0'));
        assert!(!engine.symbol_guide_accepts_next_char('9'));

        engine.push('1');
        let q = engine.query().unwrap();
        assert_eq!(q.candidates.items[0].text, "①");
        assert_eq!(q.candidates.items[1].text, "②");
        assert_eq!(q.candidates.items[2].text, "⑩");
        assert!(engine.symbol_guide_accepts_next_char('0'));
        assert!(!engine.symbol_guide_accepts_next_char('2'));

        engine.clear();
        engine.push('/');
        engine.push('s');
        engine.push('j');
        let q_sj = engine.query().unwrap();
        assert_eq!(q_sj.candidates.items[0].text, "⚡");
        assert!(q_sj.candidates.items.len() >= 2);
    }
}
