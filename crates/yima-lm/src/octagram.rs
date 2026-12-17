//! Rime / 万象 Octagram（`.gram`）零拷贝内存映射语法模型读取器。
//!
//! 兼容标准 `librime-octagram` 二进制头（`Rime::Grammar/1.0` + Darts-clone Double-Array Trie）
//! 以及逸码精简表格式（`YIMAGRAM`），实现 [`yima_core::sentence::LanguageModel`]，
//! 并提供目录扫描与状态检测 [`OctagramStatus`] 供设置界面实时展示。

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use memmap2::Mmap;
use yima_core::sentence::LanguageModel;

use crate::LmError;

const RIME_GRAMMAR_PREFIX: &[u8] = b"Rime::Grammar/";
const YIMA_GRAM_MAGIC: &[u8; 8] = b"YIMAGRAM";
/// 万象 / Rime `.gram` 目录状态检测结果（用于设置界面实时状态显示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OctagramStatus {
    /// 未指定目录且默认目录无 `.gram` 文件。
    Unconfigured,
    /// 指定目录不存在。
    DirMissing(PathBuf),
    /// 目录存在但未找到 `.gram` 文件。
    NoGramFile(PathBuf),
    /// 已发现并校验通过的 `.gram` 模型文件。
    Ready {
        path: PathBuf,
        file_name: String,
        size_bytes: u64,
        format: String,
    },
    /// 已识别外部模型结构；未经参考计分验证，不作为引擎模型。
    Unverified {
        path: PathBuf,
        file_name: String,
        format: String,
    },
    /// 找到 `.gram` 文件但头部损坏或格式不兼容。
    Invalid { path: PathBuf, reason: String },
}

impl OctagramStatus {
    /// 面向设置界面的简洁中文状态文案。
    pub fn summary(&self) -> String {
        match self {
            Self::Unconfigured => {
                "未配置（可选择包含 wanxiang-lts-zh-hans.gram 的文件夹）".to_owned()
            }
            Self::DirMissing(p) => format!("目录不存在：{}", p.display()),
            Self::NoGramFile(p) => format!("目录内未找到 .gram 模型文件：{}", p.display()),
            Self::Ready {
                file_name,
                size_bytes,
                format,
                ..
            } => {
                let mb = *size_bytes as f64 / (1024.0 * 1024.0);
                format!("已就绪：{file_name}（{mb:.1} MB · {format}）")
            }
            Self::Unverified {
                file_name, format, ..
            } => {
                format!("已发现但未验证：{file_name}（{format}）；继续使用原模型")
            }
            Self::Invalid { path, reason } => {
                format!("模型无效（{}）：{reason}", path.display())
            }
        }
    }

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }
}

enum GramBackend {
    /// 标准 Rime/万象 `Rime::Grammar/1.0` Darts-clone Double-Array Trie（`u32` 单元数组字节区间）。
    RimeDoubleArray {
        trie_offset: usize,
        trie_units: usize,
    },
    /// 逸码测试/精简只读表：`[YIMAGRAM][u32 count][key_len:u16, key_bytes, log_prob:f32]...`
    YimaCompact { entries: Vec<(usize, usize, f32)> },
}

/// 零拷贝内存映射的 Rime / 万象 `.gram`（Octagram）语法模型。
pub struct OctagramModel {
    path: PathBuf,
    format: String,
    mmap: Mmap,
    backend: GramBackend,
}

impl std::fmt::Debug for OctagramModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OctagramModel")
            .field("path", &self.path)
            .field("format", &self.format)
            .field("bytes", &self.mmap.len())
            .finish()
    }
}

const RIME_STRONG_PENALTY: i64 = -120_000;
const RIME_WEAK_PENALTY: i64 = -240_000;
const RIME_MAX_SIDE: usize = 3;

impl OctagramModel {
    /// 扫描指定文件夹，寻找第一个 `.gram` 文件（优先文件名含 `wanxiang`）并返回状态。
    pub fn inspect_dir(dir: &Path) -> OctagramStatus {
        if dir.as_os_str().is_empty() {
            return OctagramStatus::Unconfigured;
        }
        if !dir.is_dir() {
            return OctagramStatus::DirMissing(dir.to_path_buf());
        }
        let Some(gram_path) = find_gram_in_dir(dir) else {
            return OctagramStatus::NoGramFile(dir.to_path_buf());
        };
        let size_bytes = std::fs::metadata(&gram_path).map_or(0, |m| m.len());
        let file_name = gram_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("model.gram")
            .to_owned();
        match Self::open(&gram_path) {
            Ok(model) if !model.can_score_runtime() => OctagramStatus::Unverified {
                path: gram_path,
                file_name,
                format: model.format,
            },
            Ok(model) => OctagramStatus::Ready {
                path: gram_path,
                file_name,
                size_bytes,
                format: model.format,
            },
            Err(err) => OctagramStatus::Invalid {
                path: gram_path,
                reason: err.to_string(),
            },
        }
    }

    /// 从目录自动发现并加载 `.gram` 模型。
    pub fn open_dir(dir: &Path) -> Result<Option<Self>, LmError> {
        let Some(path) = find_gram_in_dir(dir) else {
            return Ok(None);
        };
        Self::open(&path).map(Some)
    }

    /// 该模型是否可直接用于在线重排序评分。
    pub fn can_score_runtime(&self) -> bool {
        matches!(
            self.backend,
            GramBackend::YimaCompact { .. } | GramBackend::RimeDoubleArray { .. }
        )
    }

    /// 零拷贝映射一个 `.gram` 文件。
    pub fn open(path: &Path) -> Result<Self, LmError> {
        let file = File::open(path)?;
        let mmap = unsafe { Mmap::map(&file)? };
        if mmap.len() < 16 {
            return Err(LmError::Corrupt(".gram file too small"));
        }
        if &mmap[..8] == YIMA_GRAM_MAGIC {
            let entries = parse_yima_compact(&mmap)?;
            return Ok(Self {
                path: path.to_path_buf(),
                format: "YIMAGRAM/1.0".to_owned(),
                mmap,
                backend: GramBackend::YimaCompact { entries },
            });
        }
        if mmap.starts_with(RIME_GRAMMAR_PREFIX) {
            let header_end = mmap[..mmap.len().min(32)]
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(mmap.len().min(32));
            let format = String::from_utf8_lossy(&mmap[..header_end]).into_owned();
            if format != "Rime::Grammar/1.0" {
                return Err(LmError::Corrupt("unsupported Rime grammar format"));
            }
            let (trie_offset, trie_units) = locate_rime_double_array(&mmap)?;
            return Ok(Self {
                path: path.to_path_buf(),
                format,
                mmap,
                backend: GramBackend::RimeDoubleArray {
                    trie_offset,
                    trie_units,
                },
            });
        }
        Err(LmError::Corrupt(
            "unrecognized .gram header (expected Rime::Grammar/ or YIMAGRAM)",
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn format(&self) -> &str {
        &self.format
    }

    /// 查一条完整上下文键（如 `"今天天气"`、`"$今天"`）的自然对数概率 `ln P`。
    pub fn lookup_key(&self, key: &str) -> Option<f64> {
        match &self.backend {
            GramBackend::YimaCompact { entries } => {
                let target = key.as_bytes();
                entries
                    .binary_search_by(|&(off, len, _)| self.mmap[off..off + len].cmp(target))
                    .ok()
                    .map(|idx| f64::from(entries[idx].2))
            }
            GramBackend::RimeDoubleArray { .. } => None,
        }
    }

    /// 参考 librime-octagram 上下文滑窗对 `(context, word)` 打分；无任意前缀命中则返回 `None` 交给后备三元模型。
    fn score_rime_context(&self, context: &str, word: &str) -> Option<f64> {
        score_rime_context_with(context, word, |q| self.lookup_rime_raw(q))
    }

    /// 仅供和上游对拍：返回完整编码键的原始整数，不当成条件概率。
    pub fn lookup_rime_raw(&self, key: &str) -> Option<u32> {
        let GramBackend::RimeDoubleArray {
            trie_offset,
            trie_units,
        } = self.backend
        else {
            return None;
        };
        if key.is_empty() {
            return None;
        }
        let mut stack_buf = [0u8; 64];
        let encoded: &[u8] = match encode_rime_key_into(key, &mut stack_buf) {
            Some(len) => &stack_buf[..len],
            None => return None,
        };
        darts_exact_match(
            &self.mmap[trie_offset..trie_offset + trie_units * 4],
            encoded,
        )
    }
}

impl LanguageModel for OctagramModel {
    fn log_prob(&self, previous: Option<&str>, word: &str) -> Option<f64> {
        if matches!(self.backend, GramBackend::RimeDoubleArray { .. }) {
            return previous.and_then(|prev| self.score_rime_context(prev, word));
        }
        if let Some(prev) = previous {
            let mut key = String::with_capacity(prev.len() + word.len());
            key.push_str(prev);
            key.push_str(word);
            if let Some(lp) = self.lookup_key(&key) {
                return Some(lp);
            }
        } else {
            let mut bos = String::with_capacity(1 + word.len());
            bos.push('$');
            bos.push_str(word);
            if let Some(lp) = self.lookup_key(&bos) {
                return Some(lp);
            }
        }
        self.lookup_key(word)
    }

    fn log_prob_trigram(
        &self,
        earlier: Option<&str>,
        previous: Option<&str>,
        word: &str,
    ) -> Option<f64> {
        if matches!(self.backend, GramBackend::RimeDoubleArray { .. }) {
            return match (earlier, previous) {
                (Some(e), Some(p)) => {
                    let mut ctx_buf = [0u8; 64];
                    let ctx = if e.len() + p.len() <= ctx_buf.len() {
                        ctx_buf[..e.len()].copy_from_slice(e.as_bytes());
                        ctx_buf[e.len()..e.len() + p.len()].copy_from_slice(p.as_bytes());
                        let s = unsafe { std::str::from_utf8_unchecked(&ctx_buf[..e.len() + p.len()]) };
                        return self.score_rime_context(s, word);
                    } else {
                        let mut ctx = String::with_capacity(e.len() + p.len());
                        ctx.push_str(e);
                        ctx.push_str(p);
                        ctx
                    };
                    self.score_rime_context(&ctx, word)
                }
                (_, Some(p)) => self.score_rime_context(p, word),
                _ => None,
            };
        }
        if let (Some(e), Some(p)) = (earlier, previous) {
            let mut key = String::with_capacity(e.len() + p.len() + word.len());
            key.push_str(e);
            key.push_str(p);
            key.push_str(word);
            if let Some(lp) = self.lookup_key(&key) {
                return Some(lp);
            }
        }
        self.log_prob(previous, word)
    }
}

/// 联合语言模型：优先查经验证的 `YIMAGRAM`，未命中时回退至随包三元模型 [`crate::TrigramModel`]。
pub struct CompositeLanguageModel {
    octagram: Arc<OctagramModel>,
    fallback: Arc<crate::TrigramModel>,
}

impl CompositeLanguageModel {
    pub fn new(octagram: Arc<OctagramModel>, fallback: Arc<crate::TrigramModel>) -> Self {
        Self { octagram, fallback }
    }
}

impl LanguageModel for CompositeLanguageModel {
    fn successors(&self, previous: &str, limit: usize) -> Vec<String> {
        self.fallback.successors(previous, limit)
    }

    fn log_prob(&self, previous: Option<&str>, word: &str) -> Option<f64> {
        self.octagram
            .log_prob(previous, word)
            .or_else(|| self.fallback.log_prob(previous, word))
    }

    fn log_prob_trigram(
        &self,
        earlier: Option<&str>,
        previous: Option<&str>,
        word: &str,
    ) -> Option<f64> {
        self.octagram
            .log_prob_trigram(earlier, previous, word)
            .or_else(|| self.fallback.log_prob_trigram(earlier, previous, word))
    }

    fn lookup_word_id(&self, word: &str) -> Option<Option<u32>> {
        self.fallback.lookup_word_id(word)
    }

    fn trigram_history(
        &self,
        earlier: Option<u32>,
        previous: u32,
        at_sentence_second: bool,
    ) -> Option<u32> {
        self.fallback
            .trigram_history(earlier, previous, at_sentence_second)
    }

    fn log_prob_trigram_by_id(
        &self,
        has_previous: bool,
        at_sentence_second: bool,
        previous: Option<u32>,
        history: Option<u32>,
        word: Option<u32>,
    ) -> Option<f64> {
        self.fallback
            .log_prob_trigram_by_id(has_previous, at_sentence_second, previous, history, word)
    }

    fn log_prob_trigram_composite(
        &self,
        earlier: Option<&str>,
        previous: Option<&str>,
        word_str: &str,
        has_previous: bool,
        at_sentence_second: bool,
        previous_id: Option<u32>,
        history: Option<u32>,
        word_id: Option<u32>,
    ) -> Option<Option<f64>> {
        Some(
            self.octagram
                .log_prob_trigram(earlier, previous, word_str)
                .or_else(|| {
                    self.fallback.log_prob_trigram_by_id(
                        has_previous,
                        at_sentence_second,
                        previous_id,
                        history,
                        word_id,
                    )
                }),
        )
    }
}

fn score_rime_context_with(
    context: &str,
    word: &str,
    mut lookup: impl FnMut(&str) -> Option<u32>,
) -> Option<f64> {
    if context.is_empty() || word.is_empty() {
        return None;
    }
    let first = context
        .char_indices()
        .rev()
        .nth(RIME_MAX_SIDE - 1)
        .map_or(0, |(i, _)| i);
    let ctx = &context[first..];
    let word_end = word
        .char_indices()
        .nth(RIME_MAX_SIDE)
        .map_or(word.len(), |(i, _)| i);
    let word_prefix = &word[..word_end];
    let ctx_len = ctx.chars().count();
    let word_len = word_prefix.chars().count();

    let mut best: Option<i64> = None;
    let mut query = String::with_capacity(64);
    for (suffix, (offset, _)) in ctx.char_indices().enumerate() {
        query.clear();
        query.push_str(&ctx[offset..]);
        for (i, c) in word_prefix.chars().enumerate() {
            query.push(c);
            if let Some(value) = lookup(&query) {
                let whole = suffix == 0 && i + 1 == word_len;
                let penalty = if ctx_len - suffix + i + 1 >= 3 || whole {
                    RIME_STRONG_PENALTY
                } else {
                    RIME_WEAK_PENALTY
                };
                let candidate = i64::from(value) + penalty;
                best = Some(best.map_or(candidate, |prev| prev.max(candidate)));
            }
        }
    }
    let score = best? as f64 / 10_000.0;
    // 映射到 (-inf, 0.0) 保持单调递增且符合 Viterbi 负对数概率语义
    Some(if score > -0.5 {
        -0.5 / (1.5 + score)
    } else {
        score
    })
}

fn find_gram_in_dir(dir: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("gram"))
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by(|a, b| {
        let a_wx = a
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().contains("wanxiang"));
        let b_wx = b
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().contains("wanxiang"));
        b_wx.cmp(&a_wx).then_with(|| a.cmp(b))
    });
    candidates.into_iter().next()
}

fn parse_yima_compact(bytes: &[u8]) -> Result<Vec<(usize, usize, f32)>, LmError> {
    if bytes.len() < 12 {
        return Err(LmError::Corrupt("YIMAGRAM header truncated"));
    }
    let count = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let mut pos = 12usize;
    let mut entries = Vec::with_capacity(count.min(1_000_000));
    for _ in 0..count {
        if pos + 2 > bytes.len() {
            return Err(LmError::Corrupt("YIMAGRAM entry truncated"));
        }
        let klen = u16::from_le_bytes(bytes[pos..pos + 2].try_into().unwrap()) as usize;
        pos += 2;
        if pos + klen + 4 > bytes.len() {
            return Err(LmError::Corrupt("YIMAGRAM value truncated"));
        }
        let koff = pos;
        pos += klen;
        let val = f32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap());
        pos += 4;
        entries.push((koff, klen, val));
    }
    entries.sort_unstable_by(|a, b| bytes[a.0..a.0 + a.1].cmp(&bytes[b.0..b.0 + b.1]));
    Ok(entries)
}

/// 解析 `Rime::Grammar/1.0` 头部后的 Darts-clone Double-Array 偏移与单元数。
///
/// 固定头：格式 32 字节、词表校验 4 字节、单元数 u32、相对偏移 i32。
/// 相对偏移的基点是字段本身（下标 40）。
fn locate_rime_double_array(bytes: &[u8]) -> Result<(usize, usize), LmError> {
    const HEADER_END: usize = 44;
    if bytes.len() < HEADER_END {
        return Err(LmError::Corrupt("Rime grammar header truncated"));
    }
    let units = u32::from_le_bytes(bytes[36..40].try_into().unwrap()) as usize;
    let rel = i32::from_le_bytes(bytes[40..44].try_into().unwrap());
    let start = 40usize.checked_add_signed(rel as isize);
    start
        .filter(|&off| {
            off >= HEADER_END
                && off.is_multiple_of(4)
                && units > 0
                && units.checked_mul(4).and_then(|len| off.checked_add(len)) == Some(bytes.len())
        })
        .map(|off| (off, units))
        .ok_or(LmError::Corrupt("invalid Rime grammar trie bounds"))
}

/// 参考 librime-octagram 的键格式写入栈上 `[u8; 64]` 缓冲，零堆分配完成常见汉字键编码。
fn encode_rime_key_into(text: &str, out: &mut [u8; 64]) -> Option<usize> {
    let mut len = 0usize;
    let mut push = |b: u8| -> Option<()> {
        if len >= out.len() {
            return None;
        }
        out[len] = b;
        len += 1;
        Some(())
    };
    for c in text.chars() {
        let u = c as u32;
        match u {
            0 => push(0xe0)?,
            1..=0x7f => push(u as u8)?,
            0x4000..=0x9fff => {
                let high = ((u >> 8) + 0x40) as u8;
                if u & 0xff == 0 {
                    push(0xe1)?;
                    push(high)?;
                } else {
                    push(high)?;
                    push(u as u8)?;
                }
            }
            _ => {
                let groups = (32 - u.leading_zeros()).div_ceil(7);
                push(0xe0 | groups as u8)?;
                for i in (0..groups).rev() {
                    push(0x80 | ((u >> (7 * i)) & 0x7f) as u8)?;
                }
            }
        }
    }
    Some(len)
}

#[cfg(test)]
fn encode_rime_key(text: &str) -> Vec<u8> {
    let mut buf = [0u8; 64];
    let n = encode_rime_key_into(text, &mut buf).unwrap_or(0);
    buf[..n].to_vec()
}

#[inline]
fn read_u32_le(buf: &[u8], idx: usize) -> Option<u32> {
    let off = idx.checked_mul(4)?;
    let slice = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

/// Darts-clone Double-Array Trie 零拷贝精确查找。
fn darts_exact_match(trie_bytes: &[u8], key: &[u8]) -> Option<u32> {
    let mut node_pos: usize = 0;
    let mut unit = read_u32_le(trie_bytes, node_pos)?;
    for &b in key {
        let offset = ((unit >> 10) << ((unit & (1 << 9)) >> 6)) as usize;
        node_pos ^= offset ^ (b as usize);
        unit = read_u32_le(trie_bytes, node_pos)?;
        if (unit & ((1 << 31) | 0xFF)) != u32::from(b) {
            return None;
        }
    }
    if ((unit >> 8) & 1) == 0 {
        return None;
    }
    let offset = ((unit >> 10) << ((unit & (1 << 9)) >> 6)) as usize;
    node_pos ^= offset;
    let leaf = read_u32_le(trie_bytes, node_pos)?;
    Some(leaf & ((1 << 31) - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_yima_gram(path: &Path, rows: &[(&str, f32)]) {
        let mut buf = Vec::new();
        buf.extend_from_slice(YIMA_GRAM_MAGIC);
        buf.extend_from_slice(&(rows.len() as u32).to_le_bytes());
        for &(k, v) in rows {
            buf.extend_from_slice(&(k.len() as u16).to_le_bytes());
            buf.extend_from_slice(k.as_bytes());
            buf.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(path, buf).unwrap();
    }

    #[test]
    fn rime_key_matches_pinned_reference_vectors() {
        assert_eq!(encode_rime_key("中"), [0x8e, 0x2d]);
        assert_eq!(encode_rime_key("一"), [0xe1, 0x8e]);
        assert_eq!(encode_rime_key("A\0é"), [b'A', 0xe0, 0xe2, 0x81, 0xe9]);
        assert_eq!(encode_rime_key("𠀀"), [0xe3, 0x88, 0x80, 0x80]);
        let mut trie = vec![0; 4 * 256];
        for (index, val) in [
            (142, 142u32 | (1 << 10)),
            (162, 45 | (1 << 8) | (1 << 10)),
            (163, (1 << 31) | 114421),
        ] {
            trie[index * 4..index * 4 + 4].copy_from_slice(&val.to_le_bytes());
        }
        assert_eq!(
            darts_exact_match(&trie, &encode_rime_key("中")),
            Some(114421)
        );
        assert_eq!(darts_exact_match(&trie, &encode_rime_key("一")), None);
    }

    #[test]
    fn strict_rime_header_reads_count_then_relative_pointer() {
        let mut actual = vec![0u8; 44 + 4 * 9];
        actual[36..40].copy_from_slice(&9u32.to_le_bytes());
        actual[40..44].copy_from_slice(&4i32.to_le_bytes());
        assert_eq!(locate_rime_double_array(&actual).unwrap(), (44, 9));
        actual[40..44].copy_from_slice(&(-4i32).to_le_bytes());
        assert!(locate_rime_double_array(&actual).is_err());
        actual[36..40].copy_from_slice(&4u32.to_le_bytes());
        actual[40..44].copy_from_slice(&9i32.to_le_bytes());
        assert!(locate_rime_double_array(&actual).is_err());
    }

    #[test]
    fn inspects_and_scores_gram_from_directory() {
        let dir = std::env::temp_dir().join(format!("yima-octagram-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(matches!(
            OctagramModel::inspect_dir(&dir),
            OctagramStatus::NoGramFile(_)
        ));

        let gram = dir.join("wanxiang-lts-zh-hans.gram");
        write_yima_gram(
            &gram,
            &[("$今天", -2.5), ("今天天气", -1.2), ("天气", -4.0)],
        );
        let status = OctagramModel::inspect_dir(&dir);
        assert!(status.is_ready(), "unexpected status: {status:?}");
        assert!(status.summary().contains("wanxiang-lts-zh-hans.gram"));

        let model = OctagramModel::open_dir(&dir).unwrap().unwrap();
        let bos = model.log_prob(None, "今天").unwrap();
        let bigram = model.log_prob(Some("今天"), "天气").unwrap();
        assert!((bos - (-2.5)).abs() < 1e-5);
        assert!((bigram - (-1.2)).abs() < 1e-5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rime_double_array_scores_context_monotonically_and_falls_back_on_miss() {
        let dir = std::env::temp_dir().join(format!("yima-rime-gram-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let gram = dir.join("wanxiang.gram");
        let mut buf = vec![0u8; 44 + 4 * 256];
        let header = b"Rime::Grammar/1.0";
        buf[..header.len()].copy_from_slice(header);
        buf[36..40].copy_from_slice(&256u32.to_le_bytes());
        buf[40..44].copy_from_slice(&4i32.to_le_bytes());
        // Node graph encoding "中" ([0x8e, 0x2d]) -> 114421 (same trie layout as vector test)
        for (index, val) in [
            (142, 142u32 | (1 << 10)),
            (162, 45 | (1 << 8) | (1 << 10)),
            (163, (1 << 31) | 114421),
        ] {
            let off = 44 + index * 4;
            buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        std::fs::write(&gram, &buf).unwrap();

        let status = OctagramModel::inspect_dir(&dir);
        assert!(status.is_ready(), "unexpected status: {status:?}");
        let model = OctagramModel::open(&gram).unwrap();
        assert!(model.can_score_runtime());
        // Querying context "" (no left char) or unmatched pair returns None for fallback
        assert!(model.log_prob(None, "中").is_none());
        assert!(model.log_prob(Some("一"), "一").is_none());
        let strong = score_rime_context_with("中", "国人", |q| match q {
            "中国人" => Some(158_474), // raw +3.8474 -> clamped < 0
            "中国" => Some(114_421),
            _ => None,
        })
        .unwrap();
        let weak = score_rime_context_with("天", "好", |q| match q {
            "天好" => Some(100_000), // 2-char strong whole = -2.0
            _ => None,
        })
        .unwrap();
        assert!(strong < 0.0 && weak < strong, "strong={strong}, weak={weak}");
        assert!(score_rime_context_with("甲", "乙", |_| None).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
