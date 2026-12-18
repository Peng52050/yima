//! 后台检查活动 YAML 内容，校验后更新共用符号二进制。

use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::{
    SYMBOLS_LOCK, SYMBOLS_SHARED_DIR, SymbolGuide, YAML_FILE, check_size, check_symbol_dir,
    check_type, lock_shared_symbols, paths, read_optional, scheme_legacy_symbol_directory,
    scheme_symbol_directory, write_atomic,
};

const MAX_ATTEMPTS: u8 = 3;

/// 由调用方在同一后台任务间保留。必须在后台调用，不在按键线程做磁盘 I/O。
#[derive(Debug, Default)]
pub struct SharedSymbolRecompiler {
    observed: Option<(PathBuf, [u8; 32])>,
    attempts: u8,
    read_error: Option<io::ErrorKind>,
}

impl SharedSymbolRecompiler {
    /// 内容变更时尝试原子更新二进制，返回是否发布。相同坏内容仅诊断一次；
    /// 临时 I/O 错误在同一内容上最多重试两次。写锁繁忙时返回 WouldBlock，
    /// 调用方应保留已加载的快照，既不读正在更新的表，也不消耗重试。
    pub fn refresh(&mut self, schemes_dir: &Path) -> io::Result<bool> {
        self.refresh_directory(&schemes_dir.join(SYMBOLS_SHARED_DIR))
    }

    pub fn refresh_for_scheme(&mut self, schemes: &Path, id: &str) -> io::Result<bool> {
        let Ok(dir) = scheme_symbol_directory(schemes, id) else {
            return Ok(false);
        };
        if !dir.join(YAML_FILE).is_file()
            && let Some(legacy) = scheme_legacy_symbol_directory(schemes, id)
            && legacy.join(YAML_FILE).is_file()
        {
            return self.refresh_directory(&legacy);
        }
        self.refresh_directory(&dir)
    }

    fn refresh_directory(&mut self, dir: &Path) -> io::Result<bool> {
        let source = dir.join(YAML_FILE);
        let lock = dir.join(SYMBOLS_LOCK);
        // 未变的 YAML（以及 TXT 导入过程中暂时移除的 YAML）也要尊重写锁。
        let _guard = if lock.try_exists()? || source.try_exists()? {
            Some(lock_shared_symbols(dir)?)
        } else {
            None
        };
        let raw = match check_type(dir, true)
            .and_then(|_| check_type(&source, false))
            .and_then(|_| read_optional(&source))
        {
            Ok(raw) => {
                self.read_error = None;
                raw
            }
            Err(error) => {
                let previous = self.read_error.replace(error.kind());
                return if previous == self.read_error {
                    Ok(false)
                } else {
                    Err(error)
                };
            }
        };
        let Some(raw) = raw else {
            self.observed = None;
            self.attempts = 0;
            return Ok(false);
        };
        let stamp = (source, Sha256::digest(&raw).into());
        if self.observed.as_ref() != Some(&stamp) {
            self.observed = Some(stamp);
            self.attempts = 0;
        } else if self.attempts >= MAX_ATTEMPTS {
            return Ok(false);
        }
        match recompile(dir, &raw) {
            // 设置程序正在导入或恢复：没有重复编译，下次可以再取同一版本。
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => Err(err),
            result => {
                if result
                    .as_ref()
                    .is_err_and(|e| e.kind() != io::ErrorKind::InvalidData)
                {
                    self.attempts += 1;
                } else {
                    self.attempts = MAX_ATTEMPTS;
                }
                result
            }
        }
    }
}

fn recompile(dir: &Path, raw: &[u8]) -> io::Result<bool> {
    check_symbol_dir(dir)?;
    let [destination, source, backup] = paths(dir);
    let unchanged = || {
        let current = read_optional(&source)?;
        if current.as_deref() != Some(raw) {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "symbol YAML changed during compilation",
            ));
        }
        Ok(())
    };
    unchanged()?;
    let text = std::str::from_utf8(raw).map_err(|_| invalid_source())?;
    validate_guide_lines(text)?;
    let guide = SymbolGuide::parse(text);
    if guide.is_empty() {
        return Err(invalid_source());
    }
    let bytes = guide.encode_bin()?;
    check_size(&bytes)?;
    if SymbolGuide::decode_bin(&bytes).is_none() {
        return Err(invalid_source());
    }

    if let Some(previous) = read_optional(&destination)? {
        if previous == bytes {
            return Ok(false);
        }
        if SymbolGuide::decode_bin(&previous).is_some() {
            write_atomic(&backup, &previous)?;
        }
    }
    unchanged()?;
    write_atomic(&destination, &bytes)?;
    Ok(true)
}

fn invalid_source() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid shared symbol YAML")
}

/// 即时编辑常留下半行。提前拒绝无效引导项，避免宽松导入解析器只编译一部分。
fn validate_guide_lines(text: &str) -> io::Result<()> {
    let mut sections = super::super::slash_symbols::YamlSectionTracker::default();
    let mut pending_bracket = false;
    let mut pending_list_indent: Option<usize> = None;

    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        if pending_bracket {
            if super::super::slash_symbols::find_closing_bracket(
                crate::punctuation::strip_comment(line),
            )
            .is_some()
            {
                pending_bracket = false;
            }
            continue;
        }
        if let Some(list_ind) = pending_list_indent {
            if indent > list_ind && line.starts_with('-') {
                continue;
            }
            pending_list_indent = None;
        }
        if sections.advance(raw) || !sections.allow_entries() {
            continue;
        }
        if !line.trim_start_matches(['\'', '"']).starts_with(['/', ';']) {
            continue;
        }
        let (key, value) =
            crate::punctuation::split_unquoted(crate::punctuation::strip_comment(line), ':')
                .ok_or_else(invalid_source)?;
        let key = key.trim();
        // 直输标点的裸 / 和 ; 不是引导词条，混合 YAML 不应因此被判无效。
        if matches!(key.trim_matches(['\'', '"']), "/" | ";") && balanced_literal(key) {
            continue;
        }
        let value = value.trim();
        if value.is_empty() {
            if !balanced_literal(key) {
                return Err(invalid_source());
            }
            pending_list_indent = Some(indent);
            continue;
        }
        if value.starts_with('[')
            && super::super::slash_symbols::find_closing_bracket(&value[1..]).is_none()
        {
            if !balanced_literal(key) {
                return Err(invalid_source());
            }
            pending_bracket = true;
            continue;
        }
        if !balanced_literal(key) || !balanced_literal(value) || SymbolGuide::parse(line).is_empty()
        {
            return Err(invalid_source());
        }
    }
    if pending_bracket {
        return Err(invalid_source());
    }
    Ok(())
}

fn balanced_literal(value: &str) -> bool {
    let Some(open) = value.chars().next() else {
        return false;
    };
    let close = match open {
        '[' => ']',
        '{' => '}',
        quote @ ('\'' | '"') => quote,
        // 普通标量可以是任意符号，不能要求括号成对。
        _ => return true,
    };
    if value.len() < 2 || !value.ends_with(close) {
        return false;
    }
    let mut stack = Vec::new();
    let mut quoted = None;
    let mut escaped = false;
    for ch in value.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(quote) = quoted {
            if quote == '"' && ch == '\\' {
                escaped = true;
            } else if ch == quote {
                quoted = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quoted = Some(ch),
            '[' => stack.push(']'),
            '{' => stack.push('}'),
            ']' | '}' if stack.pop() != Some(ch) => return false,
            _ => {}
        }
    }
    quoted.is_none() && stack.is_empty()
}
