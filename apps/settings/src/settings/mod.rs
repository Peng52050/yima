//! 设置程序的状态：配置文件（唯一事实源）、主题库、当前页。改动一律原地写回配置文件再重读，输入法热加载它。
//! 结构体与构造在这里，各职责的 `impl` 在子模块。

mod app;
pub(crate) mod aux_preview;
pub(crate) mod backup;
mod clear;
mod clipboard;
mod config;
mod fields;
mod library;
mod navigation;
mod ollama;
mod phrases;
mod reverse_pool;
pub(crate) mod rime_punctuation;
mod search;
mod shortcodes;
mod single_codes;
pub use single_codes::SingleCodesAction;
mod shortcuts;
pub(crate) mod spelling;
mod themes;
mod transfer;
mod vocabulary;

#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use bamboo_slip::{FamilyId, Key, ParentWindow, SvgImage, TextEdit, Waker};
use yima_download::Downloads;
use yima_download::dicts::DictIndex;
use yima_platform::{Appearance, Config};
use yima_render::{TextSizes, Theme, ThemeLibrary};

use crate::jobs::connection_check::CloudTest;
use crate::jobs::dict_index::Shelf;
use crate::jobs::download::{OfflineModelJob, cache_dir, downloads_dir};
use crate::jobs::export::ExportJob;
use crate::jobs::import::ImportJob;
use crate::jobs::model_index::ModelIndex;
use crate::jobs::restore::Restore;
use crate::jobs::update_check::UpdateCheck;
use crate::jobs::webdav::WebDavJob;
use crate::library::Library;
use crate::message::{ClearTarget, FieldId, Popup, SizeKind, ThemeFilter, ThemeViewMode};
use crate::page_id::PageId;
use crate::phrase_editor::PhraseEditor;
use crate::search::Search;
use crate::shortcut::Shortcut;
use crate::stats::Stats;
use crate::system::action::Action;
use crate::view::previews::Previews;
use crate::vocabulary::Vocabulary;

/// 字号步进的范围（点）。
const SIZES: std::ops::RangeInclusive<f32> = 6.0..=72.0;

pub struct Settings {
    path: PathBuf,

    pub config: Config,

    pub themes: ThemeLibrary,
    pub theme_filter: ThemeFilter,
    pub theme_view_mode: ThemeViewMode,
    pub theme_preview_id: Option<String>,
    pub theme_page: usize,

    pub page: PageId,

    /// 看过的页，工具栏的后退箭头按它倒回去；前进箭头走 `forward`。
    pub back: Vec<PageId>,

    pub forward: Vec<PageId>,

    /// 系统是深色：设置窗口自己跟它走，候选窗「跟随系统」时也按它。
    pub system_dark: bool,

    /// 窗口背后垫了系统材质（macOS 毛玻璃、Windows Mica），配色要在该透的地方留半透明。
    pub backdrop: bool,

    pub previews: RefCell<Previews>,

    reverse_pool: reverse_pool::ReversePool,

    pub logo: Option<Arc<SvgImage>>,

    /// 侧栏品牌字用的宋体字族。
    pub serif: FamilyId,

    /// 开着的下拉菜单。
    pub menu: Option<Popup>,

    /// 本机字族，第一次打开字体菜单时扫。
    pub fonts: Option<Vec<String>>,

    /// 点过一次、等再点一次确认的动作（清空输入日志）；点了别的就作废。
    pub armed: Option<Action>,
    pub clear_armed: Option<(ClearTarget, std::time::Instant)>,
    undo_clear: Option<clear::UndoSnapshot>,
    pub backup_layers: [bool; 3],
    pub backup_snapshots: Vec<backup::BackupSnapshot>,
    pub backup_selected: usize,

    /// 配置文件读不了时的错误：这时界面按缺省值显示，每页顶上都提示，改好了重读成功就清掉。
    pub config_error: Option<String>,

    /// 做完一件事的那句话和它显示在哪一行下面（[`Action::slot`]、`"cloud"`），点了别的就收掉。
    pub notice: Option<(&'static str, String)>,

    /// 输入框的编辑状态；回车或离开时才存进配置。
    pub fields: HashMap<FieldId, TextEdit>,

    pub aux_preview: aux_preview::AuxPreview,

    pub tolerant_spelling_editor: spelling::SpellingEditor,
    pub spelling_editor: spelling::SpellingEditor,
    pub rime_punctuation_editor: Option<TextEdit>,
    pub rime_import: Option<yima_platform::rime_config::RimeImportReport>,
    pub semicolon_split_shortcodes: Option<(String, String, usize)>,
    pub scheme_dict_plan: Option<yima_platform::scheme_dict_cache::rime_tree::SchemeDictPlan>,
    pub dirty_deploy: Vec<String>,

    pub cloud_test: CloudTest,

    pub ollama: ollama::OllamaManager,

    pub octagram_status: yima_lm::OctagramStatus,

    pub webdav: WebDavJob,

    pub update: UpdateCheck,

    /// 正在录的快捷键。
    pub recording: Option<Shortcut>,

    /// 词库与码表的清单，进词库页、导入、移除后重扫。
    pub library: Library,

    pub dictionary_removal: Option<crate::library::removal::Removal>,

    pub removed_dictionary: Option<crate::library::removal::Removed>,

    pub import: ImportJob,

    pub export: ExportJob,

    shortcode_job: Option<shortcodes::ShortcodeJob>,
    shortcode_prompt: Option<shortcodes::ImportPrompt>,
    pub shortcode_global: bool,
    pub dict_import_shape: bool,

    pub scheme_dict_rebuild: Option<std::sync::mpsc::Receiver<(String, Result<(), String>)>>,

    /// 正在下的模型或词库，一次一个。
    pub download: Downloads,

    /// 「词库」页从词库仓库取的可下载清单。
    pub dict_index: DictIndex,

    /// 「实验功能」从模型仓库取的模型清单。
    pub model_index: ModelIndex,

    /// 从老版本升上来时要补下的词库，依次下。
    pub restore: Restore,

    /// 「可下载的」那一节选着的标签。
    pub dict_shelf: Shelf,

    /// 点过一次「删除」、等再点一次确认的下载词库（id）；点了别的就作废。
    pub dict_remove_armed: Option<String>,

    /// 点过一次「删除」、等再点一次确认的模型（id）；点了别的就作废。
    pub remove_armed: Option<String>,

    /// Windows 原地更新正开着的模型时先临时关掉让后台释放 mmap 句柄，更新取消或失败时再恢复。
    pub(super) paused_for_update: Option<String>,

    /// 离线导入模型包时在 Windows 上临时关闭当前模型释放 mmap 句柄。
    pub(super) paused_for_offline_import: bool,

    /// 本地离线模型包导入任务。
    pub offline_import: OfflineModelJob,

    /// 「本地模型」页下载源与代理设置是否展开。
    pub download_source_open: bool,

    /// 开着的短语编辑卡片。
    pub phrase: Option<PhraseEditor>,
    phrase_page: usize,

    /// 统计页的数，进统计页时读。
    pub stats: Option<Stats>,

    /// 统计页在「云服务」层。
    pub stats_cloud: bool,

    /// 生词本页的词，进页时读；学习语言关着为 `None`。
    pub vocabulary: Option<Vocabulary>,

    waker: Option<Waker>,

    /// 主窗口句柄：系统文件对话框挂成它的子窗口，防止 Windows 下二级确认框失去归属或卡死。
    window: Option<ParentWindow>,

    /// 「关于」页的数据来源展开着。
    pub sources_open: bool,

    /// Windows 展开着的卡片（`view/parts/branch.rs` 里 `branch` 的 key）；不记进配置，下次打开都收着。
    pub expanded: Vec<Key>,

    pub search: Search,

    /// Windows 的系统 Ctrl + Space 开着；别的平台总是 `false`。打开窗口时读一次，改了再读。
    pub ctrl_space: bool,

    /// 缓存的符号表状态（仅在启动、切方案、导入/恢复/清除时刷新，避免 `view()` 每帧同步读盘）。
    pub symbol_guide_status: Option<yima_core::SymbolGuideStatus>,
    pub semicolon_status: Option<yima_core::SemicolonStatus>,

    /// 缓存的 WebDAV 密码是否已保存状态（避免高级页 `view()` 每帧读 `.env`）。
    pub has_webdav_password: bool,

    /// 切页懒刷新脏标记：未发生导入/改目录/重载时切回「词库」「输入」直接复用内存，避免每次换页同步扫盘。
    pub(super) library_dirty: bool,
    pub(super) schemes_dirty: bool,
    pub(super) themes_dirty: bool,
    pub(super) octagram_dirty: bool,
    pub(super) advanced_dirty: bool,
    pub(super) dirty_deploy_rx: Option<std::sync::mpsc::Receiver<Vec<String>>>,

    /// 仅记录实际被用户编辑过的输入框，切页时按需提交而非空转遍历全量 `FieldId::ALL`。
    pub(super) dirty_fields: std::collections::HashSet<FieldId>,
}

#[cfg(windows)]
fn system_ctrl_space() -> bool {
    crate::system::hotkey::ctrl_space_enabled()
}

#[cfg(not(windows))]
fn system_ctrl_space() -> bool {
    false
}

impl Settings {
    /// 改系统的 Ctrl + Space，没改成就在切换键下面说一句；勾选状态按系统实际的来。
    fn set_ctrl_space(&mut self, on: bool) {
        #[cfg(windows)]
        if let Err(error) = crate::system::hotkey::set_ctrl_space(on) {
            self.notice = Some(("switch-keys", error));
        }
        #[cfg(not(windows))]
        let _ = on;
        self.ctrl_space = system_ctrl_space();
    }

    pub fn load(path: PathBuf) -> Self {
        // macOS 偏好设置以前把密钥写在配置同目录的 .env 里，读进环境才知道密钥设没设、测试连接也用得上
        let _ = dotenvy::from_path(path.with_file_name(".env"));
        // 下线的取值（含章·知微）改写成现在的；只由设置程序做，输入法进程只读配置
        match Config::rewrite_retired_values(&path) {
            Ok(true) => tracing::info!("配置里已下线的取值改写成现在的"),
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, "改写配置里已下线的取值失败，照旧读"),
        }
        // 配置写坏了也要能打开设置：按缺省值显示、每页顶上提示，不然用户连改回来的地方都没有
        let (config, config_error) = match Config::load(&path) {
            Ok(config) => (config, None),
            Err(error) => {
                tracing::warn!(%error, "配置文件有错误，设置按缺省值打开");
                (Config::default(), Some(error.to_string()))
            }
        };
        // 冷启首屏只加载内置主题，148+ 外部主题延后至首次进入「外观」页再解析
        let themes = ThemeLibrary::load(None);
        let logo = SvgImage::parse(include_bytes!("../../assets/logo.svg"))
            .map(Arc::new)
            .inspect_err(|error| tracing::warn!(%error, "logo 解析失败"))
            .ok();
        let download_config = config.download.clone();
        let octagram_status = yima_lm::OctagramStatus::Unconfigured;
        let ollama = ollama::OllamaManager::default();
        let spelling_editor = spelling::SpellingEditor::new(
            spelling::SpellingKind::Correction,
            &config.spelling_rules.rules,
        );
        let tolerant_spelling_editor = spelling::SpellingEditor::new(
            spelling::SpellingKind::Tolerant,
            &config.tolerant_spelling_rules.rules,
        );
        // 备份快照、WebDAV 密码与万象语法模型状态均延后至首次进入对应页面加载
        let backup_snapshots = Vec::new();
        // 脏部署检测挪到一次性后台线程，不阻塞首帧出窗（零常驻，算完即退出）
        let dirty_deploy = Vec::new();
        let dirty_deploy_rx = crate::system::paths::user_dirs().map(|u| {
            let cfg_clone = config.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            let _ = std::thread::Builder::new()
                .name("yima-settings-dirty-check".to_owned())
                .spawn(move || {
                    let items = yima_platform::deploy::check_dirty_for(&u, &cfg_clone).dirty_items;
                    let _ = tx.send(items);
                });
            rx
        });
        let library = Library::scan_schemes_only(&config);
        Self {
            path,
            config,
            config_error,
            themes,
            theme_filter: ThemeFilter::All,
            theme_view_mode: ThemeViewMode::Cards,
            theme_preview_id: None,
            theme_page: 0,
            page: PageId::Input,
            back: Vec::new(),
            forward: Vec::new(),
            system_dark: false,
            backdrop: false,
            previews: RefCell::new(Previews::new()),
            reverse_pool: reverse_pool::ReversePool::default(),
            logo,
            serif: FamilyId::default(),
            menu: None,
            fonts: None,
            armed: None,
            clear_armed: None,
            undo_clear: None,
            backup_layers: [true, true, false],
            backup_snapshots,
            backup_selected: 0,
            notice: None,
            sources_open: false,
            expanded: Vec::new(),
            fields: HashMap::new(),
            aux_preview: aux_preview::AuxPreview::default(),
            spelling_editor,
            tolerant_spelling_editor,
            rime_punctuation_editor: None,
            rime_import: None,
            semicolon_split_shortcodes: None,
            scheme_dict_plan: None,
            dirty_deploy,
            cloud_test: CloudTest::default(),
            ollama,
            octagram_status,
            webdav: WebDavJob::default(),
            update: UpdateCheck::load(),
            recording: None,
            library,
            dictionary_removal: None,
            removed_dictionary: None,
            import: ImportJob::default(),
            export: ExportJob::default(),
            shortcode_job: None,
            shortcode_prompt: None,
            shortcode_global: false,
            dict_import_shape: false,
            scheme_dict_rebuild: None,
            download: Downloads::with_config(downloads_dir(), download_config),
            dict_index: DictIndex::new(cache_dir()),
            model_index: ModelIndex::new(cache_dir()),
            restore: Restore::default(),
            dict_shelf: Shelf::default(),
            dict_remove_armed: None,
            remove_armed: None,
            paused_for_update: None,
            paused_for_offline_import: false,
            offline_import: OfflineModelJob::default(),
            download_source_open: false,
            phrase: None,
            phrase_page: 0,
            stats: None,
            stats_cloud: false,
            vocabulary: None,
            waker: None,
            window: None,
            search: Search::default(),
            ctrl_space: system_ctrl_space(),
            symbol_guide_status: None,
            semicolon_status: None,
            has_webdav_password: false,
            library_dirty: true,
            schemes_dirty: false,
            themes_dirty: true,
            octagram_dirty: true,
            advanced_dirty: true,
            dirty_deploy_rx,
            dirty_fields: std::collections::HashSet::new(),
        }
        .with_fields()
        .with_cached_statuses()
    }

    fn with_cached_statuses(mut self) -> Self {
        self.refresh_symbol_statuses();
        self
    }

    /// 刷新缓存的 `/` 与 `;` 引导符号状态，确保 `view()` 渲染热路径零磁盘 I/O。
    pub(super) fn refresh_symbol_statuses(&mut self) {
        let scope = self.config.shortcode_scope();
        if let Some(schemes) = crate::system::paths::user_dir().map(|d| d.join("schemes")) {
            self.symbol_guide_status = Some(yima_core::symbol_guide_status(&schemes, &scope));
            self.semicolon_status = Some(yima_core::semicolon_status(&schemes, &scope));
        } else {
            self.symbol_guide_status = None;
            self.semicolon_status = None;
        }
    }

    /// 刷新缓存的 WebDAV 密码存在状态，避免渲染热路径每帧读取 `.env`。
    pub(super) fn refresh_webdav_password_status(&mut self) {
        self.has_webdav_password = crate::system::paths::user_dir()
            .as_deref()
            .and_then(yima_platform::load_webdav_password)
            .is_some();
    }

    /// 刷新万象 `.gram` 语法模型目录状态。
    pub(super) fn refresh_octagram_status(&mut self) {
        self.octagram_status = inspect_octagram(&self.config.model.octagram_dir);
    }

    /// 通过 IPC 通知运行中的 `YimaServer` 立即热重载已编译二进制资源与词库/符号缓存。
    pub(super) fn notify_server_reload(&self) {
        let _ = yima_platform::deploy::send_reload_binaries();
    }

    /// 新建一个挂在设置主窗口下的系统文件对话框。
    pub(super) fn file_dialog(&self) -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new();
        match &self.window {
            Some(window) => dialog.set_parent(window),
            None => dialog,
        }
    }

    /// 候选窗该用深色：按「外观」设置，跟随系统时看系统。
    pub fn candidate_dark(&self) -> bool {
        match self.config.general.appearance() {
            Appearance::System => self.system_dark,
            Appearance::Light => false,
            Appearance::Dark => true,
        }
    }

    /// 当前主题，按外观与设置里的字号换好。
    pub fn theme(&self, id: &str) -> Theme {
        let general = &self.config.general;
        self.themes
            .resolve(id, self.candidate_dark())
            .with_text_sizes(TextSizes::new(
                general.candidate_font_size.0,
                general.annotation_font_size.0,
            ))
            .with_candidate_weight(general.candidate_font_weight())
            .with_compact(general.compact_panel)
            .with_corner_radius(general.corner_radius_px())
    }

    /// 字重框里显示的数：设置里写了用它，没写用主题的。
    pub fn weight(&self) -> u16 {
        let general = &self.config.general;
        general
            .candidate_font_weight()
            .or_else(|| self.theme(general.theme_id()).theme_weight("candidate"))
            .unwrap_or(400)
    }

    /// 字号框里显示的数：设置里写了用它，没写用主题的。
    pub fn size(&self, kind: SizeKind) -> f32 {
        let general = &self.config.general;
        let (own, name) = match kind {
            SizeKind::Candidate => (general.candidate_font_size, "candidate"),
            SizeKind::Annotation => (general.annotation_font_size, "annotation"),
        };
        own.get()
            .or_else(|| self.theme(general.theme_id()).theme_size(name))
            .unwrap_or(13.0)
    }
}

/// 探测万象 / Rime `.gram`（Octagram）语法模型状态（优先用户指定文件夹，否则自动探测 `user/models`）。
fn inspect_octagram(configured_dir: &str) -> yima_lm::OctagramStatus {
    let trimmed = configured_dir.trim();
    if !trimmed.is_empty() {
        return yima_lm::OctagramModel::inspect_dir(std::path::Path::new(trimmed));
    }
    if let Some(dirs) = crate::system::paths::user_dirs() {
        let fallback = dirs.models();
        let status = yima_lm::OctagramModel::inspect_dir(&fallback);
        if status.is_ready()
            || matches!(
                status,
                yima_lm::OctagramStatus::Unverified { .. }
                    | yima_lm::OctagramStatus::Invalid { .. }
            )
        {
            return status;
        }
    }
    yima_lm::OctagramStatus::Unconfigured
}
