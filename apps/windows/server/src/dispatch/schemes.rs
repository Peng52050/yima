//! 输入方案的装载：拼音侧（内置或用户双拼）与形码侧按配置找出来挂到引擎上。
//!
//! 随包方案在安装目录的 `data/generated/schemes/`（词库仓库发的 `<id>.qj`），用户方案在 `%APPDATA%\Yima\schemes\<id>\`，
//! 找法与「没变不重读」见 [`yima_platform::SchemeSlot`]。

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

/// 随包的内置反查词典目录（`data/reverse/`）；不在为 `None`。
pub fn find_bundled_reverse(bundled_root: &Path) -> Option<PathBuf> {
    let dir = bundled_root.join("data/reverse");
    dir.is_dir().then_some(dir)
}

impl Router {
    pub fn set_bundled_reverse(&mut self, bundled_reverse: Option<PathBuf>) {
        self.bundled_reverse = bundled_reverse;
    }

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

    fn reload_schemes_in(&mut self, config: &Config, user_dirs: Option<&yima_platform::UserDirs>) {
        if let Some(reload) = &mut self.reload {
            reload.scheme_sources.clear_state();
            reload.applied_scheme_config = config.clone();
        }
        let custom = user_dirs
            .cloned()
            .or_else(|| self.resolve_user_dirs())
            .map(|dirs| dirs.custom());
        let prepared = self.scheme_slot.prepare(
            config,
            custom.as_deref(),
            self.bundled_schemes.as_deref(),
            self.engine.code_scheme().is_some(),
        );
        self.apply_prepared_scheme(config, custom.as_deref(), prepared);
    }

    fn apply_prepared_scheme(
        &mut self,
        config: &Config,
        custom: Option<&Path>,
        prepared: yima_platform::PreparedScheme,
    ) {
        if let Some(root) = custom {
            config.apply_shortcodes(&mut self.engine, root);
            self.engine
                .reload_semicolon_phrases_dir(&root.join("schemes"), &config.shortcode_scope());
        } else {
            self.engine
                .set_shortcodes(yima_core::ShortcodeTable::default());
        }
        let was_shape_only = self.engine.uses_shape_only();
        self.scheme_slot.apply_prepared(&mut self.engine, prepared);
        if was_shape_only != self.engine.uses_shape_only() {
            self.sync_scheme_local_model();
        }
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
        let local_schemes_dir = custom_root.join("schemes");
        let schemes_dir = user_dirs.schemes_dir(&config.general.schemes_dir);
        let schemes_override = (!config.general.schemes_dir.trim().is_empty())
            .then(|| schemes_dir.as_path());
        let manifest = yima_platform::scheme_manifest::SchemeManifest::load_with_local_overrides(
            &schemes_dir,
            Some(&local_schemes_dir),
        );

        // 双拼/主方案轴与独立辅码轴正交解耦：显式注册为 `kind = "aux"` 的 Rime 辅码方案优先挂载自身辅码表，
        // 其余方案仅在 `[aux_code]` 未显式指定时兼容 `scheme = "<rime_aux_id>"`。
        let manifest_aux = config
            .general
            .custom_shuangpin()
            .as_deref()
            .is_some_and(|id| manifest.find(id, yima_platform::aux_schemes::KIND).is_some());
        let has_explicit_aux =
            !manifest_aux && config.aux_code.enabled && !config.aux_code.scheme.trim().is_empty();
        if !has_explicit_aux && let Some(custom_id) = config.general.custom_shuangpin() {
            let scheme_dir = if yima_platform::code_schemes::is_single_scheme_root(
                &schemes_dir,
                Some(&local_schemes_dir),
            ) && schemes_dir.file_name().and_then(|n| n.to_str())
                == Some(custom_id.as_str())
            {
                yima_platform::code_schemes::unwrap_single_scheme_dir(&schemes_dir)
            } else {
                manifest
                    .find(&custom_id, yima_platform::aux_schemes::KIND)
                    .and_then(|m| m.resolve_path(&schemes_dir))
                    .map(|p| yima_platform::code_schemes::unwrap_single_scheme_dir(&p))
                    .unwrap_or_else(|| schemes_dir.join(&custom_id))
            };
            let has_rime_aux = yima_platform::aux_schemes::from_dir(&scheme_dir).is_some()
                || scheme_dir.join(format!("{custom_id}.dict.yaml")).is_file()
                || scheme_dir.join("dicts").is_dir()
                || scheme_dir.join("cn_dicts").is_dir();
            if has_rime_aux {
                let sources = yima_platform::code_tables::AuxCodeSources {
                    bundled_codes: None,
                    user_codes: Some(user_dirs.code_tables()),
                    bundled_schemes: self.bundled_schemes.clone(),
                    user_dir: Some(custom_root.clone()),
                    schemes_dir: schemes_override.map(Path::to_path_buf),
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
        let mut attached_scheme_dicts = false;
        if !active_scheme_id.is_empty()
            && let Some(m) = manifest
                .find(&active_scheme_id, yima_platform::aux_schemes::KIND)
                .or_else(|| {
                    manifest.find(&active_scheme_id, yima_platform::shuangpin_schemes::KIND)
                })
                .or_else(|| {
                    manifest.schemes.iter().find(|s| {
                        s.id.trim() == active_scheme_id
                            && !s.kind.trim().eq_ignore_ascii_case(yima_platform::code_schemes::KIND)
                    })
                })
        {
            let dict_dir = if yima_platform::code_schemes::is_single_scheme_root(
                &schemes_dir,
                Some(&local_schemes_dir),
            ) && schemes_dir.file_name().and_then(|n| n.to_str())
                == Some(active_scheme_id.as_str())
            {
                yima_platform::code_schemes::unwrap_single_scheme_dir(&schemes_dir)
            } else {
                m.resolve_path(&schemes_dir)
                    .filter(|path| path.is_dir())
                    .map(|p| yima_platform::code_schemes::unwrap_single_scheme_dir(&p))
                    .unwrap_or_else(|| schemes_dir.join(&active_scheme_id))
            };
            let build_dir = user_dirs.scheme_build_dir(&active_scheme_id, &dict_dir);
            let override_dir = user_dirs
                .is_external_scheme_dir(&dict_dir)
                .then(|| user_dirs.scheme_override_toml_dir(&active_scheme_id, &dict_dir));
            let compiled_lexicon = build_dir
                .join(yima_platform::scheme_dict_cache::rime_tree::COMPILED_LEXICON_FILE);
            let plan =
                yima_platform::scheme_dict_cache::rime_tree::discover_scheme_dict_plan_with_override(
                    &dict_dir,
                    override_dir.as_deref(),
                );
            let independent = m.independent_dict || plan.independent_dict;

            let scheme_dicts = if compiled_lexicon.is_file() {
                match yima_dictionary::Dictionary::open_qj(&compiled_lexicon) {
                    Ok(mut dict) => {
                        dict.set_user(true);
                        vec![dict]
                    }
                    Err(_) => Vec::new(),
                }
            } else if !plan.items.is_empty() {
                if let Ok(_) =
                    yima_platform::scheme_dict_cache::rime_tree::compile_scheme_rime_bundle_in(
                        &local_schemes_dir,
                        &dict_dir,
                        &build_dir,
                        override_dir.as_deref(),
                        &active_scheme_id,
                    )
                    && compiled_lexicon.is_file()
                    && let Ok(mut dict) = yima_dictionary::Dictionary::open_qj(&compiled_lexicon)
                {
                    dict.set_user(true);
                    vec![dict]
                } else {
                    let dict_paths = m.resolve_dict_paths(&schemes_dir);
                    load_scheme_extra_dicts(&dict_dir, &build_dir, &m.name, &dict_paths)
                }
            } else {
                let dict_paths = m.resolve_dict_paths(&schemes_dir);
                if !dict_paths.is_empty() {
                    load_scheme_extra_dicts(&dict_dir, &build_dir, &m.name, &dict_paths)
                } else {
                    Vec::new()
                }
            };

            if !scheme_dicts.is_empty() {
                let mut all = if independent {
                    self.engine.set_base_words(false);
                    Vec::new()
                } else {
                    self.load_base_dictionaries(config, &user_dirs)
                };
                let scheme_count = scheme_dicts.len();
                all.extend(scheme_dicts);
                self.engine
                    .set_extra_dictionaries_with_scheme_tail(all, scheme_count);
                attached_scheme_dicts = true;
            }
        }
        if let Some(reload) = &mut self.reload {
            if !attached_scheme_dicts && reload.scheme_dicts_active {
                self.engine.replace_scheme_extra_dictionaries(Vec::new());
            }
            reload.scheme_dicts_active = attached_scheme_dicts;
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

    /// 后台源改动已经经过验证；这里仅在非组字状态安装，不再扫盘。
    pub(super) fn apply_hot_scheme_sources(&mut self, ready: super::reload::PreparedSources) {
        let was_shape_only = self.engine.uses_shape_only();
        self.scheme_slot
            .apply_prepared(&mut self.engine, ready.scheme);
        self.engine.set_aux_codes(ready.aux);

        let config = &ready.config;
        let baseline = super::RouterConfig::from(config);
        self.config.page_size = baseline.page_size;
        self.config.quick_select = baseline.quick_select;
        self.engine.set_aux_gather_key(
            config.general.aux_code_gather_key(),
            config.general.page_keys(),
        );
        let key = if ready.implicit_aux || !config.aux_code.separator.trim().is_empty() {
            config.aux_code.separator_char()
        } else {
            config.general.aux_code_key()
        };
        self.engine
            .set_aux_code_key(key, config.general.page_keys());
        self.config.aux_code_key = self.engine.aux_code_key();
        self.engine
            .set_aux_enabled(ready.implicit_aux || config.aux_code.enabled);
        self.engine.set_aux_alphabet(&config.aux_code.alphabet);
        self.engine.set_aux_mode(if ready.implicit_aux {
            yima_core::AuxCodeMode::Trigger
        } else {
            config.general.aux_code_mode()
        });
        if let Some(tables) = ready.extras {
            let has_attached = !tables.is_empty();
            self.engine.replace_scheme_extra_dictionaries(tables);
            if let Some(reload) = &mut self.reload {
                reload.scheme_dicts_active = has_attached;
            }
        }
        if let Some(overlay) = ready.phonetic_overlay {
            self.apply_scheme_overlay(config, &overlay);
        }
        if let Some(overlay) = ready.code_overlay {
            self.apply_scheme_overlay(config, &overlay);
        }
        if was_shape_only != self.engine.uses_shape_only() {
            self.sync_scheme_local_model();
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
            self.engine
                .set_aux_code_key(key, config.general.page_keys());
            self.config.aux_code_key = self.engine.aux_code_key();
        }
        if let Some(raw) = &overlay.aux_code_gather_key {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                self.engine
                    .set_aux_gather_key(None, config.general.page_keys());
            } else {
                let mut keys = trimmed.chars();
                if let (Some(key), None) = (keys.next(), keys.next())
                    && yima_core::is_valid_aux_code_key(key, config.general.page_keys())
                {
                    let conflict = yima_platform::validate_key_bindings(config, Some(overlay))
                        .into_iter()
                        .find(|item| {
                            use yima_platform::KeyBinding::AuxCodeGatherKey;
                            item.primary == AuxCodeGatherKey || item.secondary == AuxCodeGatherKey
                        });
                    if let Some(conflict) = conflict {
                        tracing::warn!(?conflict, "Ignored conflicting scheme auxiliary gather key");
                    } else {
                        self.engine
                            .set_aux_gather_key(Some(key), config.general.page_keys());
                    }
                }
            }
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

        self.engine.set_base_words(config.dictionaries.base);
        self.engine.set_aux_mode(config.general.aux_code_mode());
        self.engine.set_aux_gather_key(
            config.general.aux_code_gather_key(),
            config.general.page_keys(),
        );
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
            reload.dirs.aux_sources_for(config).load(&config.aux_code)
        } else {
            yima_platform::code_tables::AuxCodeSources {
                bundled_codes: None,
                user_codes: Some(user_dirs.code_tables()),
                bundled_schemes: self.bundled_schemes.clone(),
                user_dir: Some(user_dirs.custom()),
                schemes_dir: (!config.general.schemes_dir.trim().is_empty())
                    .then(|| user_dirs.schemes_dir(&config.general.schemes_dir)),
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

    /// 快捷键一键轮切方案，共用设置页的可用形码列表，并保留可见的清单配置。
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

        let current_cfg = Config::load(cfg_path).ok()?;
        let custom = user_dirs.custom();
        let local_schemes_dir = custom.join("schemes");
        let schemes_dir = user_dirs.schemes_dir(&current_cfg.general.schemes_dir);
        let schemes_override = (!current_cfg.general.schemes_dir.trim().is_empty())
            .then(|| schemes_dir.as_path());
        let manifest = yima_platform::scheme_manifest::SchemeManifest::load_with_local_overrides(
            &schemes_dir,
            Some(&local_schemes_dir),
        );
        let code_schemes = yima_platform::code_schemes::list_in(
            Some(&custom),
            schemes_override,
            self.bundled_schemes.as_deref(),
        );
        let mut ring: Vec<RingEntry> = vec![RingEntry {
            id: "pinyin".to_owned(),
            label: "全拼".to_owned(),
            is_code: false,
        }];
        let mut visible: Vec<_> = manifest
            .schemes
            .iter()
            .filter(|entry| entry.visible)
            .collect();
        visible.sort_by_key(|entry| entry.order);
        for entry in visible {
            let id = entry.id.trim();
            if id.is_empty() || ring.iter().any(|e| e.id == id) {
                continue;
            }
            if entry.matches_kind(yima_platform::code_schemes::KIND)
                && let Some(code) = code_schemes.iter().find(|code| code.id == id)
            {
                ring.push(RingEntry {
                    id: code.id.clone(),
                    label: code.label.clone(),
                    is_code: true,
                });
                continue;
            }
            // 明确写为形码却不在共同的可用列表：隐藏、缺表或无法读取，不当作拼音方案。
            if entry
                .kind
                .trim()
                .eq_ignore_ascii_case(yima_platform::code_schemes::KIND)
            {
                continue;
            }
            let label = if entry.name.trim().is_empty() {
                id
            } else {
                entry.name.trim()
            };
            ring.push(RingEntry {
                id: id.to_owned(),
                label: label.to_owned(),
                is_code: false,
            });
        }
        for code in code_schemes {
            if !ring.iter().any(|entry| entry.id == code.id) {
                ring.push(RingEntry {
                    id: code.id,
                    label: code.label,
                    is_code: true,
                });
            }
        }
        if ring.len() <= 1 {
            return None;
        }
        let current_code = current_cfg.general.code().unwrap_or_default();
        let current_scheme = current_cfg.general.scheme.trim();
        let current_scheme = if current_scheme.is_empty() {
            "pinyin"
        } else {
            current_scheme
        };
        let pos = if !current_code.is_empty() {
            ring.iter()
                .position(|e| e.is_code && e.id == current_code)
                .or_else(|| {
                    ring.iter()
                        .position(|e| !e.is_code && e.id == current_scheme)
                })
                .unwrap_or(0)
        } else {
            ring.iter()
                .position(|e| !e.is_code && e.id == current_scheme)
                .unwrap_or(0)
        };
        let next = &ring[(pos + 1) % ring.len()];
        let (scheme, code) = if next.is_code {
            ("none", next.id.as_str())
        } else {
            (next.id.as_str(), "off")
        };
        let (new_cfg, prepared) =
            Config::set_scheme_pair_if_prepared(cfg_path, scheme, code, |candidate| {
                let prepared = self.scheme_slot.prepare(
                    candidate,
                    Some(&custom),
                    self.bundled_schemes.as_deref(),
                    self.engine
                        .code_scheme()
                        .is_some_and(|code| !code.table.is_empty()),
                );
                let ready = if next.is_code {
                    prepared.has_usable_code()
                } else if prepared.pinyin() == yima_platform::Scheme::Custom
                    && !prepared.has_custom_shuangpin()
                {
                    // 旧配置可以用辅码方案名作为拼音轴；真正有可装载的表才保留这条兼容路。
                    let sources = yima_platform::code_tables::AuxCodeSources {
                        bundled_codes: None,
                        user_codes: Some(user_dirs.code_tables()),
                        bundled_schemes: self.bundled_schemes.clone(),
                        user_dir: Some(custom.clone()),
                        schemes_dir: schemes_override.map(Path::to_path_buf),
                    };
                    prepared.pinyin().is_on()
                        && sources.options().iter().any(|(id, _)| id == &next.id)
                        && {
                            let mut aux = candidate.aux_code.clone();
                            aux.enabled = true;
                            aux.scheme.clone_from(&next.id);
                            !sources.load(&aux).is_empty()
                        }
                } else {
                    prepared.pinyin().is_on()
                };
                ready.then_some(prepared)
            })
            .map_err(|error| tracing::warn!(%error, "Scheme switch could not be committed"))
            .ok()??;
        if let Some(reload) = &mut self.reload {
            reload.scheme_sources.clear_state();
            reload.applied_scheme_config = new_cfg.clone();
        }
        self.reset_composition();
        self.restore_scheme_baseline(&new_cfg, user_dirs);
        self.apply_prepared_scheme(&new_cfg, Some(&custom), prepared);
        self.apply_custom_rime_aux_in(&new_cfg, Some(user_dirs));
        self.apply_reverse_tables_in(&new_cfg, Some(user_dirs));
        Some(next.label.clone())
    }
}

/// 拼音/辅码方案的 `dicts` 使用与设置页相同的内容寻址缓存。
fn load_scheme_extra_dicts(
    scheme_dir: &Path,
    build_dir: &Path,
    scheme_name: &str,
    dict_paths: &[PathBuf],
) -> Vec<yima_dictionary::Dictionary> {
    dict_paths.iter().filter_map(|source| {
        let request = yima_platform::scheme_dict_cache::Source {
            scheme_name: scheme_name.to_owned(),
            scheme_dir: scheme_dir.to_owned(),
            source: source.clone(),
        };
        match request.load_in(build_dir) {
            Ok(mut dict) => {
                dict.set_user(true);
                Some(dict)
            }
            Err(error) => {
                tracing::warn!(source = %source.display(), %error, "Could not load scheme dictionary");
                None
            }
        }
    }).collect()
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
            let mut bundled_paths = Vec::new();
            if let Some(bundled) = &self.bundled_reverse {
                collect_ymrev_sorted(bundled, &mut bundled_paths);
            }
            let tables = self.load_reverse_paths(&bundled_paths);
            self.engine.set_reverse_tables(tables);
            return;
        };
        let rev_dir = user_dirs.reverse();
        let _ = std::fs::create_dir_all(&rev_dir);
        let schemes_dir = user_dirs.custom().join("schemes");
        let public_rev_dir = schemes_dir.join(yima_core::SYMBOLS_SHARED_DIR);
        let active_id = config.general.scheme.trim();
        let active_build_dir = (!active_id.is_empty()).then(|| schemes_dir.join(active_id).join("build"));

        // 1) 收集需增量编译的反查词典源：`user/reverse/*` -> `user/reverse/`，方案内 `dicts/*reverse*` -> `schemes/<id>/build/`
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
        if let Ok(scheme_dirs) = std::fs::read_dir(&schemes_dir) {
            for entry in scheme_dirs.flatten() {
                let scheme_root = entry.path();
                let dicts_dir = scheme_root.join("dicts");
                if !dicts_dir.is_dir() {
                    continue;
                }
                let build_dir = scheme_root.join("build");
                if let Ok(dict_files) = std::fs::read_dir(&dicts_dir) {
                    for df in dict_files.flatten() {
                        let p = df.path();
                        if p.is_file() && is_reverse_source_file(&p, true) {
                            let dst = build_dir.join(format!("{}.ymrev", strip_reverse_ext(&p)));
                            sources.push((p, dst));
                        }
                    }
                }
            }
        }

        // 2) 若缓存有效且源文件时间戳未变则跳过读盘/重编；否则增量编译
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
                        "反查词典已就绪"
                    );
                    self.reverse_cache
                        .insert(dst, (len, mtime, std::sync::Arc::new(table)));
                }
                Err(error) => {
                    tracing::warn!(src = %src.display(), %error, "编译/加载反查词典失败，跳过");
                }
            }
        }

        // 3) 按「当前方案 <active>/build/*.ymrev > 全局 public/*.ymrev + user/reverse/*.ymrev > 内置 data/reverse/*.ymrev」顺序装配
        let manifest = yima_platform::scheme_manifest::SchemeManifest::load(&schemes_dir);
        let mut requested: Vec<String> = Vec::new();
        if let Some(m) = manifest.schemes.iter().find(|s| s.id.trim() == active_id) {
            requested.extend(m.reverse.iter().cloned());
        }
        requested.extend(config.reverse_lookup.tables.iter().cloned());

        let mut target_paths: Vec<PathBuf> = Vec::new();
        if requested.is_empty() {
            if let Some(build_dir) = &active_build_dir {
                collect_ymrev_sorted(build_dir, &mut target_paths);
            }
            collect_ymrev_sorted(&public_rev_dir, &mut target_paths);
            collect_ymrev_sorted(&rev_dir, &mut target_paths);
            if let Some(bundled) = &self.bundled_reverse {
                collect_ymrev_sorted(bundled, &mut target_paths);
            }
        } else {
            for item in requested {
                let t = item.trim();
                if t.is_empty() {
                    continue;
                }
                let p = Path::new(t);
                let filename = if t.to_ascii_lowercase().ends_with(".ymrev") {
                    t.to_owned()
                } else {
                    format!("{}.ymrev", strip_reverse_ext(p))
                };
                let resolved = if p.is_absolute() {
                    p.to_path_buf()
                } else if let Some(found) = active_build_dir
                    .as_ref()
                    .map(|d| d.join(&filename))
                    .filter(|cand| cand.is_file())
                    .or_else(|| {
                        let cand = public_rev_dir.join(&filename);
                        cand.is_file().then_some(cand)
                    })
                    .or_else(|| {
                        let cand = rev_dir.join(&filename);
                        cand.is_file().then_some(cand)
                    })
                    .or_else(|| {
                        self.bundled_reverse
                            .as_ref()
                            .map(|d| d.join(&filename))
                            .filter(|cand| cand.is_file())
                    })
                {
                    found
                } else {
                    schemes_dir.join(active_id).join(&filename)
                };
                if resolved.is_file() && !target_paths.contains(&resolved) {
                    target_paths.push(resolved);
                }
            }
        }

        let tables = self.load_reverse_paths(&target_paths);
        tracing::info!(count = tables.len(), "多路反查池已挂载");
        self.engine.set_reverse_tables(tables);
    }

    fn load_reverse_paths(&mut self, target_paths: &[PathBuf]) -> Vec<std::sync::Arc<yima_core::ReverseTable>> {
        let mut tables = Vec::with_capacity(target_paths.len());
        for path in target_paths {
            let (len, mtime) = file_stamp(path);
            if let Some((c_len, c_mtime, tbl)) = self.reverse_cache.get(path)
                && *c_len == len
                && *c_mtime == mtime
            {
                tables.push(std::sync::Arc::clone(tbl));
                continue;
            }
            if let Some(tbl) = yima_core::ReverseTable::load_bin(path) {
                let arc = std::sync::Arc::new(tbl);
                self.reverse_cache
                    .insert(path.clone(), (len, mtime, std::sync::Arc::clone(&arc)));
                tables.push(arc);
            }
        }
        tables
    }
}

fn collect_ymrev_sorted(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("ymrev"))
        })
        .collect();
    found.sort();
    for path in found {
        if !out.contains(&path) {
            out.push(path);
        }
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
    fn cycle_scheme_restores_baseline_and_routes_code_scheme() {
        let dir = temp_test_dir("cycle");
        let user = UserDirs::at(dir.clone());
        user.prepare();

        // 1) 准备常规 `[aux_code]` 码表与基础附加词库
        let stroke_src = dir.join("stroke.tsv");
        std::fs::write(&stroke_src, "木\thspn\n").unwrap();
        yima_dictionary::import_aux_code_table(&stroke_src, &user.code_tables()).unwrap();

        let base_dict_src = dir.join("base.dict.yaml");
        std::fs::write(
            &base_dict_src,
            "---\nname: base\n...\n基础词\tji chu ci\t100\n",
        )
        .unwrap();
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
id = "missing_table"
name = "不应轮切"
type = "code"
order = -99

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
        engine.set_extra_dictionaries(yima_platform::extra_dictionaries::load(
            None,
            &[user.custom_dicts().as_path()],
            &cfg.dictionaries,
        ));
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
        assert!(
            router.engine.aux_codes()[0]
                .code_with_prefix("爱", "iv")
                .is_some()
        );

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
        assert!(
            router.engine.aux_codes()[0]
                .code_with_prefix("木", "h")
                .is_some()
        );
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
        assert!(
            router.engine.aux_codes()[0]
                .code_with_prefix("木", "h")
                .is_some()
        );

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
        assert!(
            router.engine.aux_codes()[0]
                .code_with_prefix("好", "nz")
                .is_some()
        );
        let code_scheme = router.engine.code_scheme().expect("应挂载形码方案");
        assert!(code_scheme.auto_commit);
        assert!(code_scheme.top);

        drop(router);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn cycle_includes_discovered_shape_schemes_when_manifest_is_absent() {
        let dir = temp_test_dir("cycle-discovered");
        let user = UserDirs::at(dir.clone());
        user.prepare();
        let scheme = user.custom().join("schemes/sample-shape");
        std::fs::create_dir_all(&scheme).unwrap();
        std::fs::write(
            scheme.join("scheme.toml"),
            "type = \"code\"\nname = \"测试形码\"",
        )
        .unwrap();
        std::fs::write(scheme.join("table.tsv"), "字\tabc\t1\n").unwrap();
        let cfg_path = dir.join("config.toml");
        std::fs::write(&cfg_path, "[general]\nscheme = \"pinyin\"").unwrap();
        let cfg = Config::load(&cfg_path).unwrap();
        let mut router = Router::new(Engine::new(Dictionary::default()), RouterConfig::from(&cfg));
        assert_eq!(
            router.cycle_scheme_in(&user, &cfg_path).as_deref(),
            Some("测试形码")
        );
        let selected = Config::load(&cfg_path).unwrap();
        assert_eq!(selected.general.code().as_deref(), Some("sample-shape"));
        assert_eq!(router.scheme_name(), "测试形码");
        assert_eq!(
            router.cycle_scheme_in(&user, &cfg_path).as_deref(),
            Some("全拼")
        );
        drop(router);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn failed_cycle_keeps_active_scheme_configuration_and_composition() {
        let dir = temp_test_dir("cycle-rollback");
        let user = UserDirs::at(dir.clone());
        user.prepare();
        let scheme = user.custom().join("schemes/bad-shape");
        std::fs::create_dir_all(&scheme).unwrap();
        std::fs::write(
            scheme.join("scheme.toml"),
            "type = \"code\"\nname = \"不可用\"",
        )
        .unwrap();
        let config_path = dir.join("config.toml");
        let original = "# keep this comment\n[general]\nscheme = \"pinyin\"\ncode = \"off\"\n";
        std::fs::write(&config_path, original).unwrap();
        std::fs::write(scheme.join("table.tsv"), "只写词条\n").unwrap();
        let config = Config::load(&config_path).unwrap();
        let dictionary = Dictionary::parse("你\tni\t100\n").unwrap();
        let mut router = Router::new(Engine::new(dictionary), RouterConfig::from(&config));
        router.configure_schemes_in(&config, None, Some(&user));
        router.engine.push('n');
        router.engine.push('i');
        assert!(router.cycle_scheme_in(&user, &config_path).is_none());
        assert_eq!(std::fs::read_to_string(&config_path).unwrap(), original);
        assert_eq!(router.config.scheme, yima_platform::Scheme::Pinyin);
        assert!(router.engine.code_scheme().is_none());
        assert_eq!(
            router.engine.query().unwrap().candidates.items[0].text,
            "你"
        );

        std::fs::write(scheme.join("table.tsv"), "字\tabc\t1\n").unwrap();
        assert!(router.cycle_scheme_in(&user, &config_path).is_some());
        assert_eq!(
            Config::load(&config_path)
                .unwrap()
                .general
                .code()
                .as_deref(),
            Some("bad-shape")
        );
        assert!(router.engine.code_scheme().is_some());
        assert!(router.engine.composition().is_empty());
        drop(router);
        let _ = std::fs::remove_dir_all(dir);
    }
}
