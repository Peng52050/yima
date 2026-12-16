//! 方案 build 目录的可读名称、不可变发布与有限版本保留。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use yima_dictionary::DictionaryError;
use yima_format::{DICT_EXTENSION, FORMAT_VERSION};

/// 改变编译规则或路径布局时升版；旧布局不由新缓存清理。
const CACHE_REVISION: u8 = 2;

/// 当前版之外，按不同源内容最多保留两个通过校验的回退版本。
const PREVIOUS_LIMIT: usize = 2;

/// 独占命名空间之内，同一方案、同一源路径、同一数据种类的一串版本。
pub(crate) struct ManagedCache {
    dir: PathBuf,

    category: String,

    identity: String,

    heading: String,
}

impl ManagedCache {
    pub(crate) fn new(scheme_dir: &Path, source: &Path, category: &str, name: &str) -> Self {
        let build = scheme_dir.join("build");
        // 规范化目录而非最后一级路径：源被删掉时仍能找到同一缓存。
        let identity_path = source.parent().zip(source.file_name()).map_or_else(
            || source.to_owned(),
            |(parent, file)| {
                parent
                    .canonicalize()
                    .unwrap_or_else(|_| parent.to_owned())
                    .join(file)
            },
        );
        let mut hash = 0xcbf2_9ce4_8422_2325;
        for byte in identity_path.as_os_str().as_encoded_bytes() {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        let safe_name = safe_name(name)
            .or_else(|| {
                scheme_dir
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(safe_name)
            })
            .unwrap_or_else(|| "scheme".to_owned());
        Self {
            dir: build.join(format!("yima-cache-v{CACHE_REVISION}-qj{FORMAT_VERSION}")),
            category: category.to_owned(),
            identity: format!("{hash:016x}"),
            heading: safe_name,
        }
    }

    /// 按时间倒序，同内容只命中当前显示名；失败回退从同源的任意显示名查找。
    pub(crate) fn versions(&self, content: Option<u64>) -> Vec<PathBuf> {
        self.records()
            .into_iter()
            .filter_map(|(path, heading, fingerprint)| {
                (content.is_none_or(|expected| heading == self.heading && fingerprint == expected))
                    .then_some(path)
            })
            .collect()
    }

    /// 正常命中时也回收之前被占用而未能清理的旧版本；不处理更新的并发版本。
    pub(crate) fn load_current<T>(
        &self,
        content: u64,
        open: impl Fn(&Path) -> Result<T, DictionaryError>,
    ) -> Option<T> {
        let records = self.records();
        let label = self.label_directory();
        let (index, current) =
            records
                .iter()
                .enumerate()
                .find_map(|(index, (path, name, fingerprint))| {
                    if name != &self.heading
                        || *fingerprint != content
                        || path.ancestors().nth(2) != Some(label.as_path())
                    {
                        return None;
                    }
                    open(path).ok().map(|current| (index, current))
                })?;
        self.prune(&records[index + 1..], content, &open);
        Some(current)
    }

    fn records(&self) -> Vec<(PathBuf, String, u64)> {
        let build = self.build_directory();
        if !real_dir(build) {
            return Vec::new();
        }
        let label_suffix = self.label_suffix();
        let mut found = Vec::new();
        // 兼容旧命名空间的版本；新缓存的可读目录直接放在 build 下。
        for (root, legacy) in [(build, false), (self.dir.as_path(), true)] {
            if !real_dir(root) {
                continue;
            }
            let Ok(labels) = fs::read_dir(root) else {
                continue;
            };
            for label in labels.flatten() {
                let label = label.path();
                let Some(name) = label.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                let display = match name.strip_suffix(&label_suffix) {
                    Some(name) => name,
                    None if legacy => name,
                    None => continue,
                };
                if safe_name(display).as_deref() != Some(display) || !real_dir(&label) {
                    continue;
                }
                let Ok(versions) = fs::read_dir(&label) else {
                    continue;
                };
                for entry in versions.flatten() {
                    let name = entry.file_name();
                    let Some((content, label_hash, generation)) =
                        name.to_str().and_then(|name| self.parse_generation(name))
                    else {
                        continue;
                    };
                    if yima_format::hash::stable_hash(display) != label_hash
                        || !real_dir(&entry.path())
                    {
                        continue;
                    }
                    let path = entry.path().join(format!("{display}.{DICT_EXTENSION}"));
                    if real_file(&path) {
                        found.push((generation.to_owned(), path, display.to_owned(), content));
                    }
                }
            }
        }
        found.sort_unstable_by(|a, b| b.cmp(a));
        found
            .into_iter()
            .map(|(_, path, heading, content)| (path, heading, content))
            .collect()
    }

    fn parse_generation<'a>(&self, dir: &'a str) -> Option<(u64, u64, &'a str)> {
        let mut fields = dir.split("--");
        let (category, identity, content, label, generation) = (
            fields.next()?,
            fields.next()?,
            fields.next()?,
            fields.next()?,
            fields.next()?,
        );
        if fields.next().is_some()
            || generation.len() != 32
            || !generation.bytes().all(|byte| byte.is_ascii_hexdigit())
            || identity != self.identity
            || category != self.category
            || content.len() != 16
            || label.len() != 16
        {
            return None;
        }
        Some((
            u64::from_str_radix(content, 16).ok()?,
            u64::from_str_radix(label, 16).ok()?,
            generation,
        ))
    }

    /// 先建临时文件并校验，再发布不可变的新一代；只清理旧快照中已验证的缓存。
    pub(crate) fn publish<T>(
        &self,
        content: u64,
        build: impl FnOnce(&Path) -> Result<PathBuf, DictionaryError>,
        open: impl Fn(&Path) -> Result<T, DictionaryError>,
    ) -> Result<T, DictionaryError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let build_dir = self.build_directory();
        ensure_dir(build_dir)?;
        let previous = self.records();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let now = u64::try_from(now).unwrap_or(u64::MAX);
        let generation = format!(
            "{now:016x}{:08x}{:08x}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed) as u32
        );
        let stage = build_dir.join(format!(".yima-stage-{generation}"));
        fs::create_dir(&stage)?;
        let result = (|| {
            let candidate = build(&stage)?;
            // 释放暂存映射再发布，绝不覆盖读者正在使用的版本。
            drop(open(&candidate)?);
            let label = self.label_directory();
            ensure_dir(&label)?;
            let version = label.join(format!(
                "{}--{}--{content:016x}--{:016x}--{generation}",
                self.category,
                self.identity,
                yima_format::hash::stable_hash(&self.heading)
            ));
            let output = stage.join("publish");
            fs::create_dir(&output)?;
            let file = format!("{}.{DICT_EXTENSION}", self.heading);
            fs::rename(candidate, output.join(&file))?;
            #[cfg(unix)]
            fs::File::open(&output)?.sync_all()?;
            // 同一代暂存目录为本次构建独占，已有的版本目录绝不替换。
            if !fs::symlink_metadata(&version).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "scheme cache generation exists",
                )
                .into());
            }
            fs::rename(output, &version)?;
            let current = open(&version.join(file))?;
            #[cfg(unix)]
            {
                fs::File::open(&label)?.sync_all()?;
                fs::File::open(build_dir)?.sync_all()?;
            }
            self.prune(&previous, content, &open);
            Ok(current)
        })();
        let _ = fs::remove_dir_all(&stage);
        result
    }

    fn build_directory(&self) -> &Path {
        self.dir.parent().expect("cache has a build parent")
    }

    fn label_directory(&self) -> PathBuf {
        self.build_directory()
            .join(format!("{}{}", self.heading, self.label_suffix()))
    }

    fn label_suffix(&self) -> String {
        format!(" [{}-{}]", self.category, self.identity)
    }

    /// 最多保留两个不同内容上版。Windows 文件仍被占用时留待后续清理。
    fn prune<T>(
        &self,
        older: &[(PathBuf, String, u64)],
        content: u64,
        open: &impl Fn(&Path) -> Result<T, DictionaryError>,
    ) {
        // 正常保留范围内无需额外映射；同内容重复版本仍会被检验并回收。
        let mut retained_previous = [None; PREVIOUS_LIMIT];
        if older.len() <= PREVIOUS_LIMIT
            && older.iter().enumerate().all(|(i, (_, _, fingerprint))| {
                *fingerprint != content
                    && !older[..i].iter().any(|(_, _, seen)| seen == fingerprint)
            })
        {
            return;
        }
        for (path, _, fingerprint) in older {
            // 除文件格式外还检查整个生成目录层级，不进入后来被换成链接的目录。
            if !path.ancestors().skip(1).take(4).all(real_dir)
                || !real_file(path)
                || open(path).is_err()
            {
                continue;
            }
            if *fingerprint != content
                && !retained_previous.contains(&Some(*fingerprint))
                && let Some(slot) = retained_previous.iter_mut().find(|slot| slot.is_none())
            {
                *slot = Some(*fingerprint);
                continue;
            }
            if fs::remove_file(path).is_ok()
                && let Some(version) = path.parent()
                && fs::remove_dir(version).is_ok()
                && let Some(label) = version.parent()
                && (label.parent() == Some(self.dir.as_path())
                    || label.parent() == Some(self.build_directory()))
            {
                let _ = fs::remove_dir(label);
                // 只有旧命名空间内真的空了才去掉它，不扫手工文件或其他版本。
                if label.parent() == Some(self.dir.as_path()) {
                    let _ = fs::remove_dir(&self.dir);
                }
            }
        }
    }
}

fn safe_name(name: &str) -> Option<String> {
    let mut safe = String::new();
    for ch in name.trim().chars() {
        let ch = if ch.is_control()
            || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}')
        {
            '_'
        } else {
            ch
        };
        // 控制整条 Windows 路径长度，不截断 Unicode 标量。
        if safe.len() + ch.len_utf8() > 72 {
            break;
        }
        safe.push(ch);
    }
    let safe = safe.trim_matches(['.', ' ']);
    if safe.is_empty() {
        return None;
    }
    let first = safe
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let is_reserved = matches!(
        first.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || first
        .strip_prefix("COM")
        .or_else(|| first.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    let mut safe = safe.to_owned();
    if is_reserved {
        if safe.len() == 72 {
            safe.pop();
        }
        safe.insert(0, '_');
    }
    Some(safe)
}

fn ensure_dir(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && real_dir(path) => Ok(()),
        Err(error) => Err(error),
    }
}

fn ordinary(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // 符号链接、junction 和其他重解析点均不得作为清理目录或候选文件。
        metadata.file_attributes() & 0x400 == 0
    }
    #[cfg(not(windows))]
    {
        !metadata.file_type().is_symlink()
    }
}

pub(super) fn real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && ordinary(&meta))
}

pub(super) fn real_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && ordinary(&meta))
}
