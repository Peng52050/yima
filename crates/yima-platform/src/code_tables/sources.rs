//! 辅码码表从哪几处找：老位置 `codes/` 与方案目录 `schemes/`。启动与热加载用同一份，免得两边找的地方不一样。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use yima_dictionary::{AuxCodeLookup, AuxCodeTable};

use super::{AuxSource, STROKE, stroke_word_rules};
use crate::AuxCodeConfig;
use crate::aux_schemes;
use crate::code_schemes::DIR;
use crate::scheme_dict_cache::managed::ManagedCache;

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

    /// 可选自定义方案目录覆写（非空时覆盖 `user_dir/schemes`，而 `build/` 仍写入 `user_dir/schemes/<id>/build/`）。
    pub schemes_dir: Option<PathBuf>,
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
        for scheme in aux_schemes::list_in(
            self.user_dir.as_deref(),
            self.schemes_dir.as_deref(),
            self.bundled_schemes.as_deref(),
        ) {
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
        self.load_impl(config, false)
    }

    /// 热重载不以旧索引冒充已经成功编译的新源。
    pub fn load_current(&self, config: &AuxCodeConfig) -> Vec<Arc<dyn AuxCodeLookup>> {
        self.load_impl(config, true)
    }

    fn load_impl(&self, config: &AuxCodeConfig, strict: bool) -> Vec<Arc<dyn AuxCodeLookup>> {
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
            AuxSource::Scheme(scheme) => {
                let local_schemes = self.user_dir.as_deref().map(|u| u.join(DIR));
                load_scheme_table_mode(scheme, local_schemes.as_deref(), strict)
                    .map(|table| table.with_word_rules(scheme.words.clone()))
            }
        };
        match loaded {
            Ok(table) if strict && table.is_empty() => Vec::new(),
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

    /// 试打缓存同时看随包路径、用户源文件和导入的 Rime 子表。
    pub fn preview_stamp(&self, config: &AuxCodeConfig) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
        let mut stamp = self.snapshot();
        let options = self.options();
        if let Some(id) = config.pick(options.iter().map(|(id, _)| id.as_str()))
            && let Some((_, source)) = options.iter().find(|(name, _)| name == id)
        {
            let path = match source {
                AuxSource::File(path) => path,
                AuxSource::Scheme(scheme) => &scheme.table,
            };
            if let Ok(meta) = std::fs::metadata(path) {
                stamp.push((path.clone(), meta.modified().ok(), meta.len()));
            }
        }
        stamp
    }

    /// 设置试打只读取实际选中的码表，不编译缓存或修改源文件。
    pub fn load_for_preview(
        &self,
        config: &AuxCodeConfig,
    ) -> Option<(String, Arc<dyn AuxCodeLookup>)> {
        let options = self.options();
        let id = config.pick(options.iter().map(|(id, _)| id.as_str()))?;
        let (_, source) = options.iter().find(|(name, _)| name == id)?;
        let table = match source {
            AuxSource::File(path) if id == STROKE && self.is_bundled(path) => {
                AuxCodeTable::open(path).map(|table| table.with_word_rules(stroke_word_rules()))
            }
            AuxSource::File(path) => AuxCodeTable::open(path),
            AuxSource::Scheme(scheme) => AuxCodeTable::from_path(&scheme.table)
                .map(|table| table.with_word_rules(scheme.words.clone())),
        }
        .ok()?;
        (!table.is_empty()).then(|| (id.to_owned(), Arc::new(table) as Arc<dyn AuxCodeLookup>))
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

/// 用户方案的单字辅码索引独立于拼音词库与槽位。模式开关不更改缓存键。
fn load_scheme_table_mode(
    scheme: &aux_schemes::AuxSchemeEntry,
    local_schemes_root: Option<&Path>,
    strict: bool,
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
    let build = match local_schemes_root {
        Some(local_schemes)
            if !crate::user_dirs::UserDirs::same_path(scheme_dir, &local_schemes.join(&scheme.id))
                && !crate::user_dirs::UserDirs::new(
                    local_schemes.parent().unwrap_or(local_schemes).to_path_buf(),
                    local_schemes.to_path_buf(),
                )
                .is_external_scheme_dir(scheme_dir) =>
        {
            scheme_dir.join("build")
        }
        Some(local_schemes) => local_schemes.join(&scheme.id).join("build"),
        None => scheme_dir.join("build"),
    };
    let cache =
        ManagedCache::with_build_dir(build.clone(), scheme_dir, &scheme.table, "aux", &scheme.label);
    let compiled = (|| {
        let content = character_index_fingerprint(scheme, scheme_dir)?;
        // 只迁移与当前源指纹完全一致、由旧版创建的索引；不扫旧目录里的任意词库。
        let legacy_dir = build.join("aux");
        let legacy = legacy_dir.join(format!("han-v1-{content:016x}.qj"));
        let owned_build = [build.as_path(), legacy_dir.as_path()]
            .into_iter()
            .all(ordinary_cache_dir);
        let validate = |path: &std::path::Path| open_character_index(path).map(drop);
        let cleanup = |published: &std::path::Path| {
            if owned_build && legacy.is_file() {
                let _ = yima_format::remove_replaced_owned_cache_with_section(
                    &legacy,
                    published,
                    yima_format::Kind::AuxCodeTable,
                    crate::scheme_dict_cache::managed::TAG,
                    validate,
                );
            }
        };
        if let Some((table, path)) = cache.load_current(content, |path| {
            open_character_index(path).map(|table| (table, path.to_owned()))
        }) {
            cleanup(&path);
            return Ok(table);
        }

        cache
            .publish(
                content,
                |stage| {
                    let candidate = stage.join("aux.ym");
                    let copied = owned_build
                        && legacy.is_file()
                        && yima_format::copy_owned_cache_to_stage(
                            &legacy,
                            &candidate,
                            yima_format::Kind::AuxCodeTable,
                            validate,
                        )
                        .is_ok();
                    let path = if copied {
                        candidate
                    } else {
                        yima_dictionary::import_character_aux_code_table(&scheme.table, stage)?.path
                    };
                    if character_index_fingerprint(scheme, scheme_dir)? != content {
                        return Err(yima_dictionary::DictionaryError::Corrupt(
                            "auxiliary sources changed during build",
                        ));
                    }
                    Ok(path)
                },
                |path| open_character_index(path).map(|table| (table, path.to_owned())),
            )
            .map(|(table, published)| {
                cleanup(&published);
                table
            })
            .or_else(|error| {
                (owned_build && !strict)
                    .then(|| open_character_index(&legacy).ok())
                    .flatten()
                    .ok_or(error)
            })
    })();
    match compiled {
        Ok(table) => Ok(table),
        Err(error) if strict => Err(error),
        Err(error) => {
            tracing::warn!(id = %scheme.id, %error, "Could not build character auxiliary index");
            if let Some(table) = cache
                .versions(None)
                .iter()
                .find_map(|path| open_character_index(path).ok())
            {
                return Ok(table);
            }
            // 无法写缓存时仍能直接读源表；引擎只查询其中的单字。
            AuxCodeTable::from_path(&scheme.table)
        }
    }
}

fn ordinary_cache_dir(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            metadata.is_dir() && metadata.file_attributes() & 0x400 == 0
        }
        #[cfg(not(windows))]
        {
            metadata.file_type().is_dir()
        }
    })
}

fn open_character_index(
    path: &std::path::Path,
) -> Result<AuxCodeTable, yima_dictionary::DictionaryError> {
    let table = AuxCodeTable::open(path)?;
    // 旧表可能来自全码导入。仅迁移具有真实单字索引语义的生成缓存。
    if table.is_empty()
        || table.entries().any(|(word, _)| {
            let mut chars = word.chars();
            !chars.next().is_some_and(|ch| {
                matches!(ch as u32,
                    0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x323AF
                )
            }) || chars.next().is_some()
        })
    {
        return Err(yima_dictionary::DictionaryError::Corrupt(
            "invalid character auxiliary index",
        ));
    }
    Ok(table)
}

fn character_index_fingerprint(
    scheme: &aux_schemes::AuxSchemeEntry,
    scheme_dir: &std::path::Path,
) -> Result<u64, yima_dictionary::DictionaryError> {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    use std::io::Read;

    let mut files = Vec::new();
    collect_source_files(scheme_dir, &mut files);
    files.push(scheme.table.clone());
    files.sort();
    files.dedup();
    let mut hash = DefaultHasher::new();
    ("aux-han-v1", &scheme.id, &scheme.table).hash(&mut hash);
    let mut buffer = [0; 64 * 1024];
    for file in files {
        file.hash(&mut hash);
        let mut input = std::io::BufReader::new(std::fs::File::open(file)?);
        loop {
            let n = input.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            buffer[..n].hash(&mut hash);
        }
    }
    Ok(hash.finish())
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

fn read_dir(dir: &std::path::Path) -> impl Iterator<Item = PathBuf> + use<> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_loads_custom_rime_table_without_building_cache() {
        let root =
            std::env::temp_dir().join(format!("yima-preview-readonly-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let scheme = root.join("schemes/pinyin_simp");
        std::fs::create_dir_all(&scheme).unwrap();
        std::fs::write(
            scheme.join("pinyin_simp.dict.yaml"),
            "---\nname: pinyin_simp\n...\n你\tni;rf\t100\n",
        )
        .unwrap();
        let sources = AuxCodeSources {
            user_dir: Some(root.clone()),
            ..Default::default()
        };
        let cfg = AuxCodeConfig {
            enabled: true,
            scheme: "pinyin_simp".to_owned(),
            ..Default::default()
        };
        let (name, table) = sources.load_for_preview(&cfg).unwrap();
        assert_eq!(name, "pinyin_simp");
        assert_eq!(table.codes_of("你"), ["rf"]);
        assert!(!scheme.join("build").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn loads_pinyin_simp_and_caches_character_index() {
        let root =
            std::env::temp_dir().join(format!("yima-pinyin-simp-test-{}", std::process::id()));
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
            schemes_dir: None,
        };
        let cfg = AuxCodeConfig {
            enabled: true,
            scheme: "pinyin_simp".to_owned(),
            ..Default::default()
        };
        let options = sources.options();
        let (_, AuxSource::Scheme(scheme)) = &options[0] else {
            panic!("expected scheme")
        };
        let cache = ManagedCache::new(&scheme_dir, &scheme.table, "aux", &scheme.label);
        let content = character_index_fingerprint(scheme, &scheme_dir).unwrap();
        let legacy_dir = scheme_dir.join("build/aux");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        let imported =
            yima_dictionary::import_character_aux_code_table(&scheme.table, &legacy_dir).unwrap();
        let mut old_bytes = std::fs::read(imported.path).unwrap();
        old_bytes[..8].copy_from_slice(&yima_format::MAGIC_LEGACY);
        let legacy = legacy_dir.join(format!("han-v1-{content:016x}.qj"));
        std::fs::write(&legacy, &old_bytes).unwrap();
        let external = legacy_dir.join("unrelated.qj");
        std::fs::write(&external, &old_bytes).unwrap();
        let tables = sources.load(&cfg);
        assert_eq!(tables.len(), 1);
        assert_eq!(cache.versions(Some(content)).len(), 1);
        let new_bytes = std::fs::read(&cache.versions(Some(content))[0]).unwrap();
        assert_eq!(&new_bytes[..8], &yima_format::MAGIC);
        let before =
            yima_format::Container::open(&external, yima_format::Kind::AuxCodeTable).unwrap();
        let after = yima_format::Container::open(
            &cache.versions(Some(content))[0],
            yima_format::Kind::AuxCodeTable,
        )
        .unwrap();
        assert!(before.matches_with_added_section(&after, crate::scheme_dict_cache::managed::TAG));
        // 结束比对用的映射，否则 Windows 不允许下面的测试覆盖缓存。
        drop(after);
        drop(before);
        assert!(!legacy.exists());
        assert_eq!(std::fs::read(&external).unwrap(), old_bytes);
        // 单字精确匹配：爱 = iv，癌 = ou
        assert!(tables[0].code_with_prefix("爱", "iv").is_some());
        assert!(tables[0].code_with_prefix("癌", "iv").is_none());
        // 二字词自动按 AaBa 推导：阿(ui) + 爸(ae) = ua
        assert!(tables[0].code_with_prefix("阿爸", "ua").is_some());

        // 损坏的同名索引由源重建；随后坏源不能覆盖上一版。
        drop(tables);
        let cached = cache.versions(None).into_iter().next().unwrap();
        std::fs::write(&cached, b"damaged").unwrap();
        assert!(sources.load(&cfg)[0].code_with_prefix("爱", "iv").is_some());
        std::fs::write(zi_dir.join("zi.dict.yaml"), "invalid").unwrap();
        assert!(sources.load(&cfg)[0].code_with_prefix("爱", "iv").is_some());
        assert_eq!(std::fs::read(&external).unwrap(), old_bytes);

        let _ = std::fs::remove_dir_all(&root);
    }
}
