//! 辅码码表从哪几处找：老位置 `codes/` 与方案目录 `schemes/`。启动与热加载用同一份，免得两边找的地方不一样。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use yima_dictionary::{AuxCodeLookup, AuxCodeTable};

use super::{AuxSource, STROKE, stroke_word_rules};
use crate::AuxCodeConfig;
use crate::aux_schemes;
use crate::code_schemes::DIR;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuxCodeSources {
    /// 随包的 `.qj` 码表目录。
    pub bundled_codes: Option<PathBuf>,

    /// 用户导入的码表目录（`<用户目录>/codes`）。
    pub user_codes: Option<PathBuf>,

    /// 随包的 `schemes` 目录。
    pub bundled_schemes: Option<PathBuf>,

    /// 用户数据根目录，方案在它的 `schemes/` 下。
    pub user_dir: Option<PathBuf>,
}

impl AuxCodeSources {
    /// 可选的几套，按先后：随包的 `.qj`、导入的 `.qj`、辅码方案（随包、用户）。id 重了的只留前面那套。
    pub fn options(&self) -> Vec<(String, AuxSource)> {
        let mut options: Vec<(String, AuxSource)> = Vec::new();
        for dir in [&self.bundled_codes, &self.user_codes]
            .into_iter()
            .flatten()
        {
            for (stem, path) in super::list(dir) {
                options.push((stem, AuxSource::File(path)));
            }
        }
        for scheme in aux_schemes::list(self.user_dir.as_deref(), self.bundled_schemes.as_deref()) {
            options.push((scheme.id.clone(), AuxSource::Scheme(scheme)));
        }
        let mut seen = Vec::new();
        options.retain(|(id, _)| {
            let fresh = !seen.contains(id);
            seen.push(id.clone());
            fresh
        });
        options
    }

    /// 按 `[aux_code] scheme` 挑一套装上；没有可用的、或那套读不了时为空（辅码不触发）。
    /// 返回列表是 Engine 的接口形状，壳这边至多一张。
    pub fn load(&self, config: &AuxCodeConfig) -> Vec<Arc<dyn AuxCodeLookup>> {
        let options = self.options();
        let Some(id) = config.pick(options.iter().map(|(id, _)| id.as_str())) else {
            return Vec::new();
        };
        if !config.scheme.trim().is_empty() && config.scheme.trim() != id {
            tracing::warn!(chosen = %config.scheme, fallback = id, "选的辅码找不到，改用这一套");
        }
        let Some((_, source)) = options.iter().find(|(option, _)| option == id) else {
            return Vec::new();
        };
        let loaded = match source {
            AuxSource::File(path) if id == STROKE && self.is_bundled(path) => {
                AuxCodeTable::open(path).map(|table| table.with_word_rules(stroke_word_rules()))
            }
            AuxSource::File(path) => AuxCodeTable::open(path),
            AuxSource::Scheme(scheme) => load_scheme_table(scheme)
                .map(|table| table.with_word_rules(scheme.words.clone())),
        };
        match loaded {
            Ok(table) => {
                tracing::info!(id, entries = table.len(), "辅码码表已加载");
                vec![Arc::new(table)]
            }
            Err(error) => {
                tracing::warn!(id, %error, "辅码码表读不了，辅码不生效");
                Vec::new()
            }
        }
    }

    fn is_bundled(&self, path: &std::path::Path) -> bool {
        self.bundled_codes
            .as_deref()
            .is_some_and(|dir| path.parent() == Some(dir))
    }

    /// 用户这边码表的快照（路径、mtime、长度）：`codes/` 里的 `.qj` 与 `schemes/` 下每个方案目录里的文件。
    /// 不解析 `scheme.toml`，轮询时只 stat；半拷进来的文件写完长度才稳定，就地改写也能被发现。
    pub fn snapshot(&self) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
        let mut files: Vec<PathBuf> = self
            .user_codes
            .as_deref()
            .map(|dir| super::list(dir).into_iter().map(|(_, path)| path).collect())
            .unwrap_or_default();
        if let Some(schemes) = self.user_dir.as_ref().map(|dir| dir.join(DIR)) {
            for dir in read_dir(&schemes).filter(|path| path.is_dir()) {
                collect_source_files(&dir, &mut files);
            }
        }
        files.sort();
        files
            .into_iter()
            .filter_map(|path| {
                let metadata = std::fs::metadata(&path).ok()?;
                Some((path, metadata.modified().ok(), metadata.len()))
            })
            .collect()
    }
}

/// 加载辅码方案表：用户文本码表（`.dict.yaml` / `.tsv`）首次编译缓存到 `<方案目录>/build/<stem>.qj`，
/// 后续启动直接 `mmap` 读取；源文件或子目录内文件更新时自动重编。
fn load_scheme_table(
    scheme: &aux_schemes::AuxSchemeEntry,
) -> Result<AuxCodeTable, yima_dictionary::DictionaryError> {
    if scheme.bundled
        || scheme
            .table
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(yima_format::is_dict_ext)
    {
        return AuxCodeTable::from_path(&scheme.table);
    }
    let Some(scheme_dir) = scheme_root_dir(&scheme.table, &scheme.id) else {
        return AuxCodeTable::from_path(&scheme.table);
    };
    let build_dir = scheme_dir.join("build");
    let cached = build_dir.join(format!("{}.ym", scheme.id));
    let table_mtime = std::fs::metadata(&scheme.table)
        .and_then(|m| m.modified())
        .ok();
    let src_mtime = match (table_mtime, latest_source_mtime(scheme_dir)) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    if let Some(fresh_cache) = find_fresh_cache(&build_dir, &scheme.id, src_mtime)
        && let Ok(table) = AuxCodeTable::open(&fresh_cache)
    {
        return Ok(table);
    }
    match yima_dictionary::import_aux_code_table(&scheme.table, &build_dir) {
        Ok(imported) => {
            // 优先落盘为 `build/<id>.qj`；Windows 下旧文件若被 mmap 占用，改用带时间戳后缀的新文件名避开共享锁
            let final_path = if imported.path != cached {
                match std::fs::rename(&imported.path, &cached) {
                    Ok(()) => cached,
                    Err(_) => {
                        let stamp = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.as_millis());
                        let versioned = build_dir.join(format!("{}-{stamp}.ym", scheme.id));
                        if std::fs::rename(&imported.path, &versioned).is_ok() {
                            versioned
                        } else {
                            imported.path
                        }
                    }
                }
            } else {
                imported.path
            };
            cleanup_stale_caches(&build_dir, &scheme.id, &final_path);
            tracing::info!(
                id = %scheme.id,
                output = %final_path.display(),
                entries = imported.report.with_code,
                "已将辅码方案编译为二进制缓存"
            );
            AuxCodeTable::open(&final_path)
        }
        Err(error) => {
            tracing::warn!(id = %scheme.id, %error, "写入 build/*.qj 缓存失败，退回文本加载");
            AuxCodeTable::from_path(&scheme.table)
        }
    }
}

/// 从码表文件路径反推方案根目录（支持 `<schemes>/<id>/<file>` 与 `<schemes>/<id>/dicts/<id>/zi.dict.yaml`）。
fn scheme_root_dir<'a>(table: &'a std::path::Path, id: &str) -> Option<&'a std::path::Path> {
    for ancestor in table.ancestors().skip(1) {
        if ancestor.file_name().and_then(|n| n.to_str()) == Some(id)
            && ancestor
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                == Some(DIR)
        {
            return Some(ancestor);
        }
    }
    table.parent()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_pinyin_simp_four_corner_and_caches_build_qj() {
        let root = std::env::temp_dir().join(format!("yima-pinyin-simp-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let scheme_dir = root.join("schemes/pinyin_simp");
        let zi_dir = scheme_dir.join("dicts/pinyin_simp");
        std::fs::create_dir_all(&zi_dir).unwrap();
        std::fs::write(
            scheme_dir.join("pinyin_simp.dict.yaml"),
            "---\nname: pinyin_simp\nimport_tables:\n  - dicts/pinyin_simp/zi\n...\n",
        )
        .unwrap();
        std::fs::write(
            zi_dir.join("zi.dict.yaml"),
            "---\nname: zi\n...\n啊\ta;ui\t759839\n阿\ta;ui\t11249\n爸\tba;ae\t5000\n爱\tai;iv\t62398\n癌\tai;ou\t42676\n",
        )
        .unwrap();

        let sources = AuxCodeSources {
            bundled_codes: None,
            user_codes: None,
            bundled_schemes: None,
            user_dir: Some(root.clone()),
        };
        let cfg = AuxCodeConfig {
            enabled: true,
            scheme: "pinyin_simp".to_owned(),
            ..Default::default()
        };
        let tables = sources.load(&cfg);
        assert_eq!(tables.len(), 1);
        assert!(scheme_dir.join("build/pinyin_simp.ym").is_file());
        // 单字精确匹配：爱 = iv，癌 = ou
        assert!(tables[0].code_with_prefix("爱", "iv").is_some());
        assert!(tables[0].code_with_prefix("癌", "iv").is_none());
        // 二字词自动按 AaBa 推导：阿(ui) + 爸(ae) = ua
        assert!(tables[0].code_with_prefix("阿爸", "ua").is_some());

        let _ = std::fs::remove_dir_all(&root);
    }
}

/// 递归收集方案目录（跳过 `build/`）下的全部源文件。
fn collect_source_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        for path in read_dir(&cur) {
            if path.is_dir() {
                if path.file_name().is_some_and(|n| n == "build") {
                    continue;
                }
                stack.push(path);
            } else if path.is_file() {
                out.push(path);
            }
        }
    }
}

/// 在 `build/` 中寻找不早于 `src_mtime` 的最新缓存（兼容 `<id>.ym/.qj` 与 `<id>-<stamp>.ym/.qj`）。
fn find_fresh_cache(
    build_dir: &std::path::Path,
    id: &str,
    src_mtime: Option<SystemTime>,
) -> Option<PathBuf> {
    let exact_ym = format!("{id}.ym");
    let exact_qj = format!("{id}.qj");
    let prefix = format!("{id}-");
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for path in read_dir(build_dir) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let matches = name == exact_ym
            || name == exact_qj
            || (name.starts_with(&prefix) && (name.ends_with(".ym") || name.ends_with(".qj")));
        if !matches || !path.is_file() {
            continue;
        }
        let Ok(built) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
            continue;
        };
        if src_mtime.is_some_and(|src| built < src) {
            continue;
        }
        if best.as_ref().is_none_or(|(prev, _)| built > *prev) {
            best = Some((built, path));
        }
    }
    best.map(|(_, path)| path)
}

/// 尽力清理旧版 `<id>-*.ym/.qj` 孤儿缓存（被 mmap 锁住的静默跳过，下次启动自动清理）。
fn cleanup_stale_caches(build_dir: &std::path::Path, id: &str, keep: &std::path::Path) {
    let exact_ym = format!("{id}.ym");
    let exact_qj = format!("{id}.qj");
    let prefix = format!("{id}-");
    for path in read_dir(build_dir) {
        if path == keep {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name == exact_ym
            || name == exact_qj
            || (name.starts_with(&prefix) && (name.ends_with(".ym") || name.ends_with(".qj")))
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// 取方案目录（跳过 `build/`）下所有源文件的最新修改时间。
fn latest_source_mtime(dir: &std::path::Path) -> Option<SystemTime> {
    let mut latest: Option<SystemTime> = None;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        for path in read_dir(&cur) {
            if path.is_dir() {
                if path.file_name().is_some_and(|n| n == "build") {
                    continue;
                }
                stack.push(path);
            } else if let Ok(meta) = std::fs::metadata(&path)
                && let Ok(mtime) = meta.modified()
            {
                latest = Some(latest.map_or(mtime, |prev| prev.max(mtime)));
            }
        }
    }
    latest
}

fn read_dir(dir: &std::path::Path) -> impl Iterator<Item = PathBuf> + use<> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
}
