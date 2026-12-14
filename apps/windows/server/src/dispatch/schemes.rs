//! 输入方案的装载：拼音侧（内置或用户双拼）与形码侧按配置找出来挂到引擎上。
//!
//! 随包方案在安装目录的 `data/generated/schemes/`（词库仓库发的 `<id>.qj`），用户方案在 `%APPDATA%\Yima\schemes\<id>\`，
//! 找法与「没变不重读」见 [`yima_platform::SchemeSlot`]。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use yima_platform::Config;

use super::Router;

/// 随包的方案目录：dicts-fetch 把词库仓库的码表解到这里，安装目录与开发布局是同一个相对路径。
const BUNDLED_SCHEMES: &str = "data/generated/schemes";

/// 随包的方案目录；不在为 `None`。
pub fn find_bundled_schemes(bundled_root: &Path) -> Option<PathBuf> {
    let dir = bundled_root.join(BUNDLED_SCHEMES);
    dir.is_dir().then_some(dir)
}

impl Router {
    fn resolve_user_dirs(&self) -> Option<yima_platform::UserDirs> {
        self.reload
            .as_ref()
            .and_then(|r| r.dirs.user.clone())
            .or_else(yima_platform::dirs::user_dirs)
    }

    /// 启动时把随包方案目录交给路由器，并按当前配置装配一次。
    pub fn configure_schemes(&mut self, config: &Config, bundled_schemes: Option<PathBuf>) {
        self.configure_schemes_in(config, bundled_schemes, None);
    }

    fn configure_schemes_in(
        &mut self,
        config: &Config,
        bundled_schemes: Option<PathBuf>,
        user_dirs: Option<&yima_platform::UserDirs>,
    ) {
        self.bundled_schemes = bundled_schemes;
        self.reload_schemes_in(config, user_dirs);
        self.apply_custom_rime_aux_in(config, user_dirs);
        self.apply_reverse_tables_in(config, user_dirs);
    }

    /// 主题与启动日志显示的方案名（单开全拼也写「全拼」）。
    pub fn scheme_name(&self) -> String {
        self.scheme_slot.scheme_name(self.config.scheme)
    }

    /// 热加载：按新配置的两条轴重新装配；方案与码表都没变时不重读码表。
    pub(super) fn reload_schemes(&mut self, config: &Config) {
        self.reload_schemes_in(config, None);
    }

    fn reload_schemes_in(
        &mut self,
        config: &Config,
        user_dirs: Option<&yima_platform::UserDirs>,
    ) {
        let custom = user_dirs
            .cloned()
            .or_else(|| self.resolve_user_dirs())
            .map(|dirs| dirs.custom());
        self.scheme_slot.apply(
            &mut self.engine,
            config,
            custom.as_deref(),
            self.bundled_schemes.as_deref(),
        );
    }

    /// 若当前方案选了 `user/schemes/<id>` 下的 Rime `;` 辅码方案（如 `pinyin_simp`），
    /// 自动编译缓存并挂载辅码表，同时应用 `schemes.toml` 中的 `dicts` 与 `[scheme.overlay]`（启动与热加载共用）。
    pub(super) fn apply_custom_rime_aux(&mut self, config: &Config) {
        self.apply_custom_rime_aux_in(config, None);
    }

    fn apply_custom_rime_aux_in(
        &mut self,
        config: &Config,
        user_dirs: Option<&yima_platform::UserDirs>,
    ) {
        let Some(user_dirs) = user_dirs.cloned().or_else(|| self.resolve_user_dirs()) else {
            return;
        };
        let custom_root = user_dirs.custom();
        let schemes_dir = custom_root.join("schemes");
        let manifest = yima_platform::scheme_manifest::SchemeManifest::load(&schemes_dir);

        // 双拼/主方案轴与独立辅码轴正交解耦：仅当用户未在 `[aux_code]` 显式指定独立辅码方案时，
        // 才兼容旧版 `scheme = "<rime_aux_id>"` 自动挂载。
        let has_explicit_aux =
            config.aux_code.enabled && !config.aux_code.scheme.trim().is_empty();
        if !has_explicit_aux
            && let Some(custom_id) = config.general.custom_shuangpin()
        {
            let scheme_dir = manifest
                .find(&custom_id, yima_platform::aux_schemes::KIND)
                .and_then(|m| m.resolve_path(&schemes_dir))
                .unwrap_or_else(|| schemes_dir.join(&custom_id));
            let has_rime_aux = yima_platform::aux_schemes::from_dir(&scheme_dir).is_some()
                || scheme_dir.join(format!("{custom_id}.dict.yaml")).is_file()
                || scheme_dir.join("dicts").is_dir();
            if has_rime_aux {
                let sources = yima_platform::code_tables::AuxCodeSources {
                    bundled_codes: None,
                    user_codes: Some(user_dirs.code_tables()),
                    bundled_schemes: self.bundled_schemes.clone(),
                    user_dir: Some(custom_root.clone()),
                };
                if sources.options().iter().any(|(id, _)| id == &custom_id) {
                    let mut aux_cfg = config.aux_code.clone();
                    aux_cfg.enabled = true;
                    aux_cfg.scheme = custom_id;
                    let tables = sources.load(&aux_cfg);
                    if !tables.is_empty() {
                        let sep = config.aux_code.separator_char();
                        self.engine.set_aux_codes(tables);
                        self.engine.set_aux_enabled(true);
                        self.engine.set_aux_alphabet(&config.aux_code.alphabet);
                        self.engine.set_aux_mode(yima_core::AuxCodeMode::Trigger);
                        self.engine
                            .set_aux_code_key(sep, config.general.page_keys());
                        self.config.aux_code_key = self.engine.aux_code_key();
                    }
                }
            }
        }

        // 应用 `schemes.toml` 中的 `dicts` 逐表独立增量缓存与方案级 `[scheme.overlay]` 覆盖
        let active_scheme_id = if config.general.scheme().is_on() {
            let trimmed = config.general.scheme.trim();
            if trimmed.is_empty() {
                "pinyin".to_owned()
            } else {
                trimmed.to_owned()
            }
        } else {
            String::new()
        };
        if !active_scheme_id.is_empty()
            && let Some(m) = manifest
                .find(&active_scheme_id, yima_platform::aux_schemes::KIND)
                .or_else(|| manifest.find(&active_scheme_id, yima_platform::shuangpin_schemes::KIND))
        {
            let dict_paths = m.resolve_dict_paths(&schemes_dir);
            if !dict_paths.is_empty() {
                let dict_dir = m
                    .resolve_path(&schemes_dir)
                    .unwrap_or_else(|| schemes_dir.join(&active_scheme_id));
                let scheme_dicts = load_scheme_extra_dicts(&dict_dir, &dict_paths);
                if !scheme_dicts.is_empty() {
                    let mut all = self.load_base_dictionaries(config, &user_dirs);
                    all.extend(scheme_dicts);
                    self.engine.set_extra_dictionaries(all);
                    if let Some(reload) = &mut self.reload {
                        reload.scheme_dicts_active = true;
                    }
                }
            }
        }
        if !active_scheme_id.is_empty()
            && let Some(overlay) = manifest.overlay_for(&active_scheme_id)
        {
            self.apply_scheme_overlay(config, overlay);
        }
        if let Some(code_id) = config.general.code()
            && let Some(overlay) = manifest.overlay_for(&code_id)
        {
            self.apply_scheme_overlay(config, overlay);
        }
    }

    fn apply_scheme_overlay(
        &mut self,
        config: &Config,
        overlay: &yima_platform::scheme_manifest::SchemeOverlay,
    ) {
        if let Some(size) = overlay.page_size {
            self.config.page_size = size.clamp(2, yima_platform::MAX_PAGE_SIZE);
        }
        if let Some(key) = overlay
            .aux_code_key
            .as_deref()
            .and_then(|s| s.trim().chars().next())
        {
            self.engine.set_aux_code_key(key, config.general.page_keys());
            self.config.aux_code_key = self.engine.aux_code_key();
        }
        if let Some(alpha) = &overlay.aux_alphabet {
            self.engine.set_aux_alphabet(alpha);
        }
        if let Some(sec) = &overlay.select_second {
            self.config.quick_select.second = sec.trim().chars().next();
        }
        if let Some(thd) = &overlay.select_third {
            self.config.quick_select.third = thd.trim().chars().next();
        }
        if (overlay.auto_commit.is_some() || overlay.top.is_some())
            && let Some(code) = self.engine.code_scheme()
        {
            let auto_commit = overlay.auto_commit.unwrap_or(code.auto_commit);
            let top = overlay.top.unwrap_or(code.top);
            self.engine.set_code_rules(auto_commit, top);
        }
    }

    fn load_base_dictionaries(
        &self,
        config: &Config,
        user_dirs: &yima_platform::UserDirs,
    ) -> Vec<yima_dictionary::Dictionary> {
        if let Some(reload) = &self.reload {
            return reload.load_dictionaries();
        }
        let user_dict_dirs = user_dirs.extra_dict_dirs();
        let user_dict_paths: Vec<&Path> = user_dict_dirs.iter().map(PathBuf::as_path).collect();
        yima_platform::extra_dictionaries::load(None, &user_dict_paths, &config.dictionaries)
    }

    fn restore_scheme_baseline(&mut self, config: &Config, user_dirs: &yima_platform::UserDirs) {
        let themes_stamp = self.config.themes_stamp;
        self.config = super::RouterConfig::from(config);
        self.config.themes_stamp = themes_stamp;

        self.engine.set_aux_mode(config.general.aux_code_mode());
        let aux_key = if !config.aux_code.separator.trim().is_empty() {
            config.aux_code.separator_char()
        } else {
            config.general.aux_code_key()
        };
        self.engine
            .set_aux_code_key(aux_key, config.general.page_keys());
        self.engine.set_aux_enabled(config.aux_code.enabled);
        self.engine.set_aux_alphabet(&config.aux_code.alphabet);
        let tables = if let Some(reload) = &self.reload {
            reload.dirs.aux_sources().load(&config.aux_code)
        } else {
            yima_platform::code_tables::AuxCodeSources {
                bundled_codes: None,
                user_codes: Some(user_dirs.code_tables()),
                bundled_schemes: self.bundled_schemes.clone(),
                user_dir: Some(user_dirs.custom()),
            }
            .load(&config.aux_code)
        };
        self.engine.set_aux_codes(tables);

        let base_dicts = self.load_base_dictionaries(config, user_dirs);
        self.engine.set_extra_dictionaries(base_dicts);
        if let Some(reload) = &mut self.reload {
            reload.scheme_dicts_active = false;
        }
    }

    /// 快捷键一键轮切方案（默认全拼 ↔ `schemes.toml` 已登记可见方案），写入配置并触发即时热重载。
    pub(super) fn cycle_scheme(&mut self) -> Option<String> {
        let user_dirs = self.resolve_user_dirs()?;
        let cfg_path = self
            .reload
            .as_ref()
            .map(|r| r.config_path.clone())
            .or_else(yima_platform::dirs::config_path)?;
        self.cycle_scheme_in(&user_dirs, &cfg_path)
    }

    fn cycle_scheme_in(
        &mut self,
        user_dirs: &yima_platform::UserDirs,
        cfg_path: &Path,
    ) -> Option<String> {
        struct RingEntry {
            id: String,
            label: String,
            is_code: bool,
        }

        let manifest = yima_platform::scheme_manifest::SchemeManifest::load(
            &user_dirs.custom().join("schemes"),
        );
        let mut ring: Vec<RingEntry> = vec![RingEntry {
            id: "pinyin".to_owned(),
            label: "全拼".to_owned(),
            is_code: false,
        }];
        for entry in manifest.schemes.iter().filter(|s| s.visible) {
            let id = entry.id.trim().to_owned();
            if id.is_empty() || ring.iter().any(|e| e.id == id) {
                continue;
            }
            let label = if entry.name.trim().is_empty() {
                id.clone()
            } else {
                entry.name.trim().to_owned()
            };
            let kind = entry.kind.trim();
            let is_code = kind.eq_ignore_ascii_case(yima_platform::code_schemes::KIND)
                || (kind.is_empty()
                    && yima_platform::code_schemes::find(
                        &id,
                        Some(&user_dirs.custom()),
                        self.bundled_schemes.as_deref(),
                    )
                    .is_some());
            ring.push(RingEntry { id, label, is_code });
        }
        if ring.len() <= 1 {
            return None;
        }
        let current_cfg = yima_platform::Config::load(cfg_path).ok();
        let current_code = current_cfg
            .as_ref()
            .and_then(|c| c.general.code())
            .unwrap_or_default();
        let current_scheme = current_cfg
            .as_ref()
            .map(|c| c.general.scheme.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "pinyin".to_owned());
        let pos = if !current_code.is_empty() {
            ring.iter()
                .position(|e| e.is_code && e.id == current_code)
                .or_else(|| ring.iter().position(|e| !e.is_code && e.id == current_scheme))
                .unwrap_or(0)
        } else {
            ring.iter()
                .position(|e| !e.is_code && e.id == current_scheme)
                .unwrap_or(0)
        };
        let next = &ring[(pos + 1) % ring.len()];
        if next.is_code {
            yima_platform::Config::set_value(cfg_path, "general", "code", next.id.as_str()).ok()?;
            yima_platform::Config::set_value(cfg_path, "general", "scheme", "none").ok()?;
        } else {
            yima_platform::Config::set_value(cfg_path, "general", "scheme", next.id.as_str()).ok()?;
            yima_platform::Config::set_value(cfg_path, "general", "code", "off").ok()?;
        }
        if let Ok(new_cfg) = yima_platform::Config::load(cfg_path) {
            self.restore_scheme_baseline(&new_cfg, user_dirs);
            self.configure_schemes_in(&new_cfg, self.bundled_schemes.clone(), Some(user_dirs));
        }
        Some(next.label.clone())
    }
}

/// 拼音/辅码方案的 `dicts` 逐表独立编译缓存到 `<scheme_dir>/build/<stem>-<hash>.qj` 并以零拷贝 `mmap` 挂载，
/// 按相对路径 + 文件长度/mtime 计算稳定哈希以避开 Windows `mmap` 写锁与同 stem 碰撞，并清理旧版孤儿缓存。
fn load_scheme_extra_dicts(
    scheme_dir: &Path,
    dict_paths: &[PathBuf],
) -> Vec<yima_dictionary::Dictionary> {
    let build_dir = scheme_dir.join("build");
    let mut loaded = Vec::new();
    let mut keep = HashSet::new();
    let mut stems = HashSet::new();
    for src in dict_paths {
        if src
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("ym") || e.eq_ignore_ascii_case("qj"))
        {
            if let Ok(mut dict) = yima_dictionary::Dictionary::from_path(src) {
                dict.set_user(true);
                loaded.push(dict);
            }
            continue;
        }
        let stem = scheme_dict_stem(src);
        stems.insert(stem.to_owned());
        let hash = scheme_dict_cache_hash(scheme_dir, src);
        let cached = build_dir.join(format!("{stem}-{hash}.ym"));
        if cached.is_file() {
            if let Ok(mut dict) = yima_dictionary::Dictionary::from_path(&cached) {
                dict.set_user(true);
                keep.insert(cached);
                loaded.push(dict);
                continue;
            }
            let _ = std::fs::remove_file(&cached);
        }
        let staging = build_dir.join(format!(".staging-{}-{hash}", std::process::id()));
        let _ = std::fs::remove_dir_all(&staging);
        let import_result = yima_dictionary::import::import(src, &staging);
        match import_result {
            Ok(imported) => {
                let moved = std::fs::rename(&imported.path, &cached).is_ok()
                    || std::fs::copy(&imported.path, &cached).is_ok();
                let _ = std::fs::remove_dir_all(&staging);
                if moved {
                    match yima_dictionary::Dictionary::from_path(&cached) {
                        Ok(mut dict) => {
                            dict.set_user(true);
                            tracing::info!(
                                src = %src.display(),
                                cached = %cached.display(),
                                entries = dict.len(),
                                "方案附加词库已增量编译并挂载"
                            );
                            keep.insert(cached);
                            loaded.push(dict);
                        }
                        Err(error) => {
                            let _ = std::fs::remove_file(&cached);
                            tracing::warn!(src = %src.display(), %error, "加载编译后的方案词库失败");
                        }
                    }
                } else {
                    tracing::warn!(src = %src.display(), cached = %cached.display(), "移动方案词库缓存失败，跳过");
                }
            }
            Err(error) => {
                let _ = std::fs::remove_dir_all(&staging);
                tracing::warn!(src = %src.display(), %error, "编译方案附加词库失败，跳过");
            }
        }
    }
    cleanup_stale_scheme_dict_caches(&build_dir, &stems, &keep);
    loaded
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn scheme_dict_stem(src: &Path) -> &str {
    src.file_name()
        .and_then(|n| n.to_str())
        .map(|n| {
            n.strip_suffix(".dict.yaml")
                .or_else(|| n.strip_suffix(".yaml"))
                .or_else(|| n.strip_suffix(".yml"))
                .or_else(|| n.strip_suffix(".tsv"))
                .or_else(|| n.strip_suffix(".txt"))
                .unwrap_or(n)
        })
        .filter(|s| !s.is_empty())
        .unwrap_or("dict")
}

fn scheme_dict_cache_hash(scheme_dir: &Path, src: &Path) -> String {
    let rel = src
        .strip_prefix(scheme_dir)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| {
            scheme_dir
                .parent()
                .and_then(|root| src.strip_prefix(root).ok())
                .map(|p| format!("../{}", p.to_string_lossy().replace('\\', "/")))
                .unwrap_or_else(|| src.to_string_lossy().replace('\\', "/"))
        });
    let (len, secs, nanos) = match std::fs::metadata(src) {
        Ok(meta) => {
            let (secs, nanos) = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
            (meta.len(), secs, nanos)
        }
        Err(_) => (0, 0, 0),
    };
    let mut input = Vec::with_capacity(rel.len() + 24);
    input.extend_from_slice(rel.as_bytes());
    input.push(0);
    input.extend_from_slice(&len.to_le_bytes());
    input.extend_from_slice(&secs.to_le_bytes());
    input.extend_from_slice(&nanos.to_le_bytes());
    format!("{:016x}", fnv1a_64(&input))
}

fn cleanup_stale_scheme_dict_caches(
    build_dir: &Path,
    stems: &HashSet<String>,
    keep: &HashSet<PathBuf>,
) {
    let Ok(entries) = std::fs::read_dir(build_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if keep.contains(&path) || !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(without_ext) = name.strip_suffix(".ym").or_else(|| name.strip_suffix(".qj")) else {
            continue;
        };
        let is_stale = stems.iter().any(|stem| {
            without_ext
                .strip_prefix(stem.as_str())
                .and_then(|rest| rest.strip_prefix('-'))
                .is_some_and(|suffix| !suffix.is_empty() && !suffix.contains('-'))
        });
        if is_stale {
            let _ = std::fs::remove_file(&path);
        }
    }
}

impl super::Router {
    /// 加载/增量编译 `user/reverse/` 公共多路反查池并同步 `[reverse_lookup]` 配置。
    pub(super) fn apply_reverse_tables(&mut self, config: &Config) {
        self.apply_reverse_tables_in(config, None);
    }

    fn apply_reverse_tables_in(
        &mut self,
        config: &Config,
        user_dirs: Option<&yima_platform::UserDirs>,
    ) {
        self.engine
            .set_reverse_settings(config.reverse_lookup.to_core_settings());
        if !config.reverse_lookup.enabled {
            self.engine.set_reverse_tables(Vec::new());
            return;
        }
        let Some(user_dirs) = user_dirs.cloned().or_else(|| self.resolve_user_dirs()) else {
            return;
        };
        let rev_dir = user_dirs.reverse();
        let _ = std::fs::create_dir_all(&rev_dir);

        // 1) 收集需增量编译的反查词典源：`user/reverse/*` 与 `user/schemes/*/dicts/*reverse*.dict.yaml`
        let mut sources: Vec<(PathBuf, PathBuf)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&rev_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() && is_reverse_source_file(&p, false) {
                    let dst = rev_dir.join(format!("{}.ymrev", strip_reverse_ext(&p)));
                    sources.push((p, dst));
                }
            }
        }
        let schemes_dir = user_dirs.custom().join("schemes");
        if let Ok(scheme_dirs) = std::fs::read_dir(&schemes_dir) {
            for entry in scheme_dirs.flatten() {
                let dicts_dir = entry.path().join("dicts");
                if !dicts_dir.is_dir() {
                    continue;
                }
                if let Ok(dict_files) = std::fs::read_dir(&dicts_dir) {
                    for df in dict_files.flatten() {
                        let p = df.path();
                        if p.is_file() && is_reverse_source_file(&p, true) {
                            let dst = rev_dir.join(format!("{}.ymrev", strip_reverse_ext(&p)));
                            sources.push((p, dst));
                        }
                    }
                }
            }
        }

        // 2) 若缓存有效且源文件时间戳未变则跳过读盘/重编；否则增量编译到 user/reverse/<stem>.ymrev
        for (src, dst) in sources {
            let cached_fresh = self
                .reverse_cache
                .get(&dst)
                .is_some_and(|(_, _, tbl)| dst.is_file() && tbl.matches_source_stamp(&src));
            if cached_fresh {
                continue;
            }
            match yima_core::load_or_compile_reverse(Some(&src), &dst) {
                Ok(table) => {
                    let (len, mtime) = file_stamp(&dst);
                    tracing::info!(
                        src = %src.display(),
                        dst = %dst.display(),
                        entries = table.len(),
                        "公共反查词典已就绪"
                    );
                    self.reverse_cache
                        .insert(dst, (len, mtime, std::sync::Arc::new(table)));
                }
                Err(error) => {
                    tracing::warn!(src = %src.display(), %error, "编译/加载反查词典失败，跳过");
                }
            }
        }

        // 3) 按「当前方案 manifest.reverse -> [reverse_lookup] tables -> user/reverse/*.ymrev 全量」顺序装配
        let manifest = yima_platform::scheme_manifest::SchemeManifest::load(&schemes_dir);
        let active_id = config.general.scheme.trim();
        let mut requested: Vec<String> = Vec::new();
        if let Some(m) = manifest.schemes.iter().find(|s| s.id.trim() == active_id) {
            requested.extend(m.reverse.iter().cloned());
        }
        requested.extend(config.reverse_lookup.tables.iter().cloned());

        let mut target_paths: Vec<PathBuf> = Vec::new();
        if requested.is_empty() {
            if let Ok(entries) = std::fs::read_dir(&rev_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file()
                        && p.extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("ymrev"))
                    {
                        target_paths.push(p);
                    }
                }
            }
            target_paths.sort();
        } else {
            for item in requested {
                let t = item.trim();
                if t.is_empty() {
                    continue;
                }
                let p = Path::new(t);
                let resolved = if p.is_absolute() {
                    p.to_path_buf()
                } else if t.to_ascii_lowercase().ends_with(".ymrev") {
                    let direct = rev_dir.join(t);
                    if direct.is_file() {
                        direct
                    } else {
                        schemes_dir.join(active_id).join(t)
                    }
                } else {
                    rev_dir.join(format!("{}.ymrev", strip_reverse_ext(p)))
                };
                if resolved.is_file() && !target_paths.contains(&resolved) {
                    target_paths.push(resolved);
                }
            }
        }

        let mut tables = Vec::with_capacity(target_paths.len());
        for path in target_paths {
            let (len, mtime) = file_stamp(&path);
            if let Some((c_len, c_mtime, tbl)) = self.reverse_cache.get(&path)
                && *c_len == len
                && *c_mtime == mtime
            {
                tables.push(std::sync::Arc::clone(tbl));
                continue;
            }
            if let Some(tbl) = yima_core::ReverseTable::load_bin(&path) {
                let arc = std::sync::Arc::new(tbl);
                self.reverse_cache
                    .insert(path, (len, mtime, std::sync::Arc::clone(&arc)));
                tables.push(arc);
            }
        }
        tracing::info!(count = tables.len(), "公共反查池已挂载");
        self.engine.set_reverse_tables(tables);
    }
}

fn is_reverse_source_file(path: &Path, require_reverse_name: bool) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    if require_reverse_name {
        return lower.contains("reverse") && lower.ends_with(".dict.yaml");
    }
    lower.ends_with(".dict.yaml")
        || lower.ends_with(".yaml")
        || lower.ends_with(".yml")
        || lower.ends_with(".tsv")
        || lower.ends_with(".txt")
}

fn strip_reverse_ext(path: &Path) -> &str {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("reverse");
    name.strip_suffix(".dict.yaml")
        .or_else(|| name.strip_suffix(".yaml"))
        .or_else(|| name.strip_suffix(".yml"))
        .or_else(|| name.strip_suffix(".tsv"))
        .or_else(|| name.strip_suffix(".txt"))
        .or_else(|| name.strip_suffix(".ymrev"))
        .unwrap_or(name)
}

fn file_stamp(path: &Path) -> (u64, u64) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (0, 0);
    };
    let len = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    (len, mtime)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::{DataDirs, RouterConfig};
    use yima_core::Engine;
    use yima_dictionary::Dictionary;
    use yima_platform::UserDirs;

    fn temp_test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "yima-schemes-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn load_scheme_extra_dicts_hashes_by_relpath_and_cleans_stale() {
        let dir = temp_test_dir("hash-cache");
        let scheme_dir = dir.join("schemes/demo");
        let dir_a = scheme_dir.join("dicts/a");
        let dir_b = scheme_dir.join("dicts/b");
        let build_dir = scheme_dir.join("build");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        std::fs::create_dir_all(&build_dir).unwrap();

        let src_a = dir_a.join("shared.dict.yaml");
        let src_b = dir_b.join("shared.dict.yaml");
        std::fs::write(&src_a, "---\nname: a\n...\n甲词\tjia ci\t100\n").unwrap();
        std::fs::write(&src_b, "---\nname: b\n...\n乙词\tyi ci\t100\n").unwrap();

        let stale = build_dir.join("shared-0000000000000000.qj");
        std::fs::write(&stale, b"stale").unwrap();

        let loaded = load_scheme_extra_dicts(&scheme_dir, &[src_a.clone(), src_b.clone()]);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].lookup(&["jia", "ci"], false)[0].text, "甲词");
        assert_eq!(loaded[1].lookup(&["yi", "ci"], false)[0].text, "乙词");
        assert!(!stale.exists(), "孤儿缓存应被清理");
        assert!(!build_dir.join("shared.qj").exists(), "不应写固定名 shared.qj");

        let cache_files: Vec<_> = std::fs::read_dir(&build_dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "ym"))
            .collect();
        assert_eq!(cache_files.len(), 2, "同 stem 不同目录应各自生成哈希缓存");

        // 模拟 Windows 下旧缓存仍被 mmap 持有时，更新 src_a 仍可编译新哈希版本而不冲突
        std::fs::write(
            &src_a,
            "---\nname: a\n...\n甲词\tjia ci\t100\n丙词\tbing ci\t200\n",
        )
        .unwrap();
        let reloaded = load_scheme_extra_dicts(&scheme_dir, &[src_a.clone(), src_b.clone()]);
        assert_eq!(reloaded.len(), 2);
        assert_eq!(reloaded[0].lookup(&["bing", "ci"], false)[0].text, "丙词");
        assert_eq!(reloaded[1].lookup(&["yi", "ci"], false)[0].text, "乙词");

        drop(loaded);
        let _ = load_scheme_extra_dicts(&scheme_dir, &[src_a, src_b]);
        let final_files: Vec<_> = std::fs::read_dir(&build_dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "ym"))
            .collect();
        assert_eq!(final_files.len(), 2, "释放旧 mmap 后应清理过期版本缓存");

        drop(reloaded);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cycle_scheme_restores_baseline_and_routes_code_scheme() {
        let dir = temp_test_dir("cycle");
        let user = UserDirs::at(dir.clone());
        user.prepare();

        // 1) 准备常规 `[aux_code]` 码表与基础附加词库
        let stroke_src = dir.join("stroke.tsv");
        std::fs::write(&stroke_src, "木\thspn\n").unwrap();
        yima_dictionary::import_aux_code_table(&stroke_src, &user.code_tables()).unwrap();

        let base_dict_src = dir.join("base.dict.yaml");
        std::fs::write(&base_dict_src, "---\nname: base\n...\n基础词\tji chu ci\t100\n").unwrap();
        yima_dictionary::import::import(&base_dict_src, &user.custom_dicts()).unwrap();

        // 2) 准备通过 `path` 映射到 `pinyin_simp` 的辅码方案，以及形码方案 `tiger`
        let schemes_dir = user.custom().join("schemes");
        let simp_dir = schemes_dir.join("pinyin_simp");
        let simp_dicts = simp_dir.join("dicts");
        std::fs::create_dir_all(&simp_dicts).unwrap();
        std::fs::write(
            simp_dir.join("pinyin_simp.dict.yaml"),
            "---\nname: pinyin_simp\n...\n爱\tai;iv\t100\n",
        )
        .unwrap();
        std::fs::write(
            simp_dicts.join("extra.dict.yaml"),
            "---\nname: extra\n...\n方案词\tfang an ci\t100\n",
        )
        .unwrap();

        let tiger_dir = schemes_dir.join("tiger");
        std::fs::create_dir_all(&tiger_dir).unwrap();
        std::fs::write(
            tiger_dir.join("scheme.toml"),
            "name = \"虎码\"\nauto_commit = true\ntop = true\n",
        )
        .unwrap();
        std::fs::write(tiger_dir.join("table.tsv"), "虎\thuma\t100\n").unwrap();

        std::fs::write(
            schemes_dir.join("schemes.toml"),
            r#"
[[scheme]]
id = "my_aux"
path = "pinyin_simp"
name = "简体辅码"
kind = "aux"
dicts = ["dicts/extra.dict.yaml"]

[scheme.overlay]
page_size = 5
aux_code_key = ":"
select_second = ""
select_third = "/"

[[scheme]]
id = "tiger"
name = "虎码"
kind = "code"

[scheme.overlay]
page_size = 6
auto_commit = false
top = false
"#,
        )
        .unwrap();

        let cfg_path = dir.join("config.toml");
        std::fs::write(
            &cfg_path,
            r#"[general]
page_size = 9
aux_code_key = ";"
scheme = "pinyin"

[reverse_lookup]
enabled = false

[shortcut]
select_second = ","
select_third = "."

[aux_code]
enabled = true
scheme = "stroke"
"#,
        )
        .unwrap();

        let cfg = Config::load(&cfg_path).unwrap();
        let data_dirs = DataDirs {
            user: Some(user.clone()),
            ..DataDirs::default()
        };
        let mut engine = Engine::new(Dictionary::default());
        engine.set_extra_dictionaries(
            yima_platform::extra_dictionaries::load(
                None,
                &[user.custom_dicts().as_path()],
                &cfg.dictionaries,
            ),
        );
        engine.set_aux_codes(data_dirs.aux_sources().load(&cfg.aux_code));
        engine.set_aux_enabled(true);
        engine.set_aux_code_key(';', cfg.general.page_keys());

        let mut router = Router::new(engine, RouterConfig::from(&cfg));
        router.watch_config(&cfg, cfg_path.clone(), dir.clone(), data_dirs);
        router.configure_schemes(&cfg, None);

        // 切到 my_aux：resolve_path 挂载 pinyin_simp 辅码 + dicts + overlay
        let label = router.cycle_scheme().unwrap();
        assert_eq!(label, "简体辅码");
        let after_aux = Config::load(&cfg_path).unwrap();
        assert_eq!(after_aux.general.scheme, "my_aux");
        assert_eq!(after_aux.general.code(), None);
        assert_eq!(router.config.page_size, 5);
        assert_eq!(router.config.quick_select.second, None);
        assert_eq!(router.config.quick_select.third, Some('/'));
        assert_eq!(router.config.aux_code_key, ':');
        assert_eq!(router.engine.aux_code_key(), ':');
        assert_eq!(router.engine.extra_dictionaries().len(), 2);
        assert!(router.engine.aux_codes()[0].code_with_prefix("爱", "iv").is_some());

        // 切到 tiger（kind = "code"）：写 general.code 而非 general.scheme，还原基线并应用 auto_commit/top overlay
        let label = router.cycle_scheme().unwrap();
        assert_eq!(label, "虎码");
        let after_code = Config::load(&cfg_path).unwrap();
        assert_eq!(after_code.general.code().as_deref(), Some("tiger"));
        assert_eq!(after_code.general.scheme, "none");
        assert_eq!(router.config.page_size, 6);
        assert_eq!(router.config.quick_select.second, Some(','));
        assert_eq!(router.config.quick_select.third, Some('.'));
        assert_eq!(router.config.aux_code_key, ';');
        assert_eq!(router.engine.aux_code_key(), ';');
        assert_eq!(router.engine.extra_dictionaries().len(), 1);
        assert!(router.engine.aux_codes()[0].code_with_prefix("木", "h").is_some());
        let code_scheme = router.engine.code_scheme().expect("应加载形码方案");
        assert!(!code_scheme.auto_commit);
        assert!(!code_scheme.top);

        // 切回 pinyin：全面还原基线 RouterConfig、常规 aux_code、基础 extra_dictionaries 并卸载形码
        let label = router.cycle_scheme().unwrap();
        assert_eq!(label, "全拼");
        let after_pinyin = Config::load(&cfg_path).unwrap();
        assert_eq!(after_pinyin.general.scheme, "pinyin");
        assert_eq!(after_pinyin.general.code(), None);
        assert_eq!(router.config.page_size, 9);
        assert_eq!(router.config.quick_select.second, Some(','));
        assert_eq!(router.config.quick_select.third, Some('.'));
        assert_eq!(router.config.aux_code_key, ';');
        assert_eq!(router.engine.aux_code_key(), ';');
        assert!(router.engine.code_scheme().is_none());
        assert_eq!(router.engine.extra_dictionaries().len(), 1);
        assert!(router.engine.aux_codes()[0].code_with_prefix("木", "h").is_some());

        drop(router);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_custom_rime_aux_resolves_manifest_path_and_code_overlay() {
        let dir = temp_test_dir("manifest-overlay");
        let user = UserDirs::at(dir.clone());
        user.prepare();

        let schemes_dir = user.custom().join("schemes");
        let real_dir = schemes_dir.join("real_aux_dir");
        std::fs::create_dir_all(&real_dir).unwrap();
        std::fs::write(
            real_dir.join("real_aux_dir.dict.yaml"),
            "---\nname: real_aux\n...\n好\thao;nz\t100\n",
        )
        .unwrap();

        let wubi_dir = schemes_dir.join("custom_code");
        std::fs::create_dir_all(&wubi_dir).unwrap();
        std::fs::write(
            wubi_dir.join("scheme.toml"),
            "name = \"自定义形码\"\nauto_commit = false\ntop = false\n",
        )
        .unwrap();
        std::fs::write(wubi_dir.join("table.tsv"), "工\taaaa\t100\n").unwrap();

        std::fs::write(
            schemes_dir.join("schemes.toml"),
            r#"
[[scheme]]
id = "aliased_aux"
path = "real_aux_dir"
kind = "aux"

[[scheme]]
id = "custom_code"
kind = "code"

[scheme.overlay]
auto_commit = true
top = true
"#,
        )
        .unwrap();

        let cfg_path = dir.join("config.toml");
        std::fs::write(
            &cfg_path,
            "[general]\nscheme = \"aliased_aux\"\ncode = \"custom_code\"\n\n[reverse_lookup]\nenabled = false\n",
        )
        .unwrap();
        let cfg = Config::load(&cfg_path).unwrap();

        let mut router = Router::new(Engine::new(Dictionary::default()), RouterConfig::from(&cfg));
        router.configure_schemes_in(&cfg, None, Some(&user));

        assert!(!router.engine.aux_codes().is_empty());
        assert!(router.engine.aux_codes()[0].code_with_prefix("好", "nz").is_some());
        let code_scheme = router.engine.code_scheme().expect("应挂载形码方案");
        assert!(code_scheme.auto_commit);
        assert!(code_scheme.top);

        drop(router);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
