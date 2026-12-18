//! 万象式统一多路反查词典与紧凑二进制缓存（`.ymrev`）：
//! 原生支持 Rime `.dict.yaml`（含 `import_tables`）及 `ym_reverse.dict.yaml` 四类编码段：
//! 1. 希腊字母/符号（`α\talpha`）；
//! 2. 部件拆字（`是\tri'zou'0`、`𲛊\tnü'chong'~`，支持 `'` 分隔与连打，优先级按 `0>9..7>常见字>~`）；
//! 3. 五笔画（`是\tSZHHHSHPN`，大小写不敏感前缀匹配）；
//! 4. 五元音/四角形码反查（`的\tIIUUV`，大小写不敏感前缀匹配）。
//!
//! 编译产物 `.ymrev` 集中存入 `user/reverse/`，加载仅占约 12 MB（39.5 万条零堆分配结构），删除源文件仍可独立运行。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

/// 二进制魔数：`YMREV001`。
const REV_BIN_MAGIC: &[u8; 8] = b"YMREV001";
const HEADER_SIZE: usize = 32;
const ENTRY_SIZE: usize = 14;
const MAX_REV_BIN_BYTES: u64 = 64 * 1024 * 1024;

/// 反查词条分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum ReverseCategory {
    /// 部件拆字 / 希腊字母（默认 ``"`"`` 引导）。
    Chaizi = 0,
    /// 独立笔画（默认 ``"`b"`` 引导 `hspzn`）。
    Stroke = 1,
    /// 通用形码反查段（如 `AEIOUV` / 五笔 / 四角，默认 ``"`x"`` 引导）。
    ShapeCode = 2,
    /// 独立拼音反查（默认 ``"`y"`` 引导，同时支持全拼与构字部件反查；仅运行时路由，不落盘进 `.ymrev`）。
    StandalonePinyin = 3,
}

impl ReverseCategory {
    #[allow(dead_code)]
    fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Chaizi),
            1 => Some(Self::Stroke),
            2 => Some(Self::ShapeCode),
            _ => None,
        }
    }
}

/// 引擎运行时多路反查配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReverseSettings {
    pub enabled: bool,
    pub chaizi_prefix: String,
    pub stroke_prefix: String,
    pub shape_prefix: String,
    pub standalone_pinyin_prefix: String,
    pub pinyin_prefix: String,
    pub show_main_code: bool,
    pub show_toned_pinyin: bool,
}

impl Default for ReverseSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            chaizi_prefix: "`".to_owned(),
            stroke_prefix: "`b".to_owned(),
            shape_prefix: "`x".to_owned(),
            standalone_pinyin_prefix: "`y".to_owned(),
            pinyin_prefix: "z".to_owned(),
            show_main_code: true,
            show_toned_pinyin: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RevEntry {
    key_off: u32,
    text_off: u32,
    key_len: u16,
    text_len: u16,
    cat: u8,
    rank: u8,
}

#[derive(Clone)]
enum RevStorage {
    Owned {
        entries: Vec<RevEntry>,
        blob: Vec<u8>,
    },
    Mmap {
        map: Arc<memmap2::Mmap>,
        count: usize,
        blob_start: usize,
        blob_end: usize,
    },
}

impl Default for RevStorage {
    fn default() -> Self {
        Self::Owned {
            entries: Vec::new(),
            blob: Vec::new(),
        }
    }
}

/// 紧凑内存布局的反查索引表（`.ymrev` 直接 `mmap` 零拷贝访问，二分前缀查询 < 1ms）。
#[derive(Clone, Default)]
pub struct ReverseTable {
    storage: RevStorage,
    pub source_size: u64,
    pub source_mtime_secs: u64,
}

impl std::fmt::Debug for ReverseTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReverseTable")
            .field("len", &self.len())
            .field("source_size", &self.source_size)
            .field("source_mtime_secs", &self.source_mtime_secs)
            .finish()
    }
}

impl ReverseTable {
    pub fn len(&self) -> usize {
        match &self.storage {
            RevStorage::Owned { entries, .. } => entries.len(),
            RevStorage::Mmap { count, .. } => *count,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn entry_at(&self, index: usize) -> RevEntry {
        match &self.storage {
            RevStorage::Owned { entries, .. } => entries[index],
            RevStorage::Mmap { map, .. } => {
                let pos = HEADER_SIZE + index * ENTRY_SIZE;
                RevEntry {
                    key_off: u32::from_le_bytes([map[pos], map[pos + 1], map[pos + 2], map[pos + 3]]),
                    text_off: u32::from_le_bytes([map[pos + 4], map[pos + 5], map[pos + 6], map[pos + 7]]),
                    key_len: u16::from_le_bytes([map[pos + 8], map[pos + 9]]),
                    text_len: u16::from_le_bytes([map[pos + 10], map[pos + 11]]),
                    cat: map[pos + 12],
                    rank: map[pos + 13],
                }
            }
        }
    }

    fn blob_slice(&self) -> &[u8] {
        match &self.storage {
            RevStorage::Owned { blob, .. } => blob,
            RevStorage::Mmap {
                map,
                blob_start,
                blob_end,
                ..
            } => &map[*blob_start..*blob_end],
        }
    }

    fn key_of(&self, e: &RevEntry) -> &str {
        let blob = self.blob_slice();
        let s = e.key_off as usize;
        let Some(end) = s.checked_add(e.key_len as usize) else {
            return "";
        };
        blob.get(s..end)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .unwrap_or("")
    }

    fn text_of(&self, e: &RevEntry) -> &str {
        let blob = self.blob_slice();
        let s = e.text_off as usize;
        let Some(end) = s.checked_add(e.text_len as usize) else {
            return "";
        };
        blob.get(s..end)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .unwrap_or("")
    }

    fn partition_point_cat_key(&self, cat: u8, query: &str) -> usize {
        let mut lo = 0usize;
        let mut hi = self.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let e = self.entry_at(mid);
            if e.cat < cat || (e.cat == cat && self.key_of(&e) < query) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// 按分类与前缀查找候选，精确匹配优先、其次按短前缀与字集优先级（`0..9 < 常见 < ~`）去重返回。
    pub fn lookup(&self, category: ReverseCategory, raw_query: &str, limit: usize) -> Vec<String> {
        let query = normalize_query(category, raw_query);
        if query.is_empty() || self.is_empty() || limit == 0 {
            return Vec::new();
        }
        let cat = category as u8;
        let start = self.partition_point_cat_key(cat, query.as_str());
        let mut exact_hits: Vec<(u8, &str)> = Vec::new();
        let mut prefix_hits: Vec<(u8, usize, &str)> = Vec::new();
        let total = self.len();
        for idx in start..total {
            let e = self.entry_at(idx);
            if e.cat != cat {
                break;
            }
            let key = self.key_of(&e);
            if !key.starts_with(&query) {
                break;
            }
            let text = self.text_of(&e);
            if key.len() == query.len() {
                exact_hits.push((e.rank, text));
            } else if prefix_hits.len() < limit * 8 {
                prefix_hits.push((e.rank, key.len(), text));
            }
        }
        exact_hits.sort_by_key(|(rank, _)| *rank);
        prefix_hits.sort_by_key(|(rank, len, _)| (*len, *rank));

        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(limit.min(32));
        for (_, text) in exact_hits {
            if seen.insert(text) {
                out.push(text.to_owned());
                if out.len() >= limit {
                    return out;
                }
            }
        }
        for (_, _, text) in prefix_hits {
            if seen.insert(text) {
                out.push(text.to_owned());
                if out.len() >= limit {
                    return out;
                }
            }
        }
        out
    }

    pub fn has_match(&self, category: ReverseCategory, raw_query: &str) -> bool {
        !self.lookup(category, raw_query, 1).is_empty()
    }

    /// 从 `.dict.yaml` / `.tsv` / `.txt` 解析构建（支持 `import_tables:` 递归合表）。
    pub fn from_source_path(path: &Path) -> Result<Self, String> {
        let mut visited = HashSet::new();
        let mut raw_records: Vec<(ReverseCategory, u8, String, String)> = Vec::new();
        parse_dict_recursive(path, &mut visited, &mut raw_records)?;
        if raw_records.is_empty() {
            return Err("未解析到任何有效反查词条".to_owned());
        }
        let meta = std::fs::metadata(path).ok();
        let source_size = meta.as_ref().map_or(0, |m| m.len());
        let source_mtime_secs = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        Ok(Self::from_records(
            raw_records,
            source_size,
            source_mtime_secs,
        ))
    }

    /// 直接从文本内容解析（单测用）。
    pub fn parse_text(source: &str) -> Self {
        let mut raw_records = Vec::new();
        parse_dict_lines(source, &mut raw_records);
        Self::from_records(raw_records, 0, 0)
    }

    fn from_records(
        mut raw_records: Vec<(ReverseCategory, u8, String, String)>,
        source_size: u64,
        source_mtime_secs: u64,
    ) -> Self {
        raw_records.sort_by(|a, b| {
            (a.0 as u8)
                .cmp(&(b.0 as u8))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.3.cmp(&b.3))
        });
        raw_records.dedup_by(|a, b| a.0 == b.0 && a.2 == b.2 && a.3 == b.3);

        let mut entries = Vec::with_capacity(raw_records.len());
        let mut blob = Vec::with_capacity(raw_records.len() * 12);
        for (cat, rank, key, text) in raw_records {
            let kb = key.as_bytes();
            let tb = text.as_bytes();
            let (Ok(key_len), Ok(text_len)) = (u16::try_from(kb.len()), u16::try_from(tb.len()))
            else {
                continue;
            };
            let Ok(key_off) = u32::try_from(blob.len()) else {
                break;
            };
            blob.extend_from_slice(kb);
            let Ok(text_off) = u32::try_from(blob.len()) else {
                break;
            };
            blob.extend_from_slice(tb);
            entries.push(RevEntry {
                key_off,
                text_off,
                key_len,
                text_len,
                cat: cat as u8,
                rank,
            });
        }
        Self {
            storage: RevStorage::Owned { entries, blob },
            source_size,
            source_mtime_secs,
        }
    }

    pub fn save_bin(&self, dst: &Path) -> Result<(), String> {
        let len = self.len();
        let blob = self.blob_slice();
        let count = u32::try_from(len).map_err(|_| "反查词条数超出 u32 上限".to_owned())?;
        let blob_len = u32::try_from(blob.len()).map_err(|_| "反查文本池超出 u32 上限".to_owned())?;
        let total = HEADER_SIZE + len * ENTRY_SIZE + blob.len();
        let mut buf = Vec::with_capacity(total);
        buf.extend_from_slice(REV_BIN_MAGIC);
        buf.extend_from_slice(&self.source_size.to_le_bytes());
        buf.extend_from_slice(&self.source_mtime_secs.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&blob_len.to_le_bytes());
        for i in 0..len {
            let e = self.entry_at(i);
            buf.extend_from_slice(&e.key_off.to_le_bytes());
            buf.extend_from_slice(&e.text_off.to_le_bytes());
            buf.extend_from_slice(&e.key_len.to_le_bytes());
            buf.extend_from_slice(&e.text_len.to_le_bytes());
            buf.push(e.cat);
            buf.push(e.rank);
        }
        buf.extend_from_slice(blob);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = dst.with_extension("ymrev.tmp");
        std::fs::write(&tmp, &buf).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, dst).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })
    }

    pub fn load_bin(path: &Path) -> Option<Self> {
        let file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        if meta.len() < HEADER_SIZE as u64 || meta.len() > MAX_REV_BIN_BYTES {
            return None;
        }
        // SAFETY: 文件由原子换名写入且只读映射，头尾与偏移均在下方显式校验。
        let map = unsafe { memmap2::Mmap::map(&file).ok()? };
        if map.len() < HEADER_SIZE || &map[..8] != REV_BIN_MAGIC {
            return None;
        }
        let source_size = u64::from_le_bytes(map[8..16].try_into().ok()?);
        let source_mtime_secs = u64::from_le_bytes(map[16..24].try_into().ok()?);
        let count = u32::from_le_bytes(map[24..28].try_into().ok()?) as usize;
        let blob_len = u32::from_le_bytes(map[28..32].try_into().ok()?) as usize;
        let table_bytes = count.checked_mul(ENTRY_SIZE)?;
        let blob_start = HEADER_SIZE.checked_add(table_bytes)?;
        let blob_end = blob_start.checked_add(blob_len)?;
        if blob_end > map.len() {
            return None;
        }
        Some(Self {
            storage: RevStorage::Mmap {
                map: Arc::new(map),
                count,
                blob_start,
                blob_end,
            },
            source_size,
            source_mtime_secs,
        })
    }

    /// 判断 `.ymrev` 是否仍与源文件保持最新；源文件不存在时视为独立运行有效。
    pub fn matches_source_stamp(&self, src: &Path) -> bool {
        let Ok(meta) = std::fs::metadata(src) else {
            return true;
        };
        let size = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        self.source_size == size && self.source_mtime_secs == mtime
    }
}

/// 将 Rime `.dict.yaml` / `.tsv` 编译并保存到 `user/reverse/<name>.ymrev`，返回收录条数。
pub fn compile_reverse_to_bin(src: &Path, dst: &Path) -> Result<usize, String> {
    let table = ReverseTable::from_source_path(src)?;
    let count = table.len();
    table.save_bin(dst)?;
    Ok(count)
}

/// 增量加载或编译 `src` 到 `dst`（删除 `src` 后若 `dst` 存在仍可直接加载）。
pub fn load_or_compile_reverse(src: Option<&Path>, dst: &Path) -> Result<ReverseTable, String> {
    if let Some(cached) = ReverseTable::load_bin(dst) {
        if let Some(src_path) = src
            && src_path.is_file()
            && !cached.matches_source_stamp(src_path)
            && let Ok(rebuilt) = ReverseTable::from_source_path(src_path)
        {
            let _ = rebuilt.save_bin(dst);
            return Ok(rebuilt);
        }
        return Ok(cached);
    }
    let Some(src_path) = src else {
        return Err(format!("反查缓存与源文件均不存在：{}", dst.display()));
    };
    let table = ReverseTable::from_source_path(src_path)?;
    table.save_bin(dst)?;
    Ok(table)
}

fn parse_dict_recursive(
    path: &Path,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<(ReverseCategory, u8, String, String)>,
) -> Result<(), String> {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canon) {
        return Ok(());
    }
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("读取反查文件失败 {}: {e}", path.display()))?;
    let imports = extract_import_tables(&content);
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    for rel in imports {
        for candidate in [
            base_dir.join(&rel),
            base_dir.join(format!("{rel}.dict.yaml")),
            base_dir.join(format!("{rel}.yaml")),
        ] {
            if candidate.is_file() {
                parse_dict_recursive(&candidate, visited, out)?;
                break;
            }
        }
    }
    parse_dict_lines(&content, out);
    Ok(())
}

fn extract_import_tables(content: &str) -> Vec<String> {
    let text = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut in_header = false;
    let mut in_imports = false;
    let mut out = Vec::new();
    for line in text.lines() {
        let trim = line.trim();
        if trim == "---" {
            in_header = true;
            continue;
        }
        if trim == "..." {
            break;
        }
        if !in_header {
            continue;
        }
        if trim.starts_with("import_tables:") {
            in_imports = true;
            continue;
        }
        if in_imports {
            if let Some(item) = trim.strip_prefix("- ") {
                let item = item.trim().trim_matches('"').trim_matches('\'');
                if !item.is_empty() {
                    out.push(item.to_owned());
                }
            } else if !trim.is_empty() && !trim.starts_with('#') {
                in_imports = false;
            }
        }
    }
    out
}

fn parse_dict_lines(content: &str, out: &mut Vec<(ReverseCategory, u8, String, String)>) {
    let text = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut seen_header_start = false;
    let mut header_closed = false;
    for raw in text.lines() {
        let trim = raw.trim();
        if trim.is_empty() || trim.starts_with('#') {
            continue;
        }
        if !header_closed {
            if trim == "---" {
                seen_header_start = true;
                continue;
            }
            if trim == "..." {
                header_closed = true;
                continue;
            }
            if seen_header_start {
                continue;
            }
        }
        let mut cols = trim.split('\t');
        let Some(word) = cols.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(code) = cols.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        classify_and_push(word, code, out);
    }
}

fn classify_and_push(word: &str, code: &str, out: &mut Vec<(ReverseCategory, u8, String, String)>) {
    // 1. 笔画段（大写 HPSZN，如 SZHHHSHPN）
    if code.len() >= 2
        && code
            .bytes()
            .all(|b| matches!(b, b'H' | b'P' | b'S' | b'Z' | b'N'))
    {
        let rank = if is_common_bmp_cjk(word) { 5 } else { 20 };
        out.push((
            ReverseCategory::Stroke,
            rank,
            code.to_ascii_lowercase(),
            word.to_owned(),
        ));
        return;
    }
    // 2. 全大写形码段（如 AEIOUV 风格的 IIUUV / OOOUU）
    if code.bytes().all(|b| b.is_ascii_uppercase()) {
        let rank = if is_common_bmp_cjk(word) { 5 } else { 20 };
        out.push((
            ReverseCategory::ShapeCode,
            rank,
            code.to_ascii_lowercase(),
            word.to_owned(),
        ));
        return;
    }
    // 3. 部件拆字 / 希腊符号（支持 '0/'7/'8/'9/'~ 字集优先级标记及 ü->v 归一）
    let (body, rank) = if let Some(b) = code.strip_suffix("'0") {
        (b, 0u8)
    } else if let Some(b) = code.strip_suffix("'9") {
        (b, 1u8)
    } else if let Some(b) = code.strip_suffix("'8") {
        (b, 2u8)
    } else if let Some(b) = code.strip_suffix("'7") {
        (b, 3u8)
    } else if let Some(b) = code.strip_suffix("'~") {
        (b, 50u8)
    } else if code.len() > 2
        && code.as_bytes()[code.len() - 2] == b'\''
        && code.as_bytes()[code.len() - 1].is_ascii_digit()
    {
        (&code[..code.len() - 2], 4u8)
    } else {
        (code, if is_common_bmp_cjk(word) { 10 } else { 30 })
    };
    let normalized = normalize_query(ReverseCategory::Chaizi, body);
    if !normalized.is_empty() {
        out.push((ReverseCategory::Chaizi, rank, normalized, word.to_owned()));
    }
}

fn is_common_bmp_cjk(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn normalize_query(cat: ReverseCategory, raw: &str) -> String {
    match cat {
        ReverseCategory::Chaizi => raw
            .replace(['ü', 'Ü'], "v")
            .chars()
            .filter(|c| !matches!(c, '\'' | ' ' | '\t'))
            .map(|c| c.to_ascii_lowercase())
            .collect(),
        ReverseCategory::Stroke | ReverseCategory::ShapeCode | ReverseCategory::StandalonePinyin => raw
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect(),
    }
}

impl super::Engine {
    /// 设置多路反查运行时参数（前缀、是否回显主码/带调拼音）。
    pub fn set_reverse_settings(&mut self, settings: ReverseSettings) {
        self.reverse_cfg = settings;
    }

    /// 挂载编译后的 `.ymrev` 公共反查表集合（按配置/方案顺序）。
    pub fn set_reverse_tables(&mut self, tables: Vec<std::sync::Arc<ReverseTable>>) {
        self.reverse_tables = tables;
    }

    pub fn reverse_table_count(&self) -> usize {
        self.reverse_tables.len()
    }

    fn reverse_routes(&self) -> [(&str, ReverseCategory); 4] {
        [
            (&self.reverse_cfg.stroke_prefix, ReverseCategory::Stroke),
            (&self.reverse_cfg.shape_prefix, ReverseCategory::ShapeCode),
            (
                &self.reverse_cfg.standalone_pinyin_prefix,
                ReverseCategory::StandalonePinyin,
            ),
            (&self.reverse_cfg.chaizi_prefix, ReverseCategory::Chaizi),
        ]
    }

    fn route_usable(&self, pfx: &str, cat: ReverseCategory) -> bool {
        if pfx.is_empty() {
            return false;
        }
        if cat == ReverseCategory::Chaizi && matches!(pfx, "u" | "?") {
            return false;
        }
        true
    }

    /// 检测 `keys` 是否命中多路反查专用前缀（默认 `` ` `` / `` `b `` / `` `x `` / `` `y ``，最长前缀优先）。
    pub(in crate::engine) fn custom_reverse_route<'a>(
        &'a self,
        keys: &'a str,
    ) -> Option<(ReverseCategory, &'a str)> {
        if !self.reverse_cfg.enabled || self.zhuyin || self.has_custom_phrase() || keys.is_empty() {
            return None;
        }
        let mut routes = self.reverse_routes();
        routes.sort_by_key(|route| std::cmp::Reverse(route.0.len()));

        let avoid_lowercase = self.code_only() || self.shuangpin.is_some() || self.mixed();
        let shifted_u = (self.shuangpin.is_some() || self.mixed()) && keys.starts_with('U');

        for (pfx, cat) in routes {
            if !self.route_usable(pfx, cat) {
                continue;
            }
            if avoid_lowercase && pfx.bytes().next().is_some_and(|b| b.is_ascii_lowercase()) {
                if shifted_u
                    && let Some(rest_pfx) = pfx.strip_prefix('u')
                    && !rest_pfx.is_empty()
                    && let Some(body) = keys[1..].strip_prefix(rest_pfx)
                {
                    return Some((cat, body));
                }
                continue;
            }
            if let Some(body) = keys.strip_prefix(pfx) {
                return Some((cat, body));
            }
        }
        None
    }

    /// 空缓冲区时敲符号 `c` 是否可直接起手多路反查（如默认 `` ` ``）。
    pub fn reverse_accepts_start(&self, c: char) -> bool {
        if !self.reverse_cfg.enabled || self.zhuyin || self.has_custom_phrase() || c.is_ascii_alphanumeric() {
            return false;
        }
        self.reverse_routes()
            .into_iter()
            .any(|(pfx, cat)| self.route_usable(pfx, cat) && pfx.starts_with(c))
    }

    /// 缓冲区仅含刚敲下的反查起始标点（还没输入正文检索码），退回标点或继续跟字母分流用。
    pub fn bare_reverse_symbol(&self) -> Option<&str> {
        if !self.reverse_cfg.enabled || self.zhuyin || self.has_custom_phrase() {
            return None;
        }
        let text = self.composition.text();
        if text.is_empty() || !text.chars().all(|c| c.is_ascii_punctuation()) {
            return None;
        }
        let is_route_or_prefix = self.reverse_routes().into_iter().any(|(pfx, cat)| {
            self.route_usable(pfx, cat)
                && !pfx.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
                && (pfx == text || pfx.starts_with(text))
        });
        is_route_or_prefix.then_some(text)
    }

    /// 当前是否处在自定义多路反查上下文（含刚敲下 `` ` `` 或已输入 `` `b `` / `` `x `` / `` `y `` 等前缀）。
    pub fn in_custom_reverse(&self) -> bool {
        let text = self.composition.text();
        !text.is_empty()
            && (self.custom_reverse_route(text).is_some() || self.bare_reverse_symbol().is_some())
    }

    /// 处于反查前缀中时，下一键 `c` 是否应留在反查模式内继续检索。
    pub fn accepts_reverse_char(&self, c: char) -> bool {
        if c.is_ascii_alphabetic() {
            return true;
        }
        if c != '\'' {
            return false;
        }
        self.custom_reverse_route(self.composition.text())
            .is_some_and(|(_, body)| !body.is_empty())
    }

    /// 仅输入了反查前缀标点（如单敲 `` ` ``）又紧跟空格/其他标点时，清空缓冲并还原为标点输出。
    pub fn restore_bare_reverse_symbol(&mut self, english: bool) -> Option<String> {
        let raw = self.bare_reverse_symbol()?.to_owned();
        self.clear();
        let mut out = String::new();
        for ch in raw.chars() {
            if !english && let Some(mark) = self.punctuate(ch) {
                out.push_str(mark);
            } else {
                self.note_passthrough(ch);
                out.push(ch);
            }
        }
        Some(out)
    }

    /// 从公共 `.ymrev` 池中按分类检索并去重构造候选。
    pub(in crate::engine) fn external_reverse_candidates(
        &self,
        category: ReverseCategory,
        body: &str,
        limit: usize,
    ) -> Vec<crate::Candidate> {
        if !self.reverse_cfg.enabled
            || self.reverse_tables.is_empty()
            || body.is_empty()
            || limit == 0
        {
            return Vec::new();
        }
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for table in &self.reverse_tables {
            for text in table.lookup(category, body, limit) {
                if seen.insert(text.clone()) {
                    out.push(crate::Candidate {
                        text,
                        kind: crate::CandidateKind::Chinese,
                        syllables: Vec::new(),
                        reading: None,
                        translation: None,
                        aux_code: None,
                    });
                    if out.len() >= limit {
                        return out;
                    }
                }
            }
        }
        out
    }

    /// 双向回显：为反查中文候选补充当前主形码 / 辅码（`aux_code`）与单字带声调拼音（`reading`）。
    pub(in crate::engine) fn annotate_reverse_echo(&self, items: &mut [crate::Candidate]) {
        if !self.reverse_cfg.show_main_code && !self.reverse_cfg.show_toned_pinyin {
            return;
        }
        for cand in items {
            if cand.kind != crate::CandidateKind::Chinese {
                continue;
            }
            if self.reverse_cfg.show_main_code && cand.aux_code.is_none() {
                cand.aux_code = self
                    .code
                    .as_ref()
                    .and_then(|s| s.hint_code(&cand.text))
                    .or_else(|| {
                        self.aux_codes
                            .iter()
                            .find_map(|aux| aux.code_with_prefix(&cand.text, ""))
                            .map(|c| c.into_owned())
                    });
            }
            if self.reverse_cfg.show_toned_pinyin
                && cand.reading.is_none()
                && cand.text.chars().count() == 1
                && let Some(ch) = cand.text.chars().next()
            {
                cand.reading = crate::chaizi::reading_of(ch);
            }
        }
    }

    /// 执行专用反查路由（笔画 `ub` / 形码 `ux` / 自定义拆字前缀）查询并附带双向回显。
    pub(in crate::engine) fn query_reverse_category(
        &self,
        category: ReverseCategory,
        body: &str,
        scope: &str,
        rest: String,
        start: std::time::Instant,
    ) -> crate::Query {
        const REVERSE_LIMIT: usize = 20;
        let mut items = match category {
            ReverseCategory::StandalonePinyin => {
                let mut merged = Vec::new();
                if !body.is_empty() {
                    if let Ok(q) = self.query_phonetic_plain(body, rest.clone(), start) {
                        for cand in q.candidates.items {
                            if matches!(
                                cand.kind,
                                crate::CandidateKind::Chinese | crate::CandidateKind::Sentence
                            ) && !merged
                                .iter()
                                .any(|e: &crate::Candidate| e.text == cand.text)
                            {
                                merged.push(cand);
                                if merged.len() >= REVERSE_LIMIT {
                                    break;
                                }
                            }
                        }
                    }
                    let mut comp =
                        self.external_reverse_candidates(ReverseCategory::Chaizi, body, REVERSE_LIMIT);
                    if comp.is_empty() {
                        for hit in crate::chaizi::lookup(body, REVERSE_LIMIT) {
                            let text = hit.ch.to_string();
                            comp.push(crate::Candidate {
                                text,
                                kind: crate::CandidateKind::Chinese,
                                syllables: Vec::new(),
                                reading: crate::chaizi::reading_of(hit.ch),
                                translation: None,
                                aux_code: None,
                            });
                        }
                    }
                    for cand in comp {
                        if !merged.iter().any(|e| e.text == cand.text) {
                            merged.push(cand);
                            if merged.len() >= REVERSE_LIMIT * 2 {
                                break;
                            }
                        }
                    }
                }
                merged
            }
            ReverseCategory::Chaizi => {
                let mut hits = self.external_reverse_candidates(category, body, REVERSE_LIMIT);
                if hits.is_empty() && !body.is_empty() {
                    for hit in crate::chaizi::lookup(body, REVERSE_LIMIT) {
                        let text = hit.ch.to_string();
                        if !hits.iter().any(|c| c.text == text) {
                            hits.push(crate::Candidate {
                                text,
                                kind: crate::CandidateKind::Chinese,
                                syllables: Vec::new(),
                                reading: crate::chaizi::reading_of(hit.ch),
                                translation: None,
                                aux_code: None,
                            });
                        }
                    }
                }
                hits
            }
            ReverseCategory::Stroke => {
                let mut hits = self.external_reverse_candidates(category, body, REVERSE_LIMIT);
                if hits.is_empty() && !body.is_empty() {
                    let norm = normalize_query(ReverseCategory::Stroke, body);
                    if !norm.is_empty()
                        && norm
                            .bytes()
                            .all(|b| matches!(b, b'h' | b'p' | b's' | b'n' | b'z'))
                    {
                        for hit in crate::chaizi::lookup(&norm, REVERSE_LIMIT) {
                            if !hits.iter().any(|c| c.text == hit.ch.to_string()) {
                                hits.push(crate::Candidate {
                                    text: hit.ch.to_string(),
                                    kind: crate::CandidateKind::Chinese,
                                    syllables: Vec::new(),
                                    reading: crate::chaizi::reading_of(hit.ch),
                                    translation: None,
                                    aux_code: None,
                                });
                            }
                        }
                    }
                }
                hits
            }
            ReverseCategory::ShapeCode => self.external_reverse_candidates(category, body, REVERSE_LIMIT),
        };
        self.annotate_reverse_echo(&mut items);
        crate::Query {
            segmentations: Vec::new(),
            spelled: 0,
            candidates: crate::CandidateList { items },
            tail: scope.to_owned(),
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
            timings: crate::Timings {
                parse: std::time::Duration::ZERO,
                lookup: start.elapsed(),
                rank: std::time::Duration::ZERO,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ym_reverse_four_sections_and_runs_standalone_after_source_delete() {
        let sample = "\
# Rime dictionary
---
name: ym_reverse
version: \"LTS\"
sort: original
...
α\talpha
是\tyue'pi'0
是\tri'zou'0
𲛊\tnü'chong'~
𲛍\tnü'xiao'you'~
你\tren'er'9
她\tnu'ye'7
是\tSZHHHSHPN
的\tIIUUV
";
        let dir = std::env::temp_dir().join(format!("yima_rev_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("ym_reverse.dict.yaml");
        let bin = dir.join("reverse").join("ym_reverse.ymrev");
        std::fs::write(&src, sample).unwrap();

        let count = compile_reverse_to_bin(&src, &bin).unwrap();
        assert_eq!(count, 9);

        // 删除源文件后，.ymrev 仍可独立加载使用
        std::fs::remove_file(&src).unwrap();
        let table = load_or_compile_reverse(Some(&src), &bin).unwrap();
        assert_eq!(table.lookup(ReverseCategory::Chaizi, "alpha", 5), ["α"]);
        assert_eq!(table.lookup(ReverseCategory::Chaizi, "ri'zou", 5), ["是"]);
        assert_eq!(table.lookup(ReverseCategory::Chaizi, "rizou", 5), ["是"]);
        assert_eq!(table.lookup(ReverseCategory::Chaizi, "nvchong", 5), ["𲛊"]);
        assert_eq!(table.lookup(ReverseCategory::Chaizi, "nuye", 5), ["她"]);
        assert_eq!(table.lookup(ReverseCategory::Stroke, "szhhh", 5), ["是"]);
        assert_eq!(table.lookup(ReverseCategory::ShapeCode, "iiuuv", 5), ["的"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_routes_multi_reverse_lookup_and_echoes_code_and_pinyin() {
        use std::sync::Arc;
        use yima_dictionary::Dictionary;

        let dict = Dictionary::parse("是\tshi\t100\n的\tde\t100\n").unwrap();
        let mut engine = crate::Engine::new(dict);
        let rev = ReverseTable::parse_text("是\tri'zou'0\n是\tSZHHHSHPN\n的\tIIUUV\n");
        engine.set_reverse_tables(vec![Arc::new(rev)]);

        // 1. 笔画反查（默认 `b 前缀）+ 带调拼音回显
        engine.set_input("`bszhhh");
        let q_stroke = engine.query().unwrap();
        assert_eq!(q_stroke.candidates.items[0].text, "是");
        assert_eq!(q_stroke.candidates.items[0].reading.as_deref(), Some("shì"));

        // 2. 形码反查（默认 `x 前缀）
        engine.set_input("`xiiuuv");
        let q_shape = engine.query().unwrap();
        assert_eq!(q_shape.candidates.items[0].text, "的");
        assert_eq!(q_shape.candidates.items[0].reading.as_deref(), Some("de"));

        // 3. u 拆字合并外挂反查 + 带调拼音回显
        engine.set_input("urizou");
        let q_chaizi = engine.query().unwrap();
        assert!(q_chaizi.candidates.items.iter().any(|c| c.text == "是"));
        let shi = q_chaizi
            .candidates
            .items
            .iter()
            .find(|c| c.text == "是")
            .unwrap();
        assert_eq!(shi.reading.as_deref(), Some("shì"));
    }

    #[test]
    fn real_ym_reverse_compiles_into_portable_pool_if_present() {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = manifest_dir
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .unwrap_or(manifest_dir);
        let src = root.join("yima-portable/user/schemes/pinyin_simp/dicts/ym_reverse.dict.yaml");
        if !src.is_file() {
            return;
        }
        let dst = root.join("yima-portable/user/reverse/ym_reverse.ymrev");
        let count = compile_reverse_to_bin(&src, &dst).unwrap();
        assert!(count > 350_000, "unexpected count: {count}");
        let bytes = std::fs::metadata(&dst).unwrap().len();
        assert!(bytes < 25 * 1024 * 1024, "unexpected size: {bytes}");
        let table = ReverseTable::load_bin(&dst).unwrap();
        assert!(
            table
                .lookup(ReverseCategory::Chaizi, "alpha", 5)
                .contains(&"α".to_owned())
        );
        assert!(
            table
                .lookup(ReverseCategory::Chaizi, "ri'zou", 5)
                .contains(&"是".to_owned())
        );
        assert!(
            table
                .lookup(ReverseCategory::Stroke, "szhhhshpn", 5)
                .contains(&"是".to_owned())
        );
        assert!(
            table
                .lookup(ReverseCategory::ShapeCode, "oooui", 15)
                .contains(&"玆".to_owned())
        );
    }

    #[test]
    fn bundled_component_ymrev_and_six_route_reverse_work_across_modes() {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = manifest_dir
            .parent()
            .and_then(|p| p.parent())
            .expect("yima root");
        let comp = root.join("data/reverse/component.ymrev");
        let table = ReverseTable::load_bin(&comp).expect("component.ymrev must load");
        assert!(table.len() > 200_000);
        let hits = table.lookup(ReverseCategory::Chaizi, "ri'zou", 10);
        assert!(hits.contains(&"是".to_owned()), "hits={hits:?}");
        for text in &hits {
            assert!(
                text.chars()
                    .all(|c| !(('\u{E000}'..='\u{F8FF}').contains(&c)
                        || ('\u{F0000}'..='\u{10FFFF}').contains(&c))),
                "PUA leaked: {text:?}"
            );
        }

        let dict = yima_dictionary::Dictionary::parse("好\thao\t500\n").unwrap();
        let mut engine = crate::Engine::new(dict);
        engine.set_reverse_tables(vec![Arc::new(table)]);
        engine.set_reverse_settings(ReverseSettings::default());
        assert!(engine.reverse_accepts_start('`'));

        engine.set_input("`rizou");
        assert!(
            engine
                .query()
                .unwrap()
                .candidates
                .items
                .iter()
                .any(|c| c.text == "是")
        );

        engine.set_input("`yhao");
        let y_items: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert!(y_items.contains(&"好".to_owned()), "y_items={y_items:?}");

        engine.set_input("`yrizou");
        let y_comp: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert!(y_comp.contains(&"是".to_owned()), "y_comp={y_comp:?}");

        engine.set_reverse_settings(ReverseSettings {
            stroke_prefix: String::new(),
            ..ReverseSettings::default()
        });
        assert_eq!(engine.custom_reverse_route("`bh"), Some((ReverseCategory::Chaizi, "bh")));
    }
}
