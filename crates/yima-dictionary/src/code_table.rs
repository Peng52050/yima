//! 形码码表：按编码查字词（五笔）。
//!
//! 与 [`crate::Dictionary`] 的区别在键：词库按拼音音节序列查，码表按编码本身查，
//! 敲的编码是词的编码的前缀即可命中（`gan` 命中编码 `gant` 的 开发），没有音节也没有切分。
//!
//! 文件格式 TSV：
//!
//! ```text
//! 词\t编码\t词频
//! 开发\tgant\t9000
//! ```
//!
//! `#` 开头为注释行，空行忽略。编码统一按小写存，查询输入也须已小写；编码里有字母以外的字符的行跳过。
//!
//! 随包方案的码表打成 `.qj`（`Kind::CodeTable`，`dict-convert pack codetable`）：方案的名字、作者、许可、版本、简介写在元数据里，
//! `TEXT` 一节是按原行序写回的 TSV，打开时照旧解析。

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use yima_format::{Container, Kind, Metadata, Writer};

use crate::error::DictionaryError;
use crate::matching::Match;
use crate::tones::Tones;

/// `.qj` 里放 TSV 原文的那一节（兼容老格式）。
const TEXT_TAG: [u8; 4] = *b"TEXT";
/// 紧凑二进制索引分节（`wubi86.ym` / `yima.ym` 零拷贝 mmap 直查，省掉 9–10 MB 私有堆）。
const CINF_TAG: [u8; 4] = *b"CINF";
const CROW_TAG: [u8; 4] = *b"CROW";
const CODS_TAG: [u8; 4] = *b"CODS";
const TXTS_TAG: [u8; 4] = *b"TXTS";
const ROW_BYTES: usize = 20;
const CINF_BYTES: usize = 32;

/// 一条码表词目。
#[derive(Debug, Clone)]
struct Entry {
    code: String,
    order: usize,
    text: String,
    frequency: u32,
}

#[derive(Clone)]
struct MappedCodeTable {
    container: Arc<Container>,
    len: usize,
    total_frequency: u64,
    full_code_len: usize,
    next_order: usize,
    extra_keys: u128,
    full_codes: OnceLock<BTreeMap<char, String>>,
}

impl std::fmt::Debug for MappedCodeTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MappedCodeTable")
            .field("len", &self.len)
            .field("full_code_len", &self.full_code_len)
            .finish()
    }
}

impl MappedCodeTable {
    fn open(container: Arc<Container>) -> Option<Self> {
        let info = container.bytes(CINF_TAG).ok()?;
        let rows = container.bytes(CROW_TAG).ok()?;
        let codes = container.bytes(CODS_TAG).ok()?;
        let texts = container.bytes(TXTS_TAG).ok()?;
        if info.len() != CINF_BYTES || !rows.len().is_multiple_of(ROW_BYTES) {
            return None;
        }
        let len = rows.len() / ROW_BYTES;
        let total_frequency = u64::from_le_bytes(info[0..8].try_into().ok()?);
        let full_code_len = u32::from_le_bytes(info[8..12].try_into().ok()?) as usize;
        let next_order = u32::from_le_bytes(info[12..16].try_into().ok()?) as usize;
        let extra_keys = u128::from_le_bytes(info[16..32].try_into().ok()?);
        for chunk in rows.chunks_exact(ROW_BYTES) {
            let code_off = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as usize;
            let text_off = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as usize;
            let code_len = u16::from_le_bytes([chunk[8], chunk[9]]) as usize;
            let text_len = u16::from_le_bytes([chunk[10], chunk[11]]) as usize;
            let c_end = code_off.checked_add(code_len)?;
            let t_end = text_off.checked_add(text_len)?;
            let c_slice = codes.get(code_off..c_end)?;
            let t_slice = texts.get(text_off..t_end)?;
            if std::str::from_utf8(c_slice).is_err() || std::str::from_utf8(t_slice).is_err() {
                return None;
            }
        }
        Some(Self {
            container,
            len,
            total_frequency,
            full_code_len,
            next_order,
            extra_keys,
            full_codes: OnceLock::new(),
        })
    }

    #[inline]
    fn row(&self, idx: usize) -> (&str, &str, usize, u32) {
        let rows = self.container.bytes(CROW_TAG).expect("validated CROW");
        let codes = self.container.bytes(CODS_TAG).expect("validated CODS");
        let texts = self.container.bytes(TXTS_TAG).expect("validated TXTS");
        let off = idx * ROW_BYTES;
        let b = &rows[off..off + ROW_BYTES];
        let code_off = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
        let text_off = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
        let code_len = u16::from_le_bytes([b[8], b[9]]) as usize;
        let text_len = u16::from_le_bytes([b[10], b[11]]) as usize;
        let order = u32::from_le_bytes([b[12], b[13], b[14], b[15]]) as usize;
        let frequency = u32::from_le_bytes([b[16], b[17], b[18], b[19]]);
        let code = std::str::from_utf8(&codes[code_off..code_off + code_len]).unwrap_or("");
        let text = std::str::from_utf8(&texts[text_off..text_off + text_len]).unwrap_or("");
        (code, text, order, frequency)
    }

    fn to_owned_entries(&self) -> Vec<Entry> {
        let mut entries = Vec::with_capacity(self.len);
        for i in 0..self.len {
            let (code, text, order, frequency) = self.row(i);
            entries.push(Entry {
                code: code.to_owned(),
                order,
                text: text.to_owned(),
                frequency,
            });
        }
        entries
    }

    fn full_codes(&self) -> &BTreeMap<char, String> {
        self.full_codes.get_or_init(|| {
            let mut codes: BTreeMap<char, String> = BTreeMap::new();
            for i in 0..self.len {
                let (code, text, _, _) = self.row(i);
                let mut chars = text.chars();
                if let Some(ch) = chars.next()
                    && chars.next().is_none()
                    && codes.get(&ch).is_none_or(|c| c.len() < code.len())
                {
                    codes.insert(ch, code.to_owned());
                }
            }
            codes
        })
    }
}

/// 形码码表。词目按 `(编码, 词频降序)` 排好，同前缀的是一段连续区间。
#[derive(Debug, Clone)]
pub struct CodeTable {
    entries: Vec<Entry>,
    mapped: Option<MappedCodeTable>,
    total_frequency: u64,
    full_code_len: usize,
    next_order: usize,
    full_codes: BTreeMap<char, String>,
    extra_keys: u128,
}

impl Default for CodeTable {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            mapped: None,
            total_frequency: 0,
            full_code_len: 0,
            next_order: 0,
            full_codes: BTreeMap::new(),
            extra_keys: 0,
        }
    }
}

/// 形码编码合法字符：ASCII 可打印非数字字符（支持 `a-z` 及 `` ` ``、`;`、`/`、`\` 等符号键）。
pub fn is_valid_code_char(c: char) -> bool {
    c.is_ascii_graphic() && !c.is_ascii_digit()
}

fn extra_keys_mask<'a>(codes: impl Iterator<Item = &'a str>) -> u128 {
    let mut mask = 0u128;
    for code in codes {
        for b in code.bytes() {
            if b < 128 && !b.is_ascii_alphabetic() {
                mask |= 1u128 << b;
            }
        }
    }
    mask
}

impl CodeTable {
    pub fn parse(source: &str) -> Result<Self, DictionaryError> {
        let mut entries: Vec<Entry> = Vec::new();
        let mut untypable = 0usize;
        for (index, raw) in source.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let number = index + 1;
            let mut fields = line.split('\t');
            let text = fields
                .next()
                .filter(|s| !s.is_empty())
                .ok_or(DictionaryError::Line {
                    line: number,
                    reason: "missing word",
                })?;
            let code = fields
                .next()
                .filter(|s| !s.is_empty())
                .ok_or(DictionaryError::Line {
                    line: number,
                    reason: "missing code",
                })?;
            let frequency = fields
                .next()
                .map(|s| s.trim().parse::<u32>())
                .transpose()
                .map_err(|_| DictionaryError::Line {
                    line: number,
                    reason: "frequency is not a non-negative integer",
                })?
                .unwrap_or(1);
            // 支持 26 字母及扩展符号编码键（如 `` ` ``、`;`、`/`、`\`）；数字与非 ASCII 字符跳过
            if !code.chars().all(is_valid_code_char) {
                untypable += 1;
                continue;
            }
            entries.push(Entry {
                code: code.to_ascii_lowercase(),
                order: index,
                text: text.to_owned(),
                frequency,
            });
        }
        sort_and_dedup(&mut entries);
        let total_frequency = entries.iter().map(|e| u64::from(e.frequency)).sum();
        let full_code_len = most_common_len(&entries);
        let next_order = entries
            .iter()
            .map(|entry| entry.order)
            .max()
            .map_or(0, |order| order + 1);
        if untypable > 0 {
            tracing::warn!(untypable, "code table rows with non-letter codes skipped");
        }
        tracing::debug!(entries = entries.len(), full_code_len, "code table loaded");
        let extra_keys = extra_keys_mask(entries.iter().map(|e| e.code.as_str()));
        Ok(Self {
            full_codes: full_codes(&entries),
            entries,
            mapped: None,
            total_frequency,
            full_code_len,
            next_order,
            extra_keys,
        })
    }

    fn materialize_owned(&mut self) {
        if let Some(mapped) = self.mapped.take() {
            self.entries = mapped.to_owned_entries();
            self.full_codes = mapped.full_codes().clone();
        }
    }

    /// 按文件内容选加载方式：`.ym/.qj` 优先走紧凑二进制索引 `mmap`，缺失时回退解析 `TEXT`。
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self, DictionaryError> {
        let path = path.as_ref();
        if Container::is_qj(path) {
            let container = Arc::new(Container::open(path, Kind::CodeTable)?);
            if let Some(mapped) = MappedCodeTable::open(Arc::clone(&container)) {
                return Ok(Self {
                    entries: Vec::new(),
                    total_frequency: mapped.total_frequency,
                    full_code_len: mapped.full_code_len,
                    next_order: mapped.next_order,
                    full_codes: BTreeMap::new(),
                    extra_keys: mapped.extra_keys,
                    mapped: Some(mapped),
                });
            }
            Self::parse(&container.text(TEXT_TAG)?)
        } else {
            Self::parse(&std::fs::read_to_string(path)?)
        }
    }

    /// 返回编码及其在原表中的行号（从 1 起），供上层按方案规则检查。
    pub fn codes_with_lines(&self) -> impl Iterator<Item = (usize, &str)> {
        (0..self.len()).map(|i| {
            let (code, _, order, _) = self.row_at(i);
            (order + 1, code)
        })
    }

    /// 写成 `.ym`/`.qj`：写入紧凑二进制索引分节供运行时零堆分配 `mmap` 直查（同步保留 `metadata.entries`）。
    pub fn write_qj(&self, path: &Path, metadata: &Metadata) -> Result<(), DictionaryError> {
        let len = self.len();
        let mut crow = Vec::with_capacity(len * ROW_BYTES);
        let mut cods = Vec::with_capacity(len * 4);
        let mut txts = Vec::with_capacity(len * 6);
        for i in 0..len {
            let (code, text, order, frequency) = self.row_at(i);
            let cb = code.as_bytes();
            let tb = text.as_bytes();
            let (Ok(code_off), Ok(text_off), Ok(code_len), Ok(text_len), Ok(order_u32)) = (
                u32::try_from(cods.len()),
                u32::try_from(txts.len()),
                u16::try_from(cb.len()),
                u16::try_from(tb.len()),
                u32::try_from(order),
            ) else {
                continue;
            };
            cods.extend_from_slice(cb);
            txts.extend_from_slice(tb);
            crow.extend_from_slice(&code_off.to_le_bytes());
            crow.extend_from_slice(&text_off.to_le_bytes());
            crow.extend_from_slice(&code_len.to_le_bytes());
            crow.extend_from_slice(&text_len.to_le_bytes());
            crow.extend_from_slice(&order_u32.to_le_bytes());
            crow.extend_from_slice(&frequency.to_le_bytes());
        }
        let mut cinf = [0u8; CINF_BYTES];
        cinf[0..8].copy_from_slice(&self.total_frequency.to_le_bytes());
        cinf[8..12].copy_from_slice(&(self.full_code_len as u32).to_le_bytes());
        cinf[12..16].copy_from_slice(&(self.next_order as u32).to_le_bytes());
        cinf[16..32].copy_from_slice(&self.extra_keys.to_le_bytes());
        let metadata = Metadata {
            entries: len as u64,
            ..metadata.clone()
        };
        Writer::new(Kind::CodeTable, &metadata)?
            .section(CINF_TAG, &cinf)
            .section(CROW_TAG, &crow)
            .section(CODS_TAG, &cods)
            .section(TXTS_TAG, &txts)
            .write_to(path)?;
        Ok(())
    }

    #[inline]
    fn row_at(&self, idx: usize) -> (&str, &str, usize, u32) {
        if let Some(mapped) = &self.mapped {
            mapped.row(idx)
        } else {
            let e = &self.entries[idx];
            (e.code.as_str(), e.text.as_str(), e.order, e.frequency)
        }
    }

    /// 把用户的形码词库并进来。满码长度仍按原表算：几条自造词不该改掉方案的码长。
    pub fn merge(&mut self, mut other: CodeTable) {
        self.materialize_owned();
        other.materialize_owned();
        if self.entries.is_empty() {
            self.full_code_len = other.full_code_len;
        }
        let order_offset = self.next_order;
        self.entries
            .extend(other.entries.into_iter().map(|mut entry| {
                entry.order += order_offset;
                entry
            }));
        self.next_order += other.next_order;
        sort_and_dedup(&mut self.entries);
        self.total_frequency = self.entries.iter().map(|e| u64::from(e.frequency)).sum();
        self.full_codes = full_codes(&self.entries);
        self.extra_keys |= other.extra_keys;
    }

    /// 该非字母符号键（如 `` ` ``、`;`、`/`、`\`）是否参与本码表的编码。
    pub fn has_extra_key(&self, c: char) -> bool {
        let code = c as u32;
        code < 128 && !c.is_ascii_alphabetic() && (self.extra_keys & (1u128 << code)) != 0
    }

    /// 字符 `c` 是否属于本码表的合法输入键（`a-z` 或本表声明用到的扩展符号键）。
    pub fn accepts_key(&self, c: char) -> bool {
        c.is_ascii_lowercase() || self.has_extra_key(c)
    }

    /// 单字最长编码；同长时按码表排序取第一条，不用用户敲入的简码取词码。
    pub fn full_code(&self, character: char) -> Option<&str> {
        if let Some(mapped) = &self.mapped {
            mapped.full_codes().get(&character).map(String::as_str)
        } else {
            self.full_codes.get(&character).map(String::as_str)
        }
    }

    /// 插入新组词，不重排整张表或改变单字简码顺序；相同词码已存在时不重复插入。
    pub fn insert_phrase(&mut self, text: &str, code: &str, frequency: u32) -> bool {
        if !(2..=10).contains(&text.chars().count())
            || code.is_empty()
            || !code
                .chars()
                .all(|character| is_valid_code_char(character) && !character.is_ascii_uppercase())
        {
            return false;
        }
        self.materialize_owned();
        self.extra_keys |= extra_keys_mask(std::iter::once(code));
        let start = self
            .entries
            .partition_point(|entry| entry.code.as_str() < code);
        let end = self
            .entries
            .partition_point(|entry| entry.code.as_str() <= code);
        if self.entries[start..end]
            .iter()
            .any(|entry| entry.text == text)
        {
            return false;
        }
        let offset = self.entries[start..end].partition_point(|entry| {
            entry.frequency > frequency
                || (entry.frequency == frequency && entry.text.as_str() < text)
        });
        self.entries.insert(
            start + offset,
            Entry {
                code: code.to_owned(),
                order: self.next_order,
                text: text.to_owned(),
                frequency,
            },
        );
        self.next_order += 1;
        self.total_frequency += u64::from(frequency);
        true
    }

    /// 编码正好等于输入，或输入是它的前缀的词，最多 `limit` 条。
    ///
    /// 编码与输入相等（这个词打全了）的排在最前；单字母精确码按码表行序，其余按词频降序。
    /// `limit` 之后的不返回。
    /// 单字母输入（`g`，一级简码）的前缀区间有上万条，所以先按 `limit` 线性选出前面一段再排序，
    /// 不是把整个区间排完再截断——`lookup` 在每次按键的路径上。
    pub fn lookup(&self, code: &str, limit: usize) -> Vec<Match<'_>> {
        if code.is_empty() || limit == 0 {
            return Vec::new();
        }
        type Row<'a> = (&'a str, &'a str, usize, u32);
        let order = |a: &Row<'_>, b: &Row<'_>| {
            (b.0 == code)
                .cmp(&(a.0 == code))
                .then_with(|| {
                    if code.len() == 1 && a.0 == code && b.0 == code {
                        a.2.cmp(&b.2)
                    } else {
                        b.3.cmp(&a.3)
                    }
                })
                .then_with(|| a.0.cmp(b.0))
                .then_with(|| a.1.cmp(b.1))
        };
        let total = self.len();
        let mut lo = 0usize;
        let mut hi = total;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.row_at(mid).0 < code {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let mut hits: Vec<Row<'_>> = (lo..total)
            .map(|i| self.row_at(i))
            .take_while(|row| row.0.starts_with(code))
            .collect();
        if hits.len() > limit {
            hits.select_nth_unstable_by(limit, order);
            hits.truncate(limit);
        }
        hits.sort_by(order);
        hits.into_iter()
            .map(|(row_code, row_text, _, freq)| Match {
                text: row_text,
                pinyin: row_code,
                frequency: freq,
                reading_total: 0,
                tones: Tones::default(),
                secondary: false,
                exact: row_code == code,
            })
            .collect()
    }

    /// 全部词频之和。
    pub fn total_frequency(&self) -> u64 {
        self.total_frequency
    }

    /// 满码的字母数（最常见的编码长度）；空表为 0。
    pub fn full_code_len(&self) -> usize {
        self.full_code_len
    }

    pub fn len(&self) -> usize {
        if let Some(mapped) = &self.mapped {
            mapped.len
        } else {
            self.entries.len()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn full_codes(entries: &[Entry]) -> BTreeMap<char, String> {
    let mut codes: BTreeMap<char, String> = BTreeMap::new();
    for entry in entries {
        let mut chars = entry.text.chars();
        if let Some(character) = chars.next()
            && chars.next().is_none()
            && codes
                .get(&character)
                .is_none_or(|code| code.len() < entry.code.len())
        {
            codes.insert(character, entry.code.clone());
        }
    }
    codes
}

/// 按 `(编码, 词频降序)` 排好；同一个词记了两遍（不同码表版本合并、自造词与原表重了）留词频高的那条，排完序就是靠前的那条。
fn sort_and_dedup(entries: &mut Vec<Entry>) {
    entries.sort_by(|a, b| {
        a.code
            .cmp(&b.code)
            .then_with(|| b.frequency.cmp(&a.frequency))
            .then_with(|| a.text.cmp(&b.text))
    });
    entries.dedup_by(|a, b| a.code == b.code && a.text == b.text);
}

/// 最常见的编码长度，一样多时取长的。
fn most_common_len(entries: &[Entry]) -> usize {
    let mut counts: Vec<usize> = Vec::new();
    for entry in entries {
        let len = entry.code.len();
        if counts.len() <= len {
            counts.resize(len + 1, 0);
        }
        counts[len] += 1;
    }
    counts
        .iter()
        .enumerate()
        .max_by_key(|&(len, count)| (*count, len))
        .map_or(0, |(len, _)| len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserts_phrases_without_changing_shortcut_order_or_duplicates() {
        let mut table = CodeTable::parse("甲\ta\t1\n乙\ta\t100\n甲\tabcd\t10\n").unwrap();
        assert!(table.insert_phrase("甲乙", "abef", 100));
        assert!(!table.insert_phrase("甲乙", "abef", 100));
        assert!(!table.insert_phrase("甲", "x", 100));
        assert_eq!(
            table
                .lookup("a", 3)
                .iter()
                .map(|hit| hit.text)
                .collect::<Vec<_>>(),
            ["甲", "乙", "甲乙"]
        );
        assert_eq!(table.full_code('甲'), Some("abcd"));
        assert_eq!(table.total_frequency(), 211);
    }

    #[test]
    fn looks_up_by_prefix_and_prefers_the_exact_code() {
        let table =
            CodeTable::parse("开发\tgant\t900\n开\tga\t5000\n一\tggll\t100000\n个\twhj\t8000\n")
                .unwrap();
        // 打全了的编码排在前缀命中的词前面，哪怕前缀词词频更高
        let hits = table.lookup("ga", 10);
        assert_eq!(
            hits.iter().map(|h| (h.text, h.exact)).collect::<Vec<_>>(),
            [("开", true), ("开发", false)]
        );
        // 没打全的编码只按词频
        let hits = table.lookup("g", 10);
        assert_eq!(
            hits.iter().map(|h| h.text).collect::<Vec<_>>(),
            ["一", "开", "开发"]
        );
        assert!(hits.iter().all(|h| !h.exact));
        assert!(table.lookup("zzz", 10).is_empty());
        assert!(table.lookup("", 10).is_empty());
        assert!(table.lookup("ga", 0).is_empty());
    }

    #[test]
    fn truncates_to_the_limit_keeping_the_best() {
        // 命中条数多于 limit 时先线性选一段再排，结果要与整体排序的前几条一致
        let table =
            CodeTable::parse("甲\tgaa\t10\n乙\tgab\t50\n丙\tgac\t30\n丁\tgad\t40\n戊\tgae\t20\n")
                .unwrap();
        assert_eq!(
            table
                .lookup("ga", 3)
                .iter()
                .map(|h| h.text)
                .collect::<Vec<_>>(),
            ["乙", "丁", "丙"]
        );
        assert_eq!(table.lookup("ga", 9).len(), 5);
        assert_eq!(table.lookup("ga", 5).len(), 5);
    }

    #[test]
    fn single_letter_codes_follow_table_order_before_frequency() {
        let table =
            CodeTable::parse("首选\tg\t1\n次选\tg\t999999\n前缀词\tga\t1000000\n第三\tg\t10\n")
                .unwrap();
        assert_eq!(
            table
                .lookup("g", 2)
                .iter()
                .map(|hit| hit.text)
                .collect::<Vec<_>>(),
            ["首选", "次选"]
        );
        assert_eq!(
            table
                .lookup("g", 10)
                .iter()
                .map(|hit| hit.text)
                .collect::<Vec<_>>(),
            ["首选", "次选", "第三", "前缀词"]
        );
    }

    #[test]
    fn keeps_the_highest_frequency_of_a_duplicated_entry() {
        let table = CodeTable::parse("开发\tgant\t900\n开发\tgant\t3000\n").unwrap();
        assert_eq!(table.len(), 1);
        assert_eq!(table.lookup("gant", 10)[0].frequency, 3000);
    }

    #[test]
    fn merges_user_words_into_the_table() {
        let mut table = CodeTable::parse("一\tggll\t100000\n开发\tgant\t900\n").unwrap();
        table.merge(CodeTable::parse("逸码\tgetu\t1\n开发\tgant\t5\n小青\tihge\t1\n").unwrap());
        assert_eq!(table.len(), 4);
        assert_eq!(table.lookup("getu", 10)[0].text, "逸码");
        assert_eq!(table.lookup("gant", 10)[0].frequency, 900);
        assert_eq!(table.total_frequency(), 100000 + 900 + 1 + 1);
        assert_eq!(table.full_code_len(), 4);
    }

    #[test]
    fn merged_single_letter_codes_follow_the_combined_table_order() {
        let mut table = CodeTable::parse("主表\tg\t1\n").unwrap();
        table.merge(CodeTable::parse("追加\tg\t999999\n").unwrap());
        assert_eq!(
            table
                .lookup("g", 10)
                .iter()
                .map(|hit| hit.text)
                .collect::<Vec<_>>(),
            ["主表", "追加"]
        );
    }

    #[test]
    fn rejects_lines_without_a_code() {
        assert!(CodeTable::parse("开发\n").is_err());
        assert!(CodeTable::parse("开发\tgant\t不是数字\n").is_err());
    }

    #[test]
    fn accepts_extended_symbol_keys_and_skips_digits() {
        let table =
            CodeTable::parse("开\tga\t5000\n逗\tg;\t10\n斜\t`/\\,.\t20\n数\tg1\t30\n").unwrap();
        assert_eq!(table.len(), 3);
        for ch in ['`', ';', '/', '\\', ',', '.'] {
            assert!(table.has_extra_key(ch), "missing extra key {ch}");
            assert!(table.accepts_key(ch));
        }
        assert!(!table.has_extra_key('a'));
        assert!(!table.accepts_key('1'));
        assert_eq!(table.lookup("`/\\,.", 5)[0].text, "斜");
    }

    #[test]
    fn the_full_code_is_the_most_common_length_not_the_longest() {
        let table =
            CodeTable::parse("开\tga\t5000\n一\tggll\t100000\n中国\tkhlg\t9000\nTF卡\tttfhh\t1\n")
                .unwrap();
        assert_eq!(table.full_code_len(), 4);
        let table = CodeTable::parse("开\tga\t5000\n一\tggll\t100000\n").unwrap();
        assert_eq!(table.full_code_len(), 4);
        assert_eq!(CodeTable::default().full_code_len(), 0);
    }

    #[test]
    fn normalizes_codes_to_lowercase() {
        let table = CodeTable::parse("开\tGA\t5000\n").unwrap();
        assert_eq!(table.lookup("ga", 10)[0].text, "开");
    }

    /// 随包五笔是 `.qj`：打包后单码的行序、词频与满码长度都不变。
    #[test]
    fn qj_round_trip_keeps_order_and_frequency() {
        let dir = std::env::temp_dir().join(format!("yima-code-table-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wubi86.qj");
        let table =
            CodeTable::parse("工\ta\t100\n戈\ta\t900\n开发\tgant\t9000\n一\tggll\t50\n").unwrap();
        table.write_qj(&path, &Metadata::default()).unwrap();
        let packed = CodeTable::from_path(&path).unwrap();
        let texts = |table: &CodeTable, code: &str| {
            table
                .lookup(code, 5)
                .into_iter()
                .map(|m| m.text.to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(&packed, "a"), texts(&table, "a"));
        assert_eq!(texts(&packed, "gan"), ["开发"]);
        assert_eq!(packed.total_frequency(), table.total_frequency());
        assert_eq!(packed.full_code_len(), table.full_code_len());
        drop(packed);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
