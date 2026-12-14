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
/// Rime Octagram 将对数概率乘以 10000 存为有符号整数或浮点缩放值时的默认换算因子。
const OCTAGRAM_LOG_SCALE: f64 = 10_000.0;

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
    /// 找到 `.gram` 文件但头部损坏或格式不兼容。
    Invalid { path: PathBuf, reason: String },
}

impl OctagramStatus {
    /// 面向设置界面的简洁中文状态文案。
    pub fn summary(&self) -> String {
        match self {
            Self::Unconfigured => "未配置（可选择包含 wanxiang-lts-zh-hans.gram 的文件夹）".to_owned(),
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
    YimaCompact {
        entries: Vec<(usize, usize, f32)>,
    },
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
                for &(off, len, val) in entries {
                    if &self.mmap[off..off + len] == target {
                        return Some(f64::from(val));
                    }
                }
                None
            }
            GramBackend::RimeDoubleArray {
                trie_offset,
                trie_units,
            } => {
                let raw = darts_exact_match(
                    &self.mmap[*trie_offset..*trie_offset + *trie_units * 4],
                    key.as_bytes(),
                )?;
                // librime-octagram 存储的整数权重为负对数概率缩放值（正整数编码 -ln(p)*scale）
                if raw == 0 {
                    return None;
                }
                Some(-(f64::from(raw) / OCTAGRAM_LOG_SCALE))
            }
        }
    }
}

impl LanguageModel for OctagramModel {
    fn log_prob(&self, previous: Option<&str>, word: &str) -> Option<f64> {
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

/// 联合语言模型：优先查万象 `.gram`（Octagram），未命中时回退至随包三元模型 [`crate::TrigramModel`]。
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
    Ok(entries)
}

/// 解析 `Rime::Grammar/1.0` 头部后的 Darts-clone Double-Array 偏移与单元数。
///
/// `librime-octagram` 头部布局：
/// - `[0..32]`  `format[32]` (`"Rime::Grammar/1.0\0..."`)
/// - `[32..36]` `dict_file_checksum` (`u32`)
/// - `[36..40]` `key_trie_offset` (相对偏移 `i32`, 指向 `Darts::DoubleArray` 单元数组)
/// - `[40..44]` `key_trie_size` (`u32`, `DoubleArray` 单元数)
fn locate_rime_double_array(bytes: &[u8]) -> Result<(usize, usize), LmError> {
    if bytes.len() < 48 {
        return Err(LmError::Corrupt("Rime::Grammar header truncated"));
    }
    let rel_offset = i32::from_le_bytes(bytes[36..40].try_into().unwrap());
    let units = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
    let abs_offset = 36isize.saturating_add(rel_offset as isize);
    if abs_offset >= 44
        && units > 0
        && (abs_offset as usize).saturating_add(units.saturating_mul(4)) <= bytes.len()
    {
        return Ok((abs_offset as usize, units));
    }
    // 兼容无显式 OffsetPtr 的平铺 DoubleArray（紧跟 48 字节头之后）
    let fallback_units = (bytes.len() - 48) / 4;
    if fallback_units == 0 {
        return Err(LmError::Corrupt("Rime::Grammar trie empty"));
    }
    Ok((48, fallback_units))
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
    fn inspects_and_scores_gram_from_directory() {
        let dir = std::env::temp_dir().join(format!("yima-octagram-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(matches!(
            OctagramModel::inspect_dir(&dir),
            OctagramStatus::NoGramFile(_)
        ));

        let gram = dir.join("wanxiang-lts-zh-hans.gram");
        write_yima_gram(&gram, &[("$今天", -2.5), ("今天天气", -1.2), ("天气", -4.0)]);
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
}
