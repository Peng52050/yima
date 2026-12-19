//! 中英模式与悬浮状态条：模式由 Server 统一管理，DLL 切了用 `ModeChanged` 报来，激活 / 获焦 / 轮询时用
//! `SyncMode` 取走（取的同时说明逸码是当前输入法，状态条显示）；切成别的输入法时 DLL 发 `ImeSwitched` 收起，
//! 前台切到未加载逸码的窗口或全屏应用退出落回非逸码窗口时，UI 线程宽限确认后发 `ForegroundInactive` 收起。
//! 状态条上的点击经 [`StatusEvent`] 回到这里：
//! 切模式改当前应用或全局模式，各 DLL 下一拍取走；切标点 / 拖动写回配置文件（热加载会再读回来）。

mod event;
mod indicator_menu;
mod sink;
mod view;

use yima_core::TraditionalVariant;
use yima_platform::protocol::{IndicatorCommand, SessionId};
use yima_platform::{Config, Scheme};

pub use self::event::StatusEvent;
pub use self::indicator_menu::{IndicatorMenu, SchemeMenuItem};
pub use self::sink::{NoopStatusSink, StatusSink};
pub use self::view::StatusView;
use super::Router;

impl Router {
    /// 记录一次来自前台逸码 DLL 的活跃消息，递增序号并同步给 UI 线程。
    pub(super) fn note_ime_activity(&mut self) {
        self.ime_activity_seq = self.ime_activity_seq.wrapping_add(1);
        self.status.note_ime_activity(self.ime_activity_seq);
    }

    /// DLL 那边用户切了模式：记入当前应用或全局模式。内置英文模式关着时不收英文。
    pub(super) fn handle_mode_changed(
        &mut self,
        session: SessionId,
        english: bool,
        vietnamese: bool,
    ) {
        self.mode_session = Some(session);
        self.english = english && self.config.english_mode;
        self.vietnamese_mode = vietnamese && !self.english;
        self.remember_mode();
        self.note_ime_activity();
        self.ime_active = true;
        self.reconcile_status();
    }

    /// 有 DLL 来取模式：逸码是当前输入法。
    pub(super) fn handle_ime_active(&mut self) {
        self.note_ime_activity();
        if !self.config.english_mode {
            self.english = false;
        }
        if !self.ime_active {
            self.ime_active = true;
            self.reconcile_status();
        }
    }

    pub(super) fn handle_ime_switched(&mut self) {
        self.ime_active = false;
        self.reconcile_status();
    }

    /// 状态条与任务栏右键菜单上的操作。
    pub fn handle_status_event(&mut self, event: StatusEvent) {
        match event {
            StatusEvent::ToggleMode => {
                // 关掉内置英文模式后这一格不切模式：DLL 那边也会拦（配置改了没切走再切回时两边都挡住）
                if !self.config.english_mode {
                    tracing::debug!("built-in English mode disabled, ignoring mode toggle");
                    return;
                }
                self.english = !self.english;
                self.vietnamese_mode = false;
                self.remember_mode();
                tracing::debug!(english = self.english, "status bar toggled input mode");
            }
            StatusEvent::SetMode { english } => {
                if english && !self.config.english_mode {
                    tracing::debug!("built-in English mode disabled, ignoring English selection");
                    return;
                }
                if self.english != english || self.vietnamese_mode {
                    self.english = english;
                    self.vietnamese_mode = false;
                    self.remember_mode();
                    tracing::debug!(english, "indicator menu set input mode");
                }
            }
            StatusEvent::TogglePunctuation => {
                // 中英各记一份，切的是当前模式那份；还没报过模式时按中文算。
                let english = self.english;
                let full_width = !self.full_width_for(english);
                let key = if english {
                    self.config.english_full_width = full_width;
                    "english_full_width_punctuation"
                } else {
                    self.config.full_width = full_width;
                    "full_width_punctuation"
                };
                tracing::debug!(english, full_width, "toggled full-width punctuation");
                self.persist("general", key, full_width);
            }
            StatusEvent::ToggleStatusBar => {
                self.config.status_enabled = !self.config.status_enabled;
                self.persist("status_bar", "enabled", self.config.status_enabled);
            }
            StatusEvent::OpenSymbolPanel => {
                tracing::debug!("opening symbol panel from status/menu");
                self.open_panel_for(self.mode_session);
            }
            StatusEvent::OpenSettings => {
                self.status.open_settings();
                return;
            }
            StatusEvent::OpenLegacySettings => {
                self.status.open_legacy_settings();
                return;
            }
            StatusEvent::OpenDownload => {
                self.status.open_download();
                return;
            }
            StatusEvent::Moved(x, y) => {
                self.config.status_pos = Some((x, y));
                self.persist_many([
                    ("status_bar", "x", i64::from(x).into()),
                    ("status_bar", "y", i64::from(y).into()),
                ]);
            }
            StatusEvent::RefreshDisplay => {
                self.reconcile_status();
                return;
            }
            StatusEvent::ForegroundInactive { observed_activity } => {
                if self.ime_active && self.ime_activity_seq == observed_activity {
                    tracing::debug!(
                        observed_activity,
                        "no IME activity after foreground change, hiding status bar"
                    );
                    self.ime_active = false;
                    self.reconcile_status();
                }
                return;
            }
            StatusEvent::RestartServer => {
                tracing::info!("indicator menu requested server restart");
                if let Ok(exe) = std::env::current_exe() {
                    let mut cmd = std::process::Command::new(&exe);
                    if let Some(dir) = exe.parent() {
                        cmd.current_dir(dir);
                    }
                    cmd.arg("--restart-wait");
                    if std::env::args().any(|a| a == "--hook-mode") {
                        cmd.arg("--hook-mode");
                    }
                    if let Err(error) = cmd.spawn() {
                        tracing::error!(%error, exe = %exe.display(), "重启 YimaServer 失败");
                    }
                }
                std::process::exit(0);
            }
            StatusEvent::SwitchScheme(id) => {
                self.switch_to_scheme_id(&id);
            }
            StatusEvent::ExitServer => {
                tracing::info!("indicator menu requested server exit");
                std::process::exit(0);
            }
        }
        self.reconcile_status();
    }

    /// 任务栏图标右键菜单：标点与悬浮条的开关写回配置文件（热加载会再读回来），设置程序交给 UI 起。
    pub(super) fn handle_indicator(&mut self, command: IndicatorCommand) {
        match command {
            IndicatorCommand::TogglePunctuation => {
                self.handle_status_event(StatusEvent::TogglePunctuation);
            }
            IndicatorCommand::ToggleStatusBar => {
                self.handle_status_event(StatusEvent::ToggleStatusBar);
            }
            IndicatorCommand::OpenSettings => self.status.open_settings(),
            IndicatorCommand::OpenLegacySettings => self.status.open_legacy_settings(),
            IndicatorCommand::OpenDownload => self.status.open_download(),
            IndicatorCommand::OpenSymbolPanel => self.open_panel_for(self.mode_session),
            IndicatorCommand::ShowMenu { x, y } => {
                let english = self.english && self.config.english_mode;
                let schemes = self.favorite_scheme_menu_items();
                self.status.show_indicator_menu(IndicatorMenu {
                    point: (x, y),
                    english,
                    english_enabled: self.config.english_mode,
                    full_width: self.full_width_for(english),
                    status_bar: self.config.status_enabled,
                    update_available: self.update_available(),
                    schemes,
                });
            }
        }
    }

    /// 从 `[general] favorite_schemes`（空时回退全部已启用方案）组装任务栏「中」右键的「切换方案」子菜单。
    fn favorite_scheme_menu_items(&self) -> Vec<SchemeMenuItem> {
        let cfg = self
            .config_path()
            .and_then(|p| Config::load(p).ok())
            .unwrap_or_default();
        let general = &cfg.general;
        let active_code = general.code();
        let active_sp = general.custom_shuangpin();
        let active_scheme = general.scheme();

        let mut catalog: Vec<(String, String, bool)> = vec![(
            "pinyin".to_owned(),
            "全拼".to_owned(),
            active_code.is_none() && active_sp.is_none() && active_scheme == Scheme::Pinyin,
        )];
        let user_dirs = self.reload.as_ref().and_then(|r| r.dirs.user.as_ref());
        let bundled = self
            .reload
            .as_ref()
            .and_then(|r| r.dirs.bundled_schemes.as_deref());
        let ext = user_dirs.map(|u| u.schemes_dir(&general.schemes_dir));
        let local_root = user_dirs.map(|u| u.custom());
        for entry in yima_platform::code_schemes::list_in(
            local_root.as_deref(),
            ext.as_deref(),
            bundled,
        ) {
            let active = active_code.as_deref() == Some(entry.id.as_str());
            catalog.push((format!("code:{}", entry.id), entry.label, active));
        }
        for entry in yima_platform::shuangpin_schemes::list_in(
            local_root.as_deref(),
            ext.as_deref(),
            bundled,
        ) {
            let active = active_sp.as_deref() == Some(entry.id.as_str());
            catalog.push((entry.id, entry.label, active));
        }

        if !general.favorite_schemes.is_empty() {
            let mut out = Vec::new();
            for fav_id in &general.favorite_schemes {
                if !general.is_scheme_enabled(fav_id) {
                    continue;
                }
                if let Some((id, label, active)) = catalog.iter().find(|(k, ..)| k == fav_id) {
                    out.push(SchemeMenuItem {
                        id: id.clone(),
                        label: label.clone(),
                        active: *active,
                    });
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
        catalog
            .into_iter()
            .filter(|(id, ..)| general.is_scheme_enabled(id))
            .take(12)
            .map(|(id, label, active)| SchemeMenuItem { id, label, active })
            .collect()
    }

    /// 响应状态栏右键菜单的方案切换：写入 `config.toml` 并立即热重载。
    fn switch_to_scheme_id(&mut self, id: &str) {
        let Some(path) = self.config_path().map(std::path::Path::to_path_buf) else {
            return;
        };
        let edits: Vec<(&str, &str, toml_edit::Value)> = if let Some(code_id) = id.strip_prefix("code:") {
            vec![
                ("general", "code", code_id.into()),
                ("general", "scheme", "off".into()),
            ]
        } else {
            vec![
                ("general", "scheme", id.into()),
                ("general", "code", "off".into()),
            ]
        };
        match Config::edit_and_load(&path, edits) {
            Ok(next) => {
                if let Some(reload) = &mut self.reload
                    && let Ok(meta) = std::fs::metadata(&reload.config_path)
                    && let Ok(modified) = meta.modified()
                {
                    reload.last_mtime = Some(modified);
                }
                self.apply_config(&next);
                let label = self.scheme_slot.scheme_label(next.general.scheme());
                let msg = yima_platform::scheme_switch_notice(
                    (!label.is_empty()).then_some(label.as_str()),
                );
                self.show_scheme_switch_toast(msg);
                self.reconcile_status();
            }
            Err(error) => tracing::warn!(%error, %id, "状态栏右键切换方案失败"),
        }
    }

    /// 在当前输入光标位置（无光标时回退屏幕鼠标位置）弹出 1.8 秒方案切换浮窗提示。
    pub(in crate::dispatch) fn show_scheme_switch_toast(&mut self, msg: String) {
        self.notice = Some(msg.clone());
        self.word_notice = Some((
            msg,
            std::time::Instant::now() + std::time::Duration::from_millis(1800),
        ));
        let frame = self.self_drawn_frame();
        self.reconcile_candidates(&frame);
    }

    /// 快捷键在简体与上次用的繁体之间切换输出字形，沿用 Core 转换并保留当前组句。
    /// 切到简体时把切走前那一档记进 `last_traditional`，下次切回去还是它。
    pub(super) fn toggle_traditional(&mut self) {
        let current = self.engine.traditional();
        let mut edits: Vec<(&'static str, &'static str, toml_edit::Value)> =
            Vec::with_capacity(2);
        let next = if current == TraditionalVariant::Off {
            self.config.last_traditional
        } else {
            self.config.last_traditional = current;
            edits.push(("general", "last_traditional", current.key().into()));
            TraditionalVariant::Off
        };
        self.config.traditional = next != TraditionalVariant::Off;
        self.engine.set_traditional(next);
        edits.push(("general", "traditional_variant", next.key().into()));
        self.persist_many(edits);
        tracing::debug!(traditional = next.key(), "切换简繁输出");
    }

    /// 写回配置文件一个键并同步更新热加载 `last_mtime`，避免下一秒把自己写的文件当外部改动重载；没有配置路径（测试）就只改内存。
    pub(in crate::dispatch) fn persist(
        &mut self,
        section: &str,
        key: &str,
        value: impl Into<toml_edit::Value>,
    ) {
        self.persist_many([(section, key, value.into())]);
    }

    /// 单次原子写入多个配置键并刷新热加载时间戳。
    pub(in crate::dispatch) fn persist_many<'a>(
        &mut self,
        edits: impl IntoIterator<Item = (&'a str, &'a str, toml_edit::Value)>,
    ) {
        let Some(path) = self.config_path() else {
            return;
        };
        if let Err(error) = Config::edit_and_load(path, edits) {
            tracing::warn!(%error, "批量写回配置失败");
            return;
        }
        if let Some(reload) = &mut self.reload
            && let Ok(meta) = std::fs::metadata(&reload.config_path)
            && let Ok(modified) = meta.modified()
        {
            reload.last_mtime = Some(modified);
        }
    }

    /// 当前模式下标点转不转全角：中英各一份配置。
    pub(super) fn full_width_for(&self, english: bool) -> bool {
        if english {
            self.config.english_full_width
        } else {
            self.config.full_width
        }
    }

    /// 开着且逸码在前台就显示，否则收起。热加载后也调一次。
    pub(super) fn reconcile_status(&mut self) {
        match self.ime_active.then_some(self.english) {
            Some(english) if self.config.status_enabled => {
                self.status.show_status(StatusView {
                    english,
                    zhuyin: self.config.scheme == Scheme::Zhuyin,
                    scheme: Some(self.scheme_slot.scheme_label(self.config.scheme))
                        .filter(|label| !label.is_empty()),
                    full_width: self.full_width_for(english),
                    appearance: self.config.appearance,
                    anchor: self.config.status_pos,
                    size: self.config.status_size,
                    mode: self.input_mode(),
                });
            }
            _ => self.status.hide_status(),
        }
    }
}
