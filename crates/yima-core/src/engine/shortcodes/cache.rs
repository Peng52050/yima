//! 导入的简码源表是唯一事实来源。缓存指纹与源和内容绑定，损坏时只重建缓存。
use super::ShortcodeTable;
use crate::storage::write_atomic;
use sha2::{Digest, Sha256};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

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
    Ok((
        dir.join("shortcodes.source"),
        dir.join("build").join("shortcodes.ymsc"),
    ))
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
        if source.try_exists()? {
            if source.metadata()?.len() > MAX_SOURCE {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "旧表过大，请先手工备份",
                ));
            }
            let previous = std::fs::read(&source)?;
            write_atomic(&source.with_extension("previous"), |w| {
                w.write_all(&previous)
            })?;
        }
        let bytes = encode(&table, text.as_bytes());
        write_atomic(&cache, |w| w.write_all(&bytes))?;
        write_atomic(&source, |w| w.write_all(text.as_bytes()))?;
        Ok(table.len())
    }

    pub fn for_scheme(root: &Path, id: &str) -> Self {
        let Ok((source, cache)) = paths(root, id) else {
            return Self::default();
        };
        let Ok(meta) = source.metadata() else {
            return Self::load_from_dir(&root.join("shortcodes"), Some(id));
        };
        if meta.len() > MAX_SOURCE {
            return Self::default();
        }
        let Ok(text) = std::fs::read_to_string(&source) else {
            return Self::default();
        };
        if let Some(table) = read_cache(&cache, text.as_bytes()) {
            return table;
        }
        let table = Self::parse_text(&text);
        if !table.is_empty() {
            let buf = encode(&table, text.as_bytes());
            if let Err(error) = write_atomic(&cache, |w| w.write_all(&buf)) {
                tracing::warn!(%error,"无法更新简码缓存，使用源表");
            }
        }
        table
    }
}
