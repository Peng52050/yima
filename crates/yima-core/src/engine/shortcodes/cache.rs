//! 导入的简码源表是唯一事实来源。缓存指纹与源和内容绑定，损坏时只重建缓存。
use super::ShortcodeTable;
use crate::storage::write_atomic_strict as write_atomic;
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub type ShortcodeStamp = (Option<SystemTime>, u64, Vec<u8>);

/// 撤销确认窗口所看到的版本；内容变化会使过期的确认失效。
#[derive(Debug, PartialEq, Eq)]
pub struct ShortcodeUndoGeneration {
    source: PathBuf,
    current: Option<[u8; 32]>,
    previous: [u8; 32],
}

const MAGIC: &[u8; 8] = b"YMSC0001";
const MAX_SOURCE: u64 = 16 * 1024 * 1024;

fn paths(root: &Path, id: &str) -> io::Result<(PathBuf, PathBuf)> {
    if !ShortcodeTable::valid_scope(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "简码方案名称无效",
        ));
    }
    let dir = root.join(id);
    if id.eq_ignore_ascii_case(crate::engine::symbol_files::SYMBOLS_SHARED_DIR) {
        Ok((
            dir.join("public_simp.source"),
            dir.join("public_simp.ymsc"),
        ))
    } else {
        let build = dir.join("build");
        Ok((
            build.join(format!("{id}_simp.source")),
            build.join(format!("{id}_simp.ymsc")),
        ))
    }
}

fn legacy_build_paths(root: &Path, id: &str) -> (PathBuf, PathBuf) {
    let dir = root.join(id);
    if id.eq_ignore_ascii_case(crate::engine::symbol_files::SYMBOLS_SHARED_DIR) {
        (dir.join("shortcodes.source"), dir.join("shortcodes.ymsc"))
    } else {
        let build = dir.join("build");
        (
            build.join("shortcodes.source"),
            build.join("shortcodes.ymsc"),
        )
    }
}

fn legacy_source_path(root: &Path, id: &str) -> PathBuf {
    root.join(id).join("shortcodes.source")
}

fn encode(table: &ShortcodeTable, source: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    let mut entries: Vec<_> = table.entries.iter().collect();
    entries.sort_by_key(|(k, _)| *k);
    for (key, words) in entries {
        for word in words {
            for token in [key, word] {
                payload.extend_from_slice(&(token.len() as u32).to_le_bytes());
                payload.extend_from_slice(token.as_bytes());
            }
        }
    }
    let mut buf = MAGIC.to_vec();
    buf.extend_from_slice(&Sha256::digest(source));
    buf.extend_from_slice(&Sha256::digest(&payload));
    buf.extend_from_slice(&payload);
    buf
}

fn token<'a>(bytes: &mut &'a [u8]) -> Option<&'a str> {
    let (size, tail) = bytes.split_at_checked(4)?;
    let length = u32::from_le_bytes(size.try_into().ok()?) as usize;
    let (text, rest) = tail.split_at_checked(length)?;
    *bytes = rest;
    (!text.is_empty()).then_some(std::str::from_utf8(text).ok()?)
}

fn read_cache(path: &Path, source: &[u8]) -> Option<ShortcodeTable> {
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_SOURCE * 4 + 72 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mut payload = bytes.get(72..)?;
    if &bytes[..8] != MAGIC
        || bytes[8..40] != Sha256::digest(source)[..]
        || bytes[40..72] != Sha256::digest(payload)[..]
    {
        return None;
    }
    let mut table = ShortcodeTable::default();
    while !payload.is_empty() {
        let code = token(&mut payload)?;
        let word = token(&mut payload)?;
        table
            .entries
            .entry(code.to_owned())
            .or_default()
            .push(word.to_owned());
    }
    (!table.is_empty()).then_some(table)
}

impl ShortcodeTable {
    pub fn valid_scope(id: &str) -> bool {
        !id.is_empty()
            && id.trim() == id
            && !id.ends_with('.')
            && !matches!(id, "." | "..")
            && !["global", "off", "none", "shortcodes", "build"]
                .iter()
                .any(|name| name.eq_ignore_ascii_case(id))
            && !reserved_device_name(id)
            && !id
                .chars()
                .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
    }

    /// 先写可丢弃的缓存，最后原子替换源表。写入失败时旧源表仍然可用。
    pub fn import_for_scheme(root: &Path, id: &str, text: &str) -> io::Result<usize> {
        let (source, cache) = paths(root, id)?;
        if text.len() as u64 > MAX_SOURCE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "简码文件超过 16 MiB",
            ));
        }
        let table = Self::parse_text(text);
        if table.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "没有有效的简码条目",
            ));
        }
        Self::save_import(root, id, &source, &cache, &table, text)
    }

    pub fn import_previewed(
        root: &Path,
        id: &str,
        mut table: Self,
        merge: bool,
    ) -> io::Result<usize> {
        if table.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "No valid shortcodes",
            ));
        }
        if merge {
            let mut existing = Self::read_scheme(root, id, false);
            existing.merge(table);
            table = existing;
        }
        let (source, cache) = paths(root, id)?;
        let text = table.canonical_source();
        if text.len() as u64 > MAX_SOURCE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Shortcode source is too large",
            ));
        }
        Self::save_import(root, id, &source, &cache, &table, &text)
    }

    /// 确认前记录当前表和备份；即使同长度覆盖也能检测内容变更。
    pub fn undo_generation(root: &Path, id: &str) -> io::Result<Option<ShortcodeUndoGeneration>> {
        let (source, _) = paths(root, id)?;
        let Some(previous) = source_digest(&source.with_extension("previous"))? else {
            return Ok(None);
        };
        Ok(Some(ShortcodeUndoGeneration {
            current: source_digest(&source)?,
            source,
            previous,
        }))
    }

    /// 确认期间发生变化则返回 None，保留当前源表、缓存与备份。
    pub fn undo_if_unchanged(
        root: &Path,
        id: &str,
        expected: &ShortcodeUndoGeneration,
    ) -> io::Result<Option<usize>> {
        let (source, cache) = paths(root, id)?;
        if source != expected.source {
            return Ok(None);
        }
        let Some(text) = read_optional_source(&source.with_extension("previous"))? else {
            return Ok(None);
        };
        if expected.current != source_digest(&source)?
            || expected.previous != <[u8; 32]>::from(Sha256::digest(text.as_bytes()))
        {
            return Ok(None);
        }
        Self::restore_text(root, id, &source, &cache, &text).map(Some)
    }

    pub fn undo_import(root: &Path, id: &str) -> io::Result<usize> {
        let (source, cache) = paths(root, id)?;
        let (legacy_build_src, _) = legacy_build_paths(root, id);
        let previous = source.with_extension("previous");
        let text = read_source(&previous)
            .or_else(|_| read_source(&legacy_build_src.with_extension("previous")))
            .or_else(|_| read_source(&legacy_source_path(root, id).with_extension("previous")))?;
        Self::restore_text(root, id, &source, &cache, &text)
    }

    fn restore_text(
        root: &Path,
        id: &str,
        source: &Path,
        cache: &Path,
        text: &str,
    ) -> io::Result<usize> {
        let table = Self::parse_text(text);
        if table.is_empty() && !super::import::is_canonical(text) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Previous table is invalid",
            ));
        }
        Self::save_import(root, id, source, cache, &table, text)
    }

    /// 只读取固定上限的表头；设置端写入的内容指纹不依赖盘符或 mtime 精度。
    pub fn source_stamp(root: &Path, id: &str) -> io::Result<Option<ShortcodeStamp>> {
        let (path, _) = paths(root, id)?;
        let (legacy_build_src, _) = legacy_build_paths(root, id);
        let candidates = [path, legacy_build_src, legacy_source_path(root, id)];
        let mut opened = None;
        for candidate in candidates {
            match std::fs::File::open(&candidate) {
                Ok(file) => {
                    opened = Some(file);
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            }
        }
        let Some(file) = opened else {
            return Ok(None);
        };
        let meta = file.metadata()?;
        let mut header = Vec::new();
        file.take(96).read_to_end(&mut header)?;
        Ok(Some((meta.modified().ok(), meta.len(), header)))
    }

    fn save_import(
        root: &Path,
        id: &str,
        source: &Path,
        cache: &Path,
        table: &Self,
        text: &str,
    ) -> io::Result<usize> {
        let previous = match read_source(source) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let (legacy_build_src, _) = legacy_build_paths(root, id);
                let legacy = legacy_source_path(root, id);
                if legacy_build_src.is_file() {
                    read_source(&legacy_build_src)?
                } else if legacy.is_file() {
                    read_source(&legacy)?
                } else {
                    Self::load_from_dir(&root.join("shortcodes"), Some(id)).canonical_source()
                }
            }
            Err(error) => return Err(error),
        };
        if previous == text && source.try_exists()? {
            return Ok(table.len());
        }
        if previous.len() as u64 > MAX_SOURCE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Previous table is too large",
            ));
        }
        let bytes = encode(table, text.as_bytes());
        write_atomic(cache, |w| w.write_all(&bytes))?;
        write_atomic(&source.with_extension("previous"), |w| {
            w.write_all(previous.as_bytes())
        })?;
        write_atomic(source, |w| w.write_all(text.as_bytes()))?;
        Ok(table.len())
    }

    pub fn read_scheme_only(root: &Path, id: &str) -> Self {
        Self::read_scheme(root, id, true)
    }

    pub fn for_scheme(root: &Path, id: &str) -> Self {
        let shared_dir = crate::engine::symbol_files::SYMBOLS_SHARED_DIR;
        if id.eq_ignore_ascii_case(shared_dir) {
            return Self::read_scheme(root, shared_dir, true);
        }
        let mut table = Self::read_scheme(root, shared_dir, true);
        let scoped = Self::read_scheme(root, id, true);
        if table.is_empty() {
            scoped
        } else if scoped.is_empty() {
            table
        } else {
            table.merge(scoped);
            table
        }
    }

    pub fn existing_count(root: &Path, id: &str) -> usize {
        Self::read_scheme(root, id, false).len()
    }

    fn read_scheme(root: &Path, id: &str, rebuild_cache: bool) -> Self {
        let Ok((source, cache)) = paths(root, id) else {
            return Self::default();
        };
        let (legacy_build_src, legacy_build_cache) = legacy_build_paths(root, id);
        let legacy_root = legacy_source_path(root, id);
        let active_source = if source.is_file() {
            source
        } else if legacy_build_src.is_file() {
            legacy_build_src
        } else if legacy_root.is_file() {
            legacy_root
        } else {
            return Self::load_from_dir(&root.join("shortcodes"), Some(id));
        };
        let Ok(meta) = active_source.metadata() else {
            return Self::default();
        };
        if meta.len() > MAX_SOURCE {
            return Self::default();
        }
        let Ok(text) = read_source(&active_source) else {
            return Self::default();
        };
        if let Some(table) = read_cache(&cache, text.as_bytes())
            .or_else(|| read_cache(&legacy_build_cache, text.as_bytes()))
        {
            return table;
        }
        let table = Self::parse_text(&text);
        if rebuild_cache && !table.is_empty() {
            let buf = encode(&table, text.as_bytes());
            if let Err(error) = write_atomic(&cache, |w| w.write_all(&buf)) {
                tracing::warn!(%error,"Could not update shortcode cache; using source");
            }
        }
        table
    }
}

fn read_optional_source(path: &Path) -> io::Result<Option<String>> {
    match read_source(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn source_digest(path: &Path) -> io::Result<Option<[u8; 32]>> {
    read_optional_source(path).map(|text| text.map(|text| Sha256::digest(text.as_bytes()).into()))
}

fn read_source(path: &Path) -> io::Result<String> {
    let file = std::fs::File::open(path)?;
    let mut text = String::new();
    file.take(MAX_SOURCE + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX_SOURCE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Shortcode source is too large",
        ));
    }
    Ok(text)
}

fn reserved_device_name(id: &str) -> bool {
    let stem = id
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}
