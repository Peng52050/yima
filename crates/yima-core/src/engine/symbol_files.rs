//! 用户符号表的检查、上一个有效版本与热加载快照。

use std::collections::hash_map::DefaultHasher;
use std::fs::{File, OpenOptions};
use std::hash::Hasher;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use super::slash_symbols::{SYMBOLS_BIN_FILE, SemicolonPhrases, SymbolGuide};

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const YAML_FILE: &str = "symbols.yaml";
const YAML_BACKUP: &str = "symbols.yaml.previous";
const PUNCTUATION_YAML: &str = "punctuation.yaml";
const SYMBOLS_LOCK: &str = ".symbols.lock";

mod punctuation;
mod watch;
pub use punctuation::SharedPunctuationWatcher;
pub use watch::SharedSymbolRecompiler;
/// 方案共用的本地符号目录，不是网络共享。
pub const SYMBOLS_SHARED_DIR: &str = "public";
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
pub struct SymbolFileSnapshot(Vec<Option<Result<u64, io::ErrorKind>>>);

/// 方案专用符号始终与方案简码分开保存。
pub fn scheme_symbol_directory(schemes: &Path, id: &str) -> io::Result<PathBuf> {
    if super::ShortcodeTable::valid_scope(id) && !id.eq_ignore_ascii_case(SYMBOLS_SHARED_DIR) {
        Ok(schemes.join(id))
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid symbol scheme identifier",
        ))
    }
}

/// 在后台选取、验证并加载后可直接交给输入线程的符号表。
pub struct PreparedSymbolGuide(SymbolGuide);

impl PreparedSymbolGuide {
    pub fn builtin() -> Self {
        Self(SymbolGuide::builtin())
    }

    pub fn load(schemes_dir: &Path) -> Self {
        Self(load_dir(schemes_dir))
    }

    pub fn load_for_scheme(schemes: &Path, id: &str) -> Self {
        let global = load_dir(schemes);
        if let Some(scoped) = scheme_symbol_directory(schemes, id)
            .ok()
            .and_then(|dir| load_scoped_table(&dir))
        {
            Self(global.with_overrides(scoped))
        } else {
            Self(global)
        }
    }
}

impl super::Engine {
    /// 只切换已经加载的表，保留当前快捷键；不访问文件系统。
    pub fn apply_prepared_symbol_guide(&mut self, next: PreparedSymbolGuide) {
        let trigger = self.symbol_guide.trigger();
        self.symbol_guide = next.0;
        self.symbol_guide.set_trigger(trigger);
    }
}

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

/// 新旧表均可读取；所有当前表的优先级都在恢复备份之前。
fn readable_paths(dir: &Path) -> [(PathBuf, bool); 6] {
    let [shared, shared_yaml, shared_backup] = paths(&dir.join(SYMBOLS_SHARED_DIR));
    let [legacy, legacy_yaml, legacy_backup] = paths(dir);
    [
        (shared, true),
        (shared_yaml, false),
        (legacy, true),
        (legacy_yaml, false),
        (shared_backup, true),
        (legacy_backup, true),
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
    SymbolFileSnapshot(
        readable_paths(dir)
            .into_iter()
            .map(|(path, _)| stamp(&path))
            .collect(),
    )
}

pub fn symbol_files_for_scheme(dir: &Path, id: &str) -> SymbolFileSnapshot {
    let mut global = symbol_file_snapshot(dir);
    if let Ok(scoped) = scheme_symbol_directory(dir, id) {
        global
            .0
            .extend(paths(&scoped).iter().map(|path| stamp(path)));
    }
    global
}

fn stamp(path: &Path) -> Option<Result<u64, io::ErrorKind>> {
    match fingerprint(path) {
        Ok(hash) => Some(Ok(hash)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => Some(Err(err.kind())),
    }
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
    readable_paths(dir)
        .into_iter()
        .filter_map(|(path, binary)| {
            let kind = load_file(&path, binary).err()?;
            Some(SymbolFileIssue { path, kind })
        })
        .collect()
}

pub(super) fn load_dir(dir: &Path) -> SymbolGuide {
    load_custom(dir).unwrap_or_else(SymbolGuide::builtin)
}

fn load_scoped_table(dir: &Path) -> Option<SymbolGuide> {
    let [bin, yaml, backup] = paths(dir);
    let mut invalid = false;
    for (path, binary) in [(bin, true), (yaml, false)] {
        match load_file(&path, binary) {
            Ok(Some(table)) => return Some(table),
            Ok(None) => {}
            Err(_) => invalid = true,
        }
    }
    if invalid {
        load_file(&backup, true).ok().flatten()
    } else {
        None
    }
}

/// 方案专用导入不改变全局符号、直输标点或方案简码。
pub fn import_scheme_symbols(src: &Path, schemes: &Path, id: &str) -> io::Result<usize> {
    let raw = read(src)?;
    let text =
        std::str::from_utf8(&raw).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    let guide = SymbolGuide::parse(text);
    if guide.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "no valid scheme symbol entries",
        ));
    }
    let bytes = guide.encode_bin()?;
    check_size(&bytes)?;
    let dir = scheme_symbol_directory(schemes, id)?;
    check_symbol_dir(&dir)?;
    let _lock = lock_shared_symbols(&dir)?;
    if let Some(previous) = load_scoped_table(&dir) {
        let prior = previous.encode_bin()?;
        if prior != bytes {
            write_atomic(&paths(&dir)[2], &prior)?;
        }
    }
    let is_yaml = src
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "yaml" | "yml"));
    replace_shared_table(&dir, &bytes, is_yaml.then_some(raw.as_slice()))?;
    Ok(guide.len())
}

fn load_custom(dir: &Path) -> Option<SymbolGuide> {
    let mut use_backup = false;
    for (idx, (path, binary)) in readable_paths(dir).into_iter().enumerate() {
        if idx == 4 && !use_backup {
            break;
        }
        match load_file(&path, binary) {
            Ok(Some(guide)) => return Some(guide),
            Ok(None) => continue,
            Err(kind) => {
                use_backup = true;
                tracing::warn!(path = %path.display(), ?kind, "Could not load symbol table");
            }
        }
    }
    None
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

fn compile_source(src: &Path) -> io::Result<(usize, Vec<u8>)> {
    let err = || io::Error::new(io::ErrorKind::InvalidData, "no valid symbol entries");
    let guide = SymbolGuide::parse(&String::from_utf8(read(src)?).map_err(|_| err())?);
    if guide.is_empty() {
        return Err(err());
    }
    let bytes = guide.encode_bin()?;
    check_size(&bytes)?;
    Ok((guide.len(), bytes))
}

/// 导入有效源表，保留上一版；新源表无效时不改动目标与备份。
pub fn compile_symbols_to_bin(src: &Path, dst: &Path) -> io::Result<usize> {
    let (count, new_bytes) = compile_source(src)?;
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
    Ok(count)
}

fn shared_write_directory(dir: &Path) -> io::Result<PathBuf> {
    let shared = dir.join(SYMBOLS_SHARED_DIR);
    check_symbol_dir(&shared)?;
    Ok(shared)
}

fn check_symbol_dir(dir: &Path) -> io::Result<()> {
    // 不在目录链接或文件链接上写入，也不跟随链接读取备份。
    check_type(dir, true)?;
    for name in [SYMBOLS_BIN_FILE, YAML_FILE, YAML_BACKUP, PUNCTUATION_YAML] {
        check_type(&dir.join(name), false)?;
    }
    check_type(&paths(dir)[2], false)
}

/// 导入、恢复和后台重编共用一个跨进程锁；文件保留以避免移除后锁到不同 inode。
fn lock_shared_symbols(shared: &Path) -> io::Result<File> {
    std::fs::create_dir_all(shared)?;
    check_type(shared, true)?;
    let path = shared.join(SYMBOLS_LOCK);
    check_type(&path, false)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.try_lock()?;
    Ok(file)
}

fn check_type(path: &Path, expect_dir: bool) -> io::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let linked = meta.file_type().is_symlink();
    if linked || (expect_dir && !meta.is_dir()) || (!expect_dir && !meta.is_file()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "shared symbol path has an unexpected type",
        ));
    }
    Ok(())
}

fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        result => result.map(Some),
    }
}

fn set_yaml(path: &Path, bytes: Option<&[u8]>) -> io::Result<()> {
    if let Some(bytes) = bytes {
        write_atomic(path, bytes)
    } else {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

fn replace_shared_table(shared: &Path, bytes: &[u8], yaml: Option<&[u8]>) -> io::Result<()> {
    let [destination, source, _] = paths(shared);
    let old = read_optional(&source)?;
    let source_changed = old.as_deref() != yaml;
    if source_changed {
        if let Some(old) = &old {
            write_atomic(&shared.join(YAML_BACKUP), old)?;
        }
        set_yaml(&source, yaml)?;
    }
    if let Err(error) = write_atomic(&destination, bytes) {
        if source_changed && let Err(rollback) = set_yaml(&source, old.as_deref()) {
            tracing::warn!(%rollback, "Failed to restore the prior shared symbol YAML");
        }
        return Err(error);
    }
    Ok(())
}

/// 设置页导入共用符号与原 YAML。仅含标点时保留在独立源文件，不替换已有引导表。
pub fn import_shared_symbols(src: &Path, schemes_dir: &Path) -> io::Result<usize> {
    let raw = read(src)?;
    let text = std::str::from_utf8(&raw)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let guide = SymbolGuide::parse(text);
    let yaml = src
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml"));
    if guide.is_empty() {
        if yaml && crate::punctuation::RimePunctuation::parse(text).is_ok() {
            let shared = shared_write_directory(schemes_dir)?;
            write_atomic(&shared.join(PUNCTUATION_YAML), &raw)?;
            return Ok(0);
        }
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "no valid symbol entries",
        ));
    }
    let bytes = guide.encode_bin()?;
    check_size(&bytes)?;
    let shared = shared_write_directory(schemes_dir)?;
    let _lock = lock_shared_symbols(&shared)?;
    let [_, _, backup] = paths(&shared);
    if let Some(previous) = load_custom(schemes_dir) {
        let prior = previous.encode_bin()?;
        // 同内容重导不消耗一次回退机会。
        if prior != bytes {
            write_atomic(&backup, &prior)?;
        }
    }
    replace_shared_table(&shared, &bytes, yaml.then_some(raw.as_slice()))?;
    Ok(guide.len())
}

fn matches_binary(yaml: &[u8], bin: &[u8]) -> bool {
    std::str::from_utf8(yaml).ok().is_some_and(|text| {
        SymbolGuide::parse(text)
            .encode_bin()
            .is_ok_and(|encoded| encoded == bin)
    })
}

/// 恢复共用表。不把与目标二进制不匹配的 YAML 留作活动源，旧位置不动。
pub fn restore_symbols_backup(dir: &Path) -> io::Result<()> {
    let shared = shared_write_directory(dir)?;
    let _lock = lock_shared_symbols(&shared)?;
    let [_, yaml, backup] = paths(&shared);
    let bytes = match read(&backup) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => read(&paths(dir)[2])?,
        result => result?,
    };
    if SymbolGuide::decode_bin(&bytes).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid symbol table backup",
        ));
    }
    let mut restored_yaml = None;
    for source in [yaml, shared.join(YAML_BACKUP)] {
        if let Some(raw) = read_optional(&source)?
            && matches_binary(&raw, &bytes)
        {
            restored_yaml = Some(raw);
            break;
        }
    }
    replace_shared_table(&shared, &bytes, restored_yaml.as_deref())
}
