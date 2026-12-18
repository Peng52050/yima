//! 方案 build 目录的可读名称、不可变发布与有限版本保留。

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use yima_dictionary::DictionaryError;
use yima_format::{Container, DICT_EXTENSION, FORMAT_VERSION, Kind, MAGIC};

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
        Self::with_build_dir(scheme_dir.join("build"), scheme_dir, source, category, name)
    }

    pub(crate) fn with_build_dir(
        build: PathBuf,
        scheme_dir: &Path,
        source: &Path,
        category: &str,
        name: &str,
    ) -> Self {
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

    /// 优先读取最近的有效平铺缓存，兼容上一版生成目录。
    pub(crate) fn versions(&self, content: Option<u64>) -> Vec<PathBuf> {
        let mut files: Vec<_> = self
            .flat_records()
            .into_iter()
            .map(|(path, record)| (record.generation, path, record.heading, record.content))
            .chain(self.legacy_records())
            .collect();
        files.sort_unstable_by(|a, b| b.cmp(a));
        files
            .into_iter()
            .filter_map(|(_, path, heading, fingerprint)| {
                content
                    .is_none_or(|expected| heading == self.heading && fingerprint == expected)
                    .then_some(path)
            })
            .collect()
    }

    /// 如果使用的是之前因 Windows 占用而发布的带日期版本，尝试提升为正式文件名。
    pub(crate) fn load_current<T>(
        &self,
        content: u64,
        open: impl Fn(&Path) -> Result<T, DictionaryError>,
    ) -> Option<T> {
        let mut files = self.flat_records();
        files.sort_unstable_by(|a, b| b.1.generation.cmp(&a.1.generation));
        for (path, record) in files {
            if record.content != content || record.heading != self.heading {
                continue;
            }
            let Ok(current) = open(&path) else { continue };
            let Ok(_lock) = self.lock(false) else {
                return Some(current);
            };
            let Ok(target) = self.active_path() else {
                return Some(current);
            };
            if self
                .read_record(&path)
                .is_none_or(|found| found.generation != record.generation)
            {
                continue;
            }
            if record.is_backup(&path, &self.suffix())
                && self
                    .read_record(&target)
                    .is_some_and(|old| old.content != content && old.generation > record.generation)
            {
                // 用户回滚为更旧的源内容：重建为新的发布代，不把历史时间误当成当前。
                continue;
            }
            // 旧版真实 mmap 不替换；成功后重新打开正式路径，失败仍能加载校验过的日期版本。
            let current = if path != target && record.is_backup(&path, &self.suffix()) {
                drop(current);
                if self.promote(&path, &target, &record, &open).is_ok() {
                    if let Ok(value) = open(&target) {
                        self.retry_legacy(&record, &open);
                        self.prune_flat(&target, content, &open);
                        return Some(value);
                    }
                    continue;
                }
                match open(&path) {
                    Ok(value) => value,
                    Err(_) => continue,
                }
            } else {
                current
            };
            self.retry_legacy(&record, &open);
            self.prune_flat(&path, content, &open);
            return Some(current);
        }
        None
    }

    fn legacy_records(&self) -> Vec<(String, PathBuf, String, u64)> {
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

    /// 先构建、校验，再以同卷原子改名发布，永远不就地改写二进制。
    pub(crate) fn publish<T>(
        &self,
        content: u64,
        build: impl FnOnce(&Path) -> Result<PathBuf, DictionaryError>,
        open: impl Fn(&Path) -> Result<T, DictionaryError>,
    ) -> Result<T, DictionaryError> {
        let root = self.build_directory();
        ensure_dir(root)?;
        let generation = generation();
        let stage = root.join(format!(".yima-stage-{generation}"));
        fs::create_dir(&stage)?;
        let result = (|| {
            let candidate = build(&stage)?;
            drop(open(&candidate)?);
            let record = Record {
                generation,
                heading: self.heading.clone(),
                content,
            };
            let kind = self.kind()?;
            let tagged = stage.join("verified.ym");
            Container::open(&candidate, kind)?.write_copy_with_section(
                &tagged,
                TAG,
                &self.encode(&record),
            )?;
            drop(open(&tagged)?);
            let _lock = self.lock(true)?;
            let target = self.active_path()?;
            let active = match self.promote(&tagged, &target, &record, &open) {
                Ok(()) => target,
                Err(_) => {
                    let backup = self.available_backup(&record)?;
                    fs::rename(&tagged, &backup)?;
                    backup
                }
            };
            let loaded = open(&active)?;
            self.flatten_legacy(&record, &stage, &open);
            self.prune_flat(&active, content, &open);
            #[cfg(unix)]
            fs::File::open(root)?.sync_all()?;
            Ok(loaded)
        })();
        let _ = fs::remove_dir_all(stage);
        result
    }

    fn kind(&self) -> Result<Kind, DictionaryError> {
        match self.category.as_str() {
            "dict" => Ok(Kind::Dictionary),
            "aux" => Ok(Kind::AuxCodeTable),
            "shape" => Ok(Kind::CodeTable),
            _ => Err(DictionaryError::Corrupt("unknown scheme cache kind")),
        }
    }

    fn suffix(&self) -> String {
        format!(" [{}-{}]", self.category, self.identity)
    }

    fn encode(&self, record: &Record) -> Vec<u8> {
        format!(
            "flat-1\n{}\n{}\n{}\n{:016x}\n{}",
            self.category, self.identity, record.generation, record.content, record.heading
        )
        .into_bytes()
    }

    /// 只管理带本源标识、且与正规文件名相符的 YIMA 容器。
    fn read_record(&self, path: &Path) -> Option<Record> {
        if !real_file(path) || path.extension()?.to_str()? != DICT_EXTENSION {
            return None;
        }
        let mut magic = [0; MAGIC.len()];
        fs::File::open(path).ok()?.read_exact(&mut magic).ok()?;
        if magic != MAGIC {
            return None;
        }
        let blob = Container::open_without_prefetch(path, self.kind().ok()?).ok()?;
        let ownership = blob.bytes(TAG).ok()?;
        if ownership.len() > 170 {
            return None;
        }
        let mut fields = std::str::from_utf8(ownership).ok()?.split('\n');
        if fields.next()? != "flat-1"
            || fields.next()? != self.category
            || fields.next()? != self.identity
        {
            return None;
        }
        let generation = fields.next()?;
        let content = fields.next()?;
        let heading = fields.next()?;
        if !hex(generation, 32)
            || !hex(content, 16)
            || fields.next().is_some()
            || safe_name(heading).as_deref() != Some(heading)
        {
            return None;
        }
        let record = Record {
            generation: generation.to_owned(),
            content: u64::from_str_radix(content, 16).ok()?,
            heading: heading.to_owned(),
        };
        let name = path.file_stem()?.to_str()?;
        (name == record.heading
            || name == format!("{}{}", record.heading, self.suffix())
            || record.is_backup(path, &self.suffix()))
        .then_some(record)
    }

    fn flat_records(&self) -> Vec<(PathBuf, Record)> {
        let root = self.build_directory();
        if !real_dir(root) {
            return Vec::new();
        }
        fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                self.read_record(&path).map(|record| (path, record))
            })
            .collect()
    }

    fn active_path(&self) -> io::Result<PathBuf> {
        let root = self.build_directory();
        for stem in [
            self.heading.clone(),
            format!("{}{}", self.heading, self.suffix()),
        ] {
            let path = root.join(format!("{stem}.{DICT_EXTENSION}"));
            if missing(&path) || self.read_record(&path).is_some() {
                return Ok(path);
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "scheme cache filename occupied",
        ))
    }

    fn available_backup(&self, record: &Record) -> io::Result<PathBuf> {
        let root = self.build_directory();
        let date = record
            .local_hour()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid cache clock"))?;
        let mut stems = [
            record.heading.clone(),
            format!("{}{}", record.heading, self.suffix()),
        ];
        let bare = root.join(format!("{}.{DICT_EXTENSION}", record.heading));
        if !missing(&bare) && self.read_record(&bare).is_none() {
            stems.swap(0, 1);
        }
        for stem in stems {
            let path = root.join(format!("{stem}-{date}.{DICT_EXTENSION}"));
            if missing(&path) {
                return Ok(path);
            }
            if let Some(other) = self.read_record(&path)
                && other.generation == record.generation
            {
                return Ok(path);
            }
            let unique = root.join(format!(
                "{stem}-{date}-{}.{DICT_EXTENSION}",
                record.generation
            ));
            if missing(&unique) {
                return Ok(unique);
            }
            if let Some(other) = self.read_record(&unique)
                && other.generation == record.generation
            {
                return Ok(unique);
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "scheme cache backup name occupied",
        ))
    }

    fn promote<T>(
        &self,
        candidate: &Path,
        target: &Path,
        next: &Record,
        open: &impl Fn(&Path) -> Result<T, DictionaryError>,
    ) -> Result<(), DictionaryError> {
        if !missing(target) {
            let old = self.read_record(target).ok_or_else(|| {
                io::Error::new(io::ErrorKind::AlreadyExists, "unmanaged scheme cache file")
            })?;
            // 旧文件如果损坏则不把它记为可恢复版本；映射失败仍不破坏原件。
            if old.content != next.content && open(target).is_ok() {
                let backup = self.available_backup(&old)?;
                if missing(&backup) {
                    // 硬链接不改动 Windows 上正在映射的文件；不支持时先完整复制并验证。
                    if fs::hard_link(target, &backup).is_err() {
                        let temporary = self
                            .build_directory()
                            .join(format!(".yima-copy-{}.tmp", generation()));
                        let result = (|| {
                            fs::copy(target, &temporary)?;
                            fs::File::options()
                                .write(true)
                                .open(&temporary)?
                                .sync_all()?;
                            drop(open(&temporary)?);
                            fs::rename(&temporary, &backup)?;
                            Ok::<_, DictionaryError>(())
                        })();
                        let _ = fs::remove_file(temporary);
                        result?;
                    }
                }
                drop(open(&backup)?);
            }
        }
        fs::rename(candidate, target)?;
        Ok(())
    }

    fn retry_legacy<T>(
        &self,
        record: &Record,
        open: &impl Fn(&Path) -> Result<T, DictionaryError>,
    ) {
        if self.legacy_records().is_empty() {
            return;
        }
        let stage = self
            .build_directory()
            .join(format!(".yima-stage-{}", generation()));
        if fs::create_dir(&stage).is_ok() {
            self.flatten_legacy(record, &stage, open);
            let _ = fs::remove_dir_all(stage);
        }
    }

    fn flatten_legacy<T>(
        &self,
        current: &Record,
        stage: &Path,
        open: &impl Fn(&Path) -> Result<T, DictionaryError>,
    ) {
        let mut keep = BTreeSet::from([current.content]);
        for (path, r) in self.flat_records() {
            if open(&path).is_ok() {
                keep.insert(r.content);
            }
        }
        for (generation, path, heading, content) in self.legacy_records() {
            if !path.ancestors().skip(1).take(4).all(real_dir) || open(&path).is_err() {
                continue;
            }
            let duplicate = keep.contains(&content);
            let full = keep.len() > PREVIOUS_LIMIT;
            let moved = !duplicate
                && !full
                && (|| -> Result<(), DictionaryError> {
                    let record = Record {
                        generation,
                        content,
                        heading,
                    };
                    let destination = self.available_backup(&record)?;
                    if missing(&destination) {
                        let tagged = stage.join("legacy.ym");
                        let result = (|| {
                            Container::open(&path, self.kind()?)?.write_copy_with_section(
                                &tagged,
                                TAG,
                                &self.encode(&record),
                            )?;
                            drop(open(&tagged)?);
                            fs::rename(&tagged, &destination)?;
                            Ok::<_, DictionaryError>(())
                        })();
                        let _ = fs::remove_file(tagged);
                        result?;
                    }
                    drop(open(&destination)?);
                    Ok(())
                })()
                .is_ok();
            if moved {
                keep.insert(content);
            }
            if (duplicate || full || moved) && fs::remove_file(&path).is_ok() {
                let mut parents = path.ancestors().skip(1);
                if let (Some(version), Some(label)) = (parents.next(), parents.next())
                    && fs::remove_dir(version).is_ok()
                    && fs::remove_dir(label).is_ok()
                    && label.parent() == Some(self.dir.as_path())
                {
                    let _ = fs::remove_dir(&self.dir);
                }
            }
        }
    }

    fn prune_flat<T>(
        &self,
        selected: &Path,
        content: u64,
        open: &impl Fn(&Path) -> Result<T, DictionaryError>,
    ) {
        let mut records = self.flat_records();
        if records.len() <= PREVIOUS_LIMIT + 1
            && records
                .iter()
                .map(|(_, record)| record.content)
                .collect::<BTreeSet<_>>()
                .len()
                == records.len()
        {
            return;
        }
        records.sort_unstable_by(|a, b| b.1.generation.cmp(&a.1.generation));
        let mut retained = BTreeSet::from([content]);
        // Windows 占用时正式旧版本与正在用的日期文件各占一份，不能误删正式旧版本。
        let pending = self
            .active_path()
            .ok()
            .filter(|path| path != selected && path.is_file());
        if let Some(path) = &pending
            && let Some(record) = self.read_record(path)
        {
            retained.insert(record.content);
        }
        let mut kept = 1 + usize::from(pending.is_some());
        for (path, record) in records {
            if path == selected || pending.as_ref() == Some(&path) {
                continue;
            }
            if open(&path).is_err() {
                continue;
            }
            if kept <= PREVIOUS_LIMIT && retained.insert(record.content) {
                kept += 1;
                continue;
            }
            // 清理仅尝试可读的本源二进制；锁定时保留，下次重试。
            let _ = fs::remove_file(path);
        }
    }

    fn lock(&self, wait: bool) -> io::Result<fs::File> {
        let path = self.build_directory().join(".yima-build.lock");
        let mut options = fs::File::options();
        options.read(true).write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // 唯一常驻锁文件在资源管理器中不占用户的文件列表。
            options.attributes(0x2);
        }
        let file = match options.clone().create_new(true).open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && real_file(&path) => {
                options.open(&path)?
            }
            Err(error) => return Err(error),
        };
        if wait {
            // 已完成重建的发布方可等待前一笔改名；纯读命中从不等待。
            file.lock()?;
        } else {
            file.try_lock()
                .map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))?;
        }
        Ok(file)
    }

    #[cfg(test)]
    pub(super) fn legacy_file_for_test(&self, content: u64) -> PathBuf {
        let stamp = format!("{:016x}{:016x}", 1_700_000_000_000_000_000u64, 7);
        self.dir
            .join(&self.heading)
            .join(format!(
                "{}--{}--{content:016x}--{:016x}--{stamp}",
                self.category,
                self.identity,
                yima_format::hash::stable_hash(&self.heading)
            ))
            .join(format!("{}.ym", self.heading))
    }

    #[cfg(test)]
    pub(super) fn duplicate_backup_for_test(&self, path: &Path) -> PathBuf {
        let record = self.read_record(path).unwrap();
        self.available_backup(&record).unwrap()
    }

    fn build_directory(&self) -> &Path {
        self.dir.parent().expect("cache has a build parent")
    }

    fn label_suffix(&self) -> String {
        self.suffix()
    }
}

pub(crate) const TAG: [u8; 4] = *b"YCCH";

#[derive(Debug)]
struct Record {
    generation: String,
    heading: String,
    content: u64,
}

impl Record {
    fn local_hour(&self) -> Option<String> {
        self.hour_in(&jiff::tz::TimeZone::system())
    }

    fn utc_hour(&self) -> Option<String> {
        self.hour_in(&jiff::tz::TimeZone::UTC)
    }

    fn hour_in(&self, tz: &jiff::tz::TimeZone) -> Option<String> {
        let nanos = u64::from_str_radix(self.generation.get(..16)?, 16).ok()?;
        let ts = jiff::Timestamp::from_nanosecond(i128::from(nanos)).ok()?;
        Some(
            ts.to_zoned_datetime(tz.clone())
                .strftime("%Y%m%d%H")
                .to_string(),
        )
    }

    fn is_backup(&self, path: &Path, suffix: &str) -> bool {
        let Some(name) = path.file_stem().and_then(|v| v.to_str()) else {
            return false;
        };
        let mut dates = Vec::new();
        if let Some(local) = self.local_hour() {
            dates.push(local);
        }
        if let Some(utc) = self.utc_hour()
            && !dates.contains(&utc)
        {
            dates.push(utc);
        }
        if dates.is_empty() {
            return false;
        }
        for date in &dates {
            for stem in [&self.heading, &format!("{}{}", self.heading, suffix)] {
                let prefix = format!("{stem}-{date}");
                if name == prefix || name == format!("{prefix}-{}", self.generation) {
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::Record;

    #[test]
    fn hour_in_formats_local_timezone_and_utc_consistently() {
        // 2026-12-16 14:30:00 UTC == 2026-12-16 22:30:00 UTC+8 (epoch nanos = 1797431400 * 1e9)
        let nanos: u64 = 1_797_431_400_000_000_000;
        let record = Record {
            generation: format!("{nanos:016x}00000000"),
            heading: "pinyin_simp".to_owned(),
            content: 1,
        };
        assert_eq!(
            record.hour_in(&jiff::tz::TimeZone::UTC).as_deref(),
            Some("2026121614")
        );
        let east8 = jiff::tz::TimeZone::fixed(jiff::tz::offset(8));
        assert_eq!(record.hour_in(&east8).as_deref(), Some("2026121622"));
    }
}

fn hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn missing(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

fn generation() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "{:016x}{:08x}{:08x}",
        u64::try_from(nanos).unwrap_or(u64::MAX),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed) as u32
    )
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
