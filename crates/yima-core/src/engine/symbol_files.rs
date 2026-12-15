//! 用户符号表的检查、上一个有效版本与热加载快照。

use std::collections::hash_map::DefaultHasher;
use std::fs::File;
use std::hash::Hasher;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use super::slash_symbols::{SYMBOLS_BIN_FILE, SemicolonPhrases, SymbolGuide};

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const YAML_FILE: &str = "symbols.yaml";
const BACKUP_EXT: &str = "ymsym.previous";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolFileIssueKind {
    Empty,
    Invalid,
    Unreadable,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SymbolFileIssue {
    pub path: PathBuf,
    pub kind: SymbolFileIssueKind,
}

/// 文件缺失、可读内容摘要和读取失败分别记录；不依赖修改时间或长度。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolFileSnapshot([Option<Result<u64, io::ErrorKind>>; 3]);

fn open(path: &Path) -> io::Result<File> {
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            "not a regular file",
        ));
    }
    if metadata.len() > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "symbol file too large",
        ));
    }
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path)?.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "symbol file too large",
        ));
    }
    Ok(bytes)
}

fn paths(dir: &Path) -> [PathBuf; 3] {
    let primary = dir.join(SYMBOLS_BIN_FILE);
    [
        primary.clone(),
        dir.join(YAML_FILE),
        primary.with_extension(BACKUP_EXT),
    ]
}

fn fingerprint(path: &Path) -> io::Result<u64> {
    let mut reader = open(path)?.take(MAX_BYTES + 1);
    let mut hash = DefaultHasher::new();
    let mut buf = [0u8; 8192];
    let mut total = 0;
    loop {
        let mut filled = 0;
        while filled < buf.len() {
            match reader.read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }
        total += filled as u64;
        if total > MAX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "symbol file too large",
            ));
        }
        if filled > 0 {
            hash.write(&buf[..filled]);
        }
        if filled < buf.len() {
            return Ok(hash.finish());
        }
    }
}

pub fn symbol_file_snapshot(dir: &Path) -> SymbolFileSnapshot {
    SymbolFileSnapshot(paths(dir).map(|path| match fingerprint(&path) {
        Ok(hash) => Some(Ok(hash)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => Some(Err(err.kind())),
    }))
}

fn load_file(path: &Path, binary: bool) -> Result<Option<SymbolGuide>, SymbolFileIssueKind> {
    let bytes = match read(path) {
        Ok(bytes) => bytes,
        Err(err) => {
            return match err.kind() {
                io::ErrorKind::NotFound => Ok(None),
                io::ErrorKind::InvalidData => Err(SymbolFileIssueKind::Invalid),
                _ => Err(SymbolFileIssueKind::Unreadable),
            };
        }
    };
    if bytes.is_empty() || (binary && bytes == b"YMSYM001\0\0\0\0") {
        return Err(SymbolFileIssueKind::Empty);
    }
    if binary {
        SymbolGuide::decode_bin(&bytes)
            .map(Some)
            .ok_or(SymbolFileIssueKind::Invalid)
    } else {
        let text = std::str::from_utf8(&bytes).map_err(|_| SymbolFileIssueKind::Invalid)?;
        let guide = SymbolGuide::parse(text);
        if guide.is_empty() {
            if text.trim_start_matches('\u{feff}').lines().all(|line| {
                let line = line.trim();
                line.is_empty() || line.starts_with('#')
            }) {
                Err(SymbolFileIssueKind::Empty)
            } else {
                Err(SymbolFileIssueKind::Invalid)
            }
        } else {
            Ok(Some(guide))
        }
    }
}

/// 按实际加载顺序返回有问题的路径；缺表表示使用内置符号，不算错误。
pub fn symbol_file_issues(dir: &Path) -> Vec<SymbolFileIssue> {
    paths(dir)
        .into_iter()
        .enumerate()
        .filter_map(|(idx, path)| {
            let kind = load_file(&path, idx != 1).err()?;
            Some(SymbolFileIssue { path, kind })
        })
        .collect()
}

pub(super) fn load_dir(dir: &Path) -> SymbolGuide {
    let mut use_backup = false;
    for (idx, path) in paths(dir).into_iter().enumerate() {
        if idx == 2 && !use_backup {
            break;
        }
        match load_file(&path, idx != 1) {
            Ok(Some(guide)) => return guide,
            Ok(None) => continue,
            Err(kind) => {
                use_backup = true;
                tracing::warn!(path = %path.display(), ?kind, "Could not load symbol table");
            }
        }
    }
    SymbolGuide::builtin()
}

/// 返回与造词键、分号词库分别冲突的状态，不改变现有按键优先级。
pub fn symbol_shortcut_conflicts(
    dir: &Path,
    symbol_key: Option<char>,
    word_making_key: Option<char>,
) -> (bool, bool) {
    (
        symbol_key.is_some() && symbol_key == word_making_key,
        symbol_key == Some(';')
            && read(&dir.join("pinyin_phrase.txt"))
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .is_some_and(|text| !SemicolonPhrases::parse(&text).is_empty()),
    )
}

fn check_size(bytes: &[u8]) -> io::Result<()> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "symbol file too large",
        ));
    }
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    check_size(bytes)?;
    crate::storage::write_atomic_strict(path, |writer| writer.write_all(bytes))
}

/// 导入有效源表，保留上一版；新源表无效时不改动目标与备份。
pub fn compile_symbols_to_bin(src: &Path, dst: &Path) -> io::Result<usize> {
    let err = || io::Error::new(io::ErrorKind::InvalidData, "no valid symbol entries");
    let guide = SymbolGuide::parse(&String::from_utf8(read(src)?).map_err(|_| err())?);
    if guide.is_empty() {
        return Err(err());
    }
    let new_bytes = guide.encode_bin()?;
    check_size(&new_bytes)?;
    let backup = dst.with_extension(BACKUP_EXT);
    match read(dst) {
        Ok(bytes) if SymbolGuide::decode_bin(&bytes).is_some() => write_atomic(&backup, &bytes)?,
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            // 首次替换旧 YAML 时也能退回真正的上一版，保留原文件不动。
            if let Some(dir) = dst.parent()
                && let Ok(Some(previous)) = load_file(&dir.join(YAML_FILE), false)
                && !backup.try_exists()?
            {
                write_atomic(&backup, &previous.encode_bin()?)?;
            }
        }
        Err(err) if err.kind() == io::ErrorKind::InvalidData => {}
        Err(err) => return Err(err),
    }
    write_atomic(dst, &new_bytes)?;
    Ok(guide.len())
}

/// 仅用已验证的备份恢复目标，备份本身不动。
pub fn restore_symbols_backup(dir: &Path) -> io::Result<()> {
    let [path, _, backup] = paths(dir);
    let bytes = read(&backup)?;
    if SymbolGuide::decode_bin(&bytes).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid symbol table backup",
        ));
    }
    write_atomic(&path, &bytes)
}
