//! 配置热加载：空闲时看 `config.toml` 的 mtime，改了就重读并应用（与 macOS 壳对齐）。
//! 便宜的设置无条件重设；云联想 / 释义表按配置变化重建，附加词库也检查文件增删与更新。热加载状态在 [`ConfigReload`]。

mod scheme_sources;
pub(in crate::dispatch) use scheme_sources::{PreparedSources, SchemeSources};
mod state;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant, SystemTime};
use yima_render::ThemeLibrary;

use yima_core::{Engine, Language, NoTranslator};
use yima_platform::Config;
use yima_predict::{API_USAGE_FILE, CloudServices, PredictConfig};

pub(super) use self::state::ConfigReload;
pub use self::state::DataDirs;

/// 看配置文件 mtime 的最短间隔；工人循环空闲时按它等，重排的短节拍来得更勤时按这个节流。
pub(super) const CONFIG_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// 检查更新的结果文件名，在用户数据目录下（见 `yima-update::UpdateState`）。
const UPDATE_STATE_FILE: &str = "update.json";
use super::{Router, RouterConfig};
use crate::assembly;

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

/// 按 `[predict]` 接云联想与释义兜底；关着或缺密钥就退回本地实现。启动与热加载共用。
pub fn attach_cloud(engine: &mut Engine, predict: &PredictConfig, usage_path: Option<PathBuf>) {
    CloudServices::load(predict, usage_path).install(engine);
}

/// 学习语言变了就换释义表：关是不翻译；换语言重装随包 + 个人释义表，没有这门语言的表或装不上就保持原样。
/// 换成功（或关掉）返回 true。
fn swap_translator(
    engine: &mut Engine,
    language: Option<Language>,
    root: &Path,
    dirs: &DataDirs,
) -> bool {
    let Some(language) = language else {
        engine.set_translator(Box::new(NoTranslator));
        tracing::info!("学习语言已关，不显示译文");
        return true;
    };
    let Some(path) = assembly::glossary_file(root, dirs.downloads().as_deref(), language) else {
        tracing::warn!(
            language = language.code(),
            "没有这门语言的释义表，学习语言不变"
        );
        return false;
    };
    match assembly::load_glossary(language, &path, dirs.learning().as_deref()) {
        Ok(glossary) => {
            tracing::info!(language = language.code(), "释义表已切换");
            engine.set_translator(Box::new(glossary));
            true
        }
        Err(error) => {
            tracing::warn!(%error, "释义表加载失败，学习语言不变");
            false
        }
    }
}

impl Router {
    /// 检查更新查到了要提示的新版本（开关关着、本地开发包都不算）。
    pub(super) fn update_available(&self) -> bool {
        self.reload.as_ref().is_some_and(|reload| {
            reload
                .updates
                .as_ref()
                .is_some_and(|updates| updates.available(&reload.update).is_some())
        })
    }

    /// `config.toml` 路径；没开热加载（测试）时为 `None`。
    pub(super) fn config_path(&self) -> Option<&Path> {
        self.reload
            .as_ref()
            .map(|reload| reload.config_path.as_path())
    }

    /// 开启热加载：记下路径与当前已应用的 predict / dictionaries / aux_code / 学习语言，
    /// 以及启动用的那批数据目录。目录必须与启动同款语义（`dicts/` / `codes/`），
    /// 热加载才找得到文件。
    pub fn watch_config(
        &mut self,
        config: &Config,
        config_path: PathBuf,
        root: PathBuf,
        dirs: DataDirs,
    ) {
        let last_mtime = mtime(&config_path);
        let dictionary_files = dirs.dict_snapshot();
        let glossary_files = dirs.glossary_snapshot();
        let updates = dirs.user.as_ref().map(|user| {
            yima_update::Checker::new(
                user.cache().join(UPDATE_STATE_FILE),
                env!("CARGO_PKG_VERSION"),
            )
        });
        let shortcode_scope = config.shortcode_scope();
        let shortcode_stamp = dirs.user.as_ref().and_then(|user| {
            yima_core::ShortcodeTable::source_stamp(
                &user.custom().join("schemes"),
                &shortcode_scope,
            )
            .ok()
            .flatten()
        });
        let tips_stamp = dirs
            .user
            .as_ref()
            .map_or(0, |u| yima_core::TipsTable::dir_stamp(&u.root().join("schemes")));
        self.reload = Some(ConfigReload {
            config_path,
            last_check: Instant::now(),
            root,
            dirs,
            symbol_files: None,
            semicolon_files: None,
            symbol_recompiler: Default::default(),
            symbol_probe: None,
            symbol_worker: state::SymbolWatchWorker::default(),
            punctuation_watcher: Default::default(),
            shortcode_scope,
            shortcode_stamp,
            last_mtime,
            applied_predict: config.predict.clone(),
            applied_dictionaries: config.dictionaries.clone(),
            applied_aux_code: config.aux_code.clone(),
            applied_static_lm: config.model.normalized_static_lm().to_owned(),
            applied_octagram_dir: config.model.octagram_dir.trim().to_owned(),
            dictionary_files,
            glossary_files,
            applied_language: assembly::learning_language(config),
            update: config.update.clone(),
            updates,
            webdav: config.webdav.clone(),
            last_webdav_sync: Instant::now(),
            webdav_busy: Arc::new(AtomicBool::new(false)),
            scheme_dicts_active: config.general.custom_shuangpin().is_some(),
            scheme_sources: SchemeSources::default(),
            applied_scheme_config: config.clone(),
            tips_stamp,
        });
    }

    /// 空闲时调；一秒内只真正看一次。配置文件或用户 `codes/` 下的文件变了就重装；
    /// 解析失败保持原配置，mtime 照记（不每秒重试同一个坏文件）。
    pub fn poll_config_reload(&mut self) {
        let Some(reload) = &mut self.reload else {
            return;
        };
        if reload.last_check.elapsed() < CONFIG_POLL_INTERVAL {
            return;
        }
        reload.last_check = Instant::now();
        // 组句过程中不做目录遍历、主题扫描或配置重装，避免输入中断卡顿；仅允许后台已完成探针等退回空闲后处理
        if !self.engine.composition().is_empty() {
            return;
        }
        // Only apply a symbol swap outside composition. Reading and hashing
        // a large, unchanged table never blocks the input dispatch thread.
        if self.engine.composition().is_empty() && reload.dirs.user.is_some() {
            if let Some(probe) = &reload.symbol_probe {
                match probe.try_recv() {
                    Ok(probe) => {
                        reload.symbol_probe = None;
                        reload.symbol_files = probe.files;
                        reload.semicolon_files = probe.semicolon_files;
                        reload.punctuation_watcher = probe.punctuation_watcher;
                        if let Some(punctuation) = probe.punctuation {
                            self.engine.apply_rime_punctuation_file(punctuation);
                        }
                        if let Some(prepared) = probe.guide {
                            self.engine.apply_prepared_symbol_guide(prepared);
                        }
                        if probe.semicolon_changed
                            && let Some(user) = &reload.dirs.user
                        {
                            self.engine.reload_semicolon_phrases_dir(
                                &user.root().join("schemes"),
                                &reload.shortcode_scope,
                            );
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        reload.symbol_probe = None;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                }
            }
            if reload.symbol_probe.is_none() {
                let (sender, receiver) = std::sync::mpsc::sync_channel(1);
                let job = state::SymbolWatchJob {
                    dirs: reload.dirs.clone(),
                    previous: reload.symbol_files.clone(),
                    previous_semicolon: reload.semicolon_files.clone(),
                    scope: reload.shortcode_scope.clone(),
                    recompiler: Arc::clone(&reload.symbol_recompiler),
                    punctuation_watcher: reload.punctuation_watcher.clone(),
                    reply: sender,
                };
                if reload.symbol_worker.submit(job) {
                    reload.symbol_probe = Some(receiver);
                }
            }
        }
        if let Some(updates) = &reload.updates {
            updates.poll(&reload.update);
        }
        // 可选后台定时 WebDAV 双向同步（非阻塞后台线程，防重入）
        if reload.webdav.auto_sync
            && reload.webdav.is_configured()
            && reload.last_webdav_sync.elapsed()
                >= Duration::from_secs(u64::from(reload.webdav.effective_interval_minutes()) * 60)
            && !reload.webdav_busy.swap(true, Ordering::AcqRel)
        {
            reload.last_webdav_sync = Instant::now();
            if let Some(user_dir) = reload.dirs.user.as_ref().map(|u| u.root().to_path_buf()) {
                if let Some(password) = yima_platform::load_webdav_password(&user_dir) {
                    let creds = yima_download::webdav::WebDavCredentials {
                        url: reload.webdav.url.clone(),
                        username: reload.webdav.username.clone(),
                        password,
                    };
                    let busy = Arc::clone(&reload.webdav_busy);
                    std::thread::spawn(move || {
                        let outcome =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                yima_download::webdav::run(
                                    yima_download::webdav::WebDavAction::Sync,
                                    &creds,
                                    &user_dir,
                                )
                            }));
                        match outcome {
                            Ok(Ok(msg)) => tracing::info!("{msg}"),
                            Ok(Err(err)) => tracing::warn!("WebDAV 定时同步失败：{err}"),
                            Err(_) => tracing::warn!("WebDAV 定时同步线程异常退出，已释放同步锁"),
                        }
                        busy.store(false, Ordering::Release);
                    });
                } else {
                    reload.webdav_busy.store(false, Ordering::Release);
                }
            } else {
                reload.webdav_busy.store(false, Ordering::Release);
            }
        }
        // 用户 `dicts/` 目录文件增删或更新：与配置改动无关，下一拍就生效
        let files = reload.dirs.dict_snapshot();
        if files != reload.dictionary_files {
            // 配置损坏也继续使用上次有效的词库开关；文件变化不触发配置重试。
            self.engine
                .replace_base_extra_dictionaries(reload.load_dictionaries());
            reload.dictionary_files = files;
        }
        // 设置页下载装上（或更新了）释义表：英→中表与配置里的学习语言都按新文件重装
        let glossaries = reload.dirs.glossary_snapshot();
        if glossaries != reload.glossary_files {
            reload.glossary_files = glossaries;
            self.reload_glossaries();
        }
        // 用户主题文件改了：降频至每 5 秒检查一次，避免 148 套外部主题每秒触发上千次 fs::metadata
        static LAST_THEME_POLL: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
        let should_poll_themes = {
            let mut guard = LAST_THEME_POLL
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let due = guard.is_none_or(|t| t.elapsed() >= Duration::from_secs(5));
            if due {
                *guard = Some(Instant::now());
            }
            due
        };
        if should_poll_themes && let Some(dir) = yima_platform::dirs::themes_dir() {
            let stamp = ThemeLibrary::stamp(&dir);
            if stamp != self.config.themes_stamp {
                self.config.themes_stamp = stamp;
                self.candidates.configure(self.config.render_settings());
            }
        }
        let Some(reload) = &mut self.reload else {
            return;
        };
        let config_changed = {
            let current = mtime(&reload.config_path);
            let changed = current != reload.last_mtime;
            reload.last_mtime = current;
            changed
        };
        let path = reload.config_path.clone();
        self.reload_model_if_files_changed();
        let shortcodes_changed = !config_changed
            && self.engine.composition().is_empty()
            && self.reload.as_mut().is_some_and(|reload| {
                let Some(user) = reload.dirs.user.as_ref() else {
                    return false;
                };
                let Ok(current) = yima_core::ShortcodeTable::source_stamp(
                    &user.custom().join("schemes"),
                    &reload.shortcode_scope,
                ) else {
                    // 改名或被其他进程临时占用时保留当前表，下一轮重试。
                    return false;
                };
                let changed = current != reload.shortcode_stamp;
                reload.shortcode_stamp = current;
                changed
            });
        if !config_changed {
            if shortcodes_changed
                && let Ok(config) = Config::load(&path)
                && let Some(user) = self
                    .reload
                    .as_ref()
                    .and_then(|reload| reload.dirs.user.as_ref())
            {
                config.apply_shortcodes(&mut self.engine, &user.custom());
            }
            self.poll_scheme_sources();
            return;
        }
        match Config::load(&path) {
            Ok(config) => {
                if let Some(reload) = &mut self.reload {
                    let scope = config.shortcode_scope();
                    if reload.shortcode_scope != scope {
                        reload.symbol_files = None;
                        reload.semicolon_files = None;
                        reload.symbol_probe = None;
                        // 不让仍在后台准备的旧方案表串到新方案。
                        self.engine
                            .apply_prepared_symbol_guide(yima_core::PreparedSymbolGuide::builtin());
                        if let Some(user) = &reload.dirs.user {
                            self.engine
                                .reload_semicolon_phrases_dir(&user.root().join("schemes"), &scope);
                        }
                    }
                    reload.shortcode_scope = scope;
                    reload.shortcode_stamp = reload.dirs.user.as_ref().and_then(|user| {
                        yima_core::ShortcodeTable::source_stamp(
                            &user.custom().join("schemes"),
                            &reload.shortcode_scope,
                        )
                        .ok()
                        .flatten()
                    });
                }
                self.apply_config(&config);
                tracing::info!("配置已热加载");
            }
            Err(error) => tracing::error!(%error, "配置热加载解析失败，保持原配置"),
        }
    }

    /// 下载的释义表变了：英→中表重装；学习语言按当前配置重新换一次表（之前缺表没换成的这次能换上）。
    fn reload_glossaries(&mut self) {
        let Some(reload) = &mut self.reload else {
            return;
        };
        let downloads = reload.dirs.downloads();
        // 下载的删了、又没随包的：英文候选右侧留空
        let english =
            assembly::glossary_file(&reload.root, downloads.as_deref(), Language::Chinese)
                .and_then(|path| assembly::load_english_glossary(&path));
        match english {
            Some(glossary) => self.engine.set_english_translator(Box::new(glossary)),
            None => self.engine.set_english_translator(Box::new(NoTranslator)),
        }
        let language = match Config::load(&reload.config_path) {
            Ok(config) => assembly::learning_language(&config),
            Err(_) => reload.applied_language,
        };
        if swap_translator(&mut self.engine, language, &reload.root, &reload.dirs) {
            reload.applied_language = language;
        }
    }

    /// 应用新配置。学习语言变了换释义表（词汇等级表启动时已全装，不用换）。
    fn apply_config(&mut self, config: &Config) {
        crate::clipboard_process::sync(config.clipboard.enabled);
        self.engine.set_fuzzy(config.fuzzy.clone());
        // Windows 端此前漏装 custom_phrases（macOS 端 apply_config 有）；失败只记日志，保持原短语
        if let Err(error) = self
            .engine
            .set_custom_phrases(config.custom_phrases.clone())
        {
            tracing::warn!(%error, "自定义短语配置未应用，保持原短语");
        }
        // 拼音侧与形码侧一起装配（双拼 / 注音 / 混输都在里面）
        self.reload_schemes(config);
        self.engine.set_traditional(config.general.traditional());
        self.engine.set_learning(config.general.learning);
        self.engine
            .set_auto_phrase(config.auto_phrase.enabled, config.auto_phrase.max_chars);
        self.engine.set_mode_keys(config.shortcut.mode);
        self.engine.set_aux_mode(config.general.aux_code_mode());
        let aux_key = if !config.aux_code.separator.trim().is_empty() {
            config.aux_code.separator_char()
        } else {
            config.general.aux_code_key()
        };
        self.engine
            .set_aux_code_key(aux_key, config.general.page_keys());
        self.engine.set_aux_gather_key(
            config.general.aux_code_gather_key(),
            config.general.page_keys(),
        );
        self.engine
            .set_aux_keep_empty(config.general.aux_code_keep_empty);
        self.engine.set_aux_enabled(config.aux_code.enabled);
        self.engine
            .set_phrase_aux_enabled(config.general.phrase_aux_enabled);
        self.engine.set_aux_alphabet(&config.aux_code.alphabet);
        self.engine.set_aux_show(config.general.aux_code_show);
        self.engine
            .set_aux_weighting(config.general.aux_code_weighting);
        self.engine.set_show_tones(config.general.show_tones);
        self.engine
            .set_u_mode_stroke_hint(config.general.u_mode_stroke_hint);
        self.engine
            .set_v_mode_clipboard_cb(config.general.v_mode_clipboard_cb);
        self.engine
            .set_calendar_shortcuts_first(config.general.calendar_shortcuts_first);
        self.engine.set_chinese_first(config.general.chinese_first);
        self.engine
            .set_spelling_correction(config.general.spelling_correction);
        yima_platform::apply_spelling_rules(&mut self.engine, config);
        self.engine
            .set_zero_initial_abbreviation(config.general.zero_initial_abbreviation);
        self.engine
            .set_emoji_limit(usize::from(config.general.emoji.get()));
        self.engine
            .set_kaomoji_limit(usize::from(config.general.kaomoji.get()));
        self.engine
            .set_symbol_limit(usize::from(config.general.symbols.get()));
        self.engine
            .set_english_in_chinese(config.general.english_in_chinese);
        self.engine
            .set_show_english_pronunciation(config.general.show_english_pronunciation);
        self.engine
            .set_english_max_in_chinese(config.general.english_max_in_chinese());
        self.engine
            .set_english_min_position(config.general.english_min_position());
        self.engine
            .set_shift_letter_compose(config.general.shift_letter.compose());
        self.engine.set_auto_space(config.general.auto_space);
        self.engine
            .set_half_width_symbols(&config.general.half_width_symbols);
        self.engine
            .set_letter_guide_runv(config.general.letter_guide_runv);
        self.engine
            .set_symbol_guide_key(config.general.symbol_guide_key());
        self.engine.set_stats_enabled(config.general.stats_enabled);
        self.engine
            .set_delimiter_single_char_first(config.general.delimiter_single_char_first_mode());
        self.engine
            .set_auto_word_mode(config.general.auto_word_mode_value());
        self.engine
            .set_user_word_code_rule(config.general.user_word_code_rule_value());
        self.engine
            .set_user_word_priority_top(config.super_comment.priority_top());
        if let Some(reload) = &mut self.reload
            && let Some(user) = &reload.dirs.user
        {
            let schemes_dir = user.root().join("schemes");
            let stamp = yima_core::TipsTable::dir_stamp(&schemes_dir);
            if stamp != reload.tips_stamp {
                reload.tips_stamp = stamp;
                self.engine.reload_tips_dir(&schemes_dir);
            }
        }
        self.engine.set_tips_enabled(config.super_tips.enabled);
        self.engine.set_pair_punctuation(
            config.general.pair_punctuation,
            config.general.english_pair_punctuation,
        );
        let (pair_disabled, pair_custom) = config.general.parse_pair_rules();
        self.engine.set_pair_rules(pair_disabled, pair_custom);
        self.engine
            .set_rime_punctuation(&config.general.rime_punctuation);
        self.engine
            .set_shuangpin_raw_preedit(config.general.shuangpin_raw_preedit);
        self.engine
            .set_shuangpin_raw_window(config.general.shuangpin_raw_window);
        self.engine
            .set_shuangpin_full_pinyin(config.general.shuangpin_full_pinyin);
        self.engine
            .set_hold_selections(config.general.hold_selections);
        self.engine
            .set_context_memory(config.model.context_memory_seconds);
        self.engine
            .set_scene_global_fallback(config.model.scene_global_fallback);
        let previous = self.config.render_settings();
        let next = RouterConfig::from(config);
        self.reload_mode(&next);
        let themes_stamp = self.config.themes_stamp;
        self.config = next;
        self.config.themes_stamp = themes_stamp;
        // 两个展开开关都不生效了（排布切走 / 开关关掉）：展开着的矩阵收回去，等下一帧照单行画
        if !self.config.grid_keys() && !self.config.page_keys_expand() {
            self.collapse_grid();
        }
        let settings = self.config.render_settings();
        if settings != previous {
            self.candidates.configure(settings);
        }
        self.reconcile_status();
        self.apply_model_config(&config.model);

        let Some(reload) = &mut self.reload else {
            return;
        };
        reload.update = config.update.clone();
        reload.webdav = config.webdav.clone();
        if config.predict != reload.applied_predict {
            let usage_path = reload
                .dirs
                .user
                .as_ref()
                .map(|user| user.records().join(API_USAGE_FILE));
            attach_cloud(&mut self.engine, &config.predict, usage_path);
            reload.applied_predict = config.predict.clone();
        }
        let language = assembly::learning_language(config);
        if language != reload.applied_language
            && swap_translator(&mut self.engine, language, &reload.root, &reload.dirs)
        {
            reload.applied_language = language;
        }
        if config.dictionaries != reload.applied_dictionaries {
            reload.applied_dictionaries = config.dictionaries.clone();
            self.engine
                .set_extra_dictionaries(reload.load_dictionaries());
            self.engine
                .set_blocked_words(config.dictionaries.blocked.clone());
            self.engine.set_base_words(config.dictionaries.base);
            reload.scheme_dicts_active = false;
        } else if reload.scheme_dicts_active {
            self.engine
                .set_extra_dictionaries(reload.load_dictionaries());
            reload.scheme_dicts_active = false;
        }
        let mut aux_changed = false;
        if config.aux_code != reload.applied_aux_code {
            reload.applied_aux_code = config.aux_code.clone();
            aux_changed = true;
        }
        let next_static_lm = config.model.normalized_static_lm();
        let next_octagram_dir = config.model.octagram_dir.trim();
        if next_static_lm != reload.applied_static_lm
            || next_octagram_dir != reload.applied_octagram_dir
        {
            reload.applied_static_lm = next_static_lm.to_owned();
            reload.applied_octagram_dir = next_octagram_dir.to_owned();
            let lm_files = assembly::LanguageModelFiles::find(&reload.root.join("data/generated"));
            let user_models = reload.dirs.user.as_ref().map(|u| u.models());
            let oct_dir =
                assembly::resolve_octagram_dir(next_octagram_dir, user_models.as_deref());
            assembly::install_language_models(
                &mut self.engine,
                lm_files.as_ref(),
                next_static_lm,
                oct_dir.as_deref(),
                user_models.as_deref(),
            );
        }
        if aux_changed {
            // 配置改动时按常规 `[aux_code]` 重装，防止从 Rime 辅码方案切回常规方案或无辅码双拼时残留旧表
            self.reload_aux_codes();
        }
        // 若当前方案选了 `user/schemes/<id>` 下的 Rime `;` 辅码方案（如 `pinyin_simp`），
        // 在常规 aux_code 应用之后挂载，防止被 `[aux_code] enabled = false` 覆盖。
        self.apply_custom_rime_aux(config);
        self.apply_reverse_tables(config);
    }

    /// 按当前配置重装辅码码表：`codes/` 目录变了或 `[aux_code]` 变了都走这里。
    fn reload_aux_codes(&mut self) {
        let Some(reload) = &self.reload else {
            return;
        };
        let tables = reload.dirs.aux_sources().load(&reload.applied_aux_code);
        tracing::info!(count = tables.len(), "辅码码表已重装");
        self.engine.set_aux_codes(tables);
    }
}

#[cfg(test)]
mod traditional_tests;
