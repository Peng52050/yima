//! 控件产出的消息：多数是「把配置文件里的某一项改成某个值」，其余是界面自己的状态与按钮动作。

mod field_id;
mod popup;
mod size_kind;

pub use field_id::FieldId;
pub use popup::Popup;
pub use size_kind::SizeKind;

use bamboo_slip::{Edit, KeyPress};
use yima_core::Language;
use yima_download::Item;

use crate::library::Kind;
use crate::page_id::PageId;
use crate::shortcut::Shortcut;
use crate::system::action::Action;
use crate::vocabulary::{Filter, Format, Sort, View};

#[derive(Debug, Clone)]
pub enum Message {
    Page(PageId),
    /// 打开设置页，并定位指定文案的可见设置行。
    PageAtRow(PageId, &'static str),
    ThemeFilter(ThemeFilter),
    ThemeViewMode(ThemeViewMode),
    ThemePreview(String),
    ThemePage(usize),
    /// 复制一个标记到剪贴板，配置保持不变。
    CopyMarker(&'static str),
    /// 辅码试打只更新预览，不保存配置。
    EditAuxPreview(usize, Edit),
    ResetAuxPreview(usize),
    CopyAuxPreview(String),
    EditDingPreview(usize, Edit),
    ResetDingPreview(usize),
    EditSpellingRules(Edit),
    SaveSpellingRules,
    RestoreSpellingRules,
    EnableSpellingRules(bool),
    EditTolerantSpellingRules(Edit),
    SaveTolerantSpellingRules,
    RestoreTolerantSpellingRules,
    EnableTolerantSpellingRules(bool),
    /// 工具栏的前后箭头：回到上一个看过的页、再走回来。
    Back,
    Forward,
    /// 原地改配置文件里的 `[分节] 键 = 值`。
    Set(&'static str, &'static str, toml_edit::Value),
    /// 同上，值是字符串数组。
    SetList(&'static str, &'static str, Vec<String>),
    /// 改当前形码方案的一条按键规则（`[code.<id>] 键 = 值`，id 是 `[general] code` 选的那套）。
    SetCodeRule(&'static str, bool),
    /// 改当前形码方案的字符串型规则（定长/顶功模式、空码策略等）。
    SetCodeRuleStr(&'static str, &'static str),
    /// 一键应用内置顶功方案预设（逸码 / 奕码 / 易码）。
    ApplyDingPreset(&'static str),
    /// 改当前主题的自定义字体（`[theme_fonts] <theme_id> = "<font>"`，空串为「跟随主题」）。
    SetThemeFont(String),
    OpenMenu(Popup),
    /// 关掉弹出菜单（点了菜单外面、按了 Esc）。
    CloseMenu,
    Size(SizeKind, i32),
    /// 候选字字重加减一档（100）。
    Weight(i32),
    ResetSizes,
    Run(Action),
    /// 输入框里的一次编辑（打字、挪光标、输入法组字）。
    Edit(FieldId, Edit),
    /// 回车或离开输入框：存进配置。
    Commit(FieldId),
    /// Esc：扔掉没存的改动。
    Cancel(FieldId),
    TestCloud,
    CancelCloudTest,
    /// 一键应用本地离线 LLM 预设（Ollama / llama-server）。
    ApplyLlmPreset(&'static str, &'static str),
    /// 选择万象 / Rime `.gram`（Octagram）语法模型文件夹。
    PickOctagramDir,
    /// 清除万象 `.gram` 语法模型目录配置。
    ClearOctagramDir,
    /// 启停本地便携版 Ollama 服务（点击状态指示按钮）。
    ToggleOllamaService,
    /// 选择便携版 Ollama 所在文件夹。
    PickOllamaDir,
    /// 清除便携版 Ollama 目录配置（回退系统 PATH）。
    ClearOllamaDir,
    /// 直接从设置页拉取当前选定的 Ollama 模型并校验可用性。
    PullOllamaModel,
    /// 单独刷新本地万象 `.gram` 文件状态。
    RefreshOctagramStatus,
    /// 手动刷新本地 Ollama 服务状态。
    RefreshOllamaStatus,
    ProbeOllamaInference,
    CancelOllamaJob,
    /// 开始录这个快捷键。
    Record(Shortcut),
    /// 录制中按下的键。
    Recorded(Shortcut, KeyPress),
    /// Esc 或点了别处：不录了。
    StopRecording,
    /// 快捷键页的「恢复默认」。
    ResetShortcuts,
    /// 打开短语编辑卡片：`None` 新增，`Some(i)` 改第 i 条。
    OpenPhrase(Option<usize>),
    PhrasePage(usize),
    SavePhrase,
    /// 卡片里的「删除」（第一下只是确认）。
    DeletePhrase,
    ClosePhrase,
    /// 列表里直接开关第 i 条。
    TogglePhrase(usize),
    TogglePhraseScope,
    ShortcodeScope(bool),
    DictImportScope(bool),
    /// 选文件导入短语，与已有的合并。
    ImportPhrases,
    /// 选文件导入符号引导表（`.yaml` / `.yml` / `.txt`），编译为二进制文件存入 `user/schemes/public/symbols.ymsym`。
    OpenRimePunctuation,
    EditRimePunctuation(bamboo_slip::Edit),
    SaveRimePunctuation,
    ChooseRimePunctuation,
    CloseRimePunctuation,
    ImportSymbols,
    ImportSchemeSymbols,
    CheckSymbols,
    RestoreSymbols,
    /// 导入/恢复分号 `;` 引导表（全局通用或当前方案专用；混合文件自动分流）。
    ImportSemicolon { global: bool },
    RestoreSemicolon { global: bool },
    ImportSemicolonShortcodesSplit,
    /// 单文件读取 Rime `.yaml` 配置，自动备份并分流写入模糊音/容错/纠错/标点/符号/翻页与候选数。
    ImportRimeConfig,
    RestoreRimeBackup,
    /// 自定义方案词库管理（`.dict.yaml` import_tables 勾选、上移顺序、独立词库模式、四路部署与范例生成）。
    ToggleSchemeDictItem(String),
    MoveSchemeDictUp(usize),
    ToggleSchemeIndependentDict,
    SaveAndDeploySchemeDicts,
    ResetSchemeDictsDefault,
    WriteYongSampleSchemeToml,
    /// 仅向当前方案导入，切换方案后重新核对目标。
    ImportShortcodes,
    ShortcodeImportChoice(ShortcodeImportChoice),
    ManageSingleCodes(
        String,
        yima_platform::code_schemes::SingleTable,
        crate::settings::SingleCodesAction,
    ),
    UndoShortcodes,
    ShortcodePriority(bool),
    /// 导出系统/用户造词（按当前方案编码格式导出 `.dict.yaml` 或 TSV）。
    ExportSystemWords {
        yaml: bool,
    },
    /// 选文件导入万象 `tips_show.txt` / YAML / TSV，编译为 `user/schemes/tips.ymtip`。
    ImportTips,
    /// 选文件导入 Rime 反查词典（`.dict.yaml` / `.tsv`），编译存入全局 `schemes/public/` 或当前方案 `schemes/<id>/build/`。
    ImportReverse { global: bool },
    /// 检测有源表/词库改动后，一键全量编译二进制缓存并发送 IPC 通知 `YimaServer` 热重载。
    DeployAllBinaries,
    /// 高级页 WebDAV 云同步动作（测试连接 / 上传 / 拉取 / 双向同步）。
    WebDav(yima_download::webdav::WebDavAction),
    /// 把短语存成一个文件。
    ExportPhrases,
    /// 选文件导入 `.qjt` / `.zip` 主题包。
    ImportTheme,
    /// 选文件导入设置（支持 `.zip` 全盘备份与旧版 `.toml`）。
    ImportConfig,
    /// 导出分层全盘设置备份（`.zip`）。
    ExportConfig,
    /// 勾选/取消全盘备份分层（0 核心配置，1 个人数据，2 扩展资源）。
    ToggleBackupLayer(usize),
    /// 立即创建一份本地时间戳快照到 `user/backups/`。
    CreateBackupSnapshot,
    /// 选中 `user/backups/` 里的第几个快照。
    SelectBackupSnapshot(usize),
    /// 从当前选中的本地快照原子还原。
    RestoreBackupSnapshot,
    /// 一键归口散落于旧根目录/方案根目录的生成物至 `public/` 与 `<方案>/build/`。
    MigrateLegacySchemes,
    /// 选文件导入词库或码表。
    Import(Kind),
    /// 移除用户导入的一本（文件名不含扩展名）。
    Remove(Kind, String),
    ConfirmDictRemoval,
    CancelDictRemoval,
    RestoreRemovedDictionary,
    InspectLearnedWords,
    /// 词库页的屏蔽词：`add` 为真加进去，为假移出来（点条目上的移除）。
    BlockWord(String, bool),
    /// 把「我的词库」里的一本导出成 TSV（文件名不含扩展名）。
    ExportDict(String),
    RebuildSchemeDictionary(yima_platform::scheme_dict_cache::Source),
    /// 勾掉或勾上 Windows 的系统 Ctrl + Space（改的是系统设置，不是配置文件）。
    SystemCtrlSpace(bool),
    /// 表达式、问字两个模式键之一换成这个字母（撞了就对调）。
    ModeKey(&'static str, char),
    CheckUpdate,
    /// 实验功能里下载这个模型（模型清单里的 id；失败后的「重试」也是它）。
    DownloadModel(String),
    /// 「实验功能」页手动刷新模型清单。
    FetchModelIndex,
    /// 「词库」页从词库仓库取可下载的词库清单（失败后的「重试」也是它）。
    FetchDictIndex,
    /// 「词库」页下载清单里的这一本（id；更新与重试也是它）。
    DownloadDict(String),
    /// 删掉下载的这一本（id；第一下只是确认）。
    RemoveDownload(String),
    /// 「词库」页「可下载的」换标签：词库或释义表。
    DictShelf(crate::jobs::dict_index::Shelf),
    /// 点了作者名：交给系统打开这个主页（打开前再核一次地址）。
    OpenLink(String),
    /// 取消正在下的模型或词库。
    CancelDownload(Item),
    /// 删掉下好的模型（id；第一下只是确认）。
    RemoveModel(String),
    /// 实验功能里开一个模型（id；`None` 是关掉，不用模型）。
    UseModel(Option<String>),
    /// 展开 / 收起「本地模型」页的下载源与代理设置。
    ToggleDownloadSource,
    /// 选择本地模型包（`.zip` / `.tar.gz` / `.qjm`）导入 `downloads/models/`。
    ImportOfflineModel,
    /// 选择本地模型目录导入 `downloads/models/`。
    ImportOfflineModelDir,
    /// 打开模型下载目录（`downloads/models/`）。
    OpenModelsDir,
    /// 展开 / 收起 Windows 的一张展开卡片（从属项收在里面）。
    Expand(bamboo_slip::Key),
    /// 展开 / 收起「关于」页的数据来源。
    ToggleSources,
    /// 选一个程序，从它复制的内容不进剪贴板历史。
    ExcludeClipboardApp,
    /// 统计页切到「云服务」层（`false` 回「输入」层）。
    StatsCloud(bool),
    /// 清除本地输入与云服务统计数据。
    ClearStats,
    /// 打开当前生效自定义方案目录（默认 `user/schemes`）。
    OpenSchemesDir,
    /// 选择外部或本地自定义方案目录（写回 `[general] schemes_dir`）。
    PickSchemesDir,
    /// 恢复使用默认 `user/schemes` 自定义方案目录。
    ClearSchemesDir,
    /// 从「已发现自定义方案」列表中一键启用某个自定义方案。
    ActivateCustomScheme { id: String, is_code: bool },
    /// 混合保存模式：提交方案/辅码待编辑字段、刷新本地方案清单并触碰配置促使服务端即时重载。
    ApplyAndReloadSchemes,
    /// 搜索框里打字。
    Search(Edit),
    /// 搜索框里回车：跳到 ↑ ↓ 选到的那条，没选过跳第一条。
    SearchCommit,
    /// 搜索框里按 ↑ ↓（`true` 是往下）。
    SearchStep(bool),
    /// 搜索框里 Esc：清空，回到导航。
    ClearSearch,
    /// 点了第几条搜索结果。
    Jump(usize),
    /// 生词本切「时间线 / 词表」。
    VocabularyView(View),
    /// 生词本切到这门语言。
    VocabularyLanguage(Language),
    /// 时间线翻到这天。
    VocabularyDay(jiff::civil::Date),
    VocabularyFilter(Filter),
    VocabularySort(Sort),
    /// 生词本翻到第几页（从 0 起）。
    VocabularyPage(usize),
    /// 标这个词认识（`false` 取消）。
    VocabularyKnown(String, bool),
    VocabularyRemove(String),
    /// 清空生词本（第一下只是确认）。
    VocabularyClear,
    VocabularyExport(Format),
    /// 点了 ⓘ、「了解更多」或页面的帮助：打开这个网址（官网文档的一段）。
    OpenDoc(String),
    Clear(ClearTarget),
    UndoClear,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClearTarget {
    FuzzyCustom,
    TolerantSpelling,
    SpellingCorrection,
    RimePunctuation,
    RimeImported,
    DownloadMirror,
    DownloadProxy,
    WebDav,
    SymbolGuide,
    SemicolonGlobal,
    SemicolonScheme,
    Shortcodes,
    CustomPhrases,
    ImportedDictionaries,
    CustomCodeTables,
}

impl ClearTarget {
    pub const fn needs_confirm(self) -> bool {
        matches!(
            self,
            Self::RimeImported
                | Self::SymbolGuide
                | Self::SemicolonGlobal
                | Self::SemicolonScheme
                | Self::Shortcodes
                | Self::CustomPhrases
                | Self::ImportedDictionaries
                | Self::CustomCodeTables
        )
    }

    pub const fn slot(self) -> &'static str {
        match self {
            Self::FuzzyCustom => "fuzzy-custom",
            Self::TolerantSpelling => "tolerant-spelling-rules",
            Self::SpellingCorrection => "spelling-rules",
            Self::RimePunctuation => "rime-punctuation",
            Self::RimeImported => "rime-import",
            Self::DownloadMirror | Self::DownloadProxy => "download-source",
            Self::WebDav => "webdav",
            Self::SymbolGuide => "symbol_guide",
            Self::SemicolonGlobal | Self::SemicolonScheme => "semicolon-guide",
            Self::Shortcodes => "shortcodes",
            Self::CustomPhrases => "phrases-transfer",
            Self::ImportedDictionaries => "dictionaries",
            Self::CustomCodeTables => "code_tables",
        }
    }
}

impl Message {
    pub fn set(
        section: &'static str,
        key: &'static str,
        value: impl Into<toml_edit::Value>,
    ) -> Self {
        Self::Set(section, key, value.into())
    }
}

/// 简码导入页的显式操作，不把“替换”藏在系统弹窗的“否”按钮里。
#[derive(Debug, Clone, Copy)]
pub enum ShortcodeImportChoice {
    CodeFirst,
    WordFirst,
    Merge,
    Replace,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeViewMode {
    #[default]
    Cards,
    List,
}

impl ThemeViewMode {
    pub const ALL: [Self; 2] = [Self::Cards, Self::List];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cards => crate::i18n::tr("appearance.view_cards"),
            Self::List => crate::i18n::tr("appearance.view_list"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeFilter {
    #[default]
    All,
    Light,
    Dark,
}

impl ThemeFilter {
    pub const ALL: [Self; 3] = [Self::All, Self::Light, Self::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => crate::i18n::tr("appearance.filter_all"),
            Self::Light => crate::i18n::tr("appearance.filter_light"),
            Self::Dark => crate::i18n::tr("appearance.filter_dark"),
        }
    }
}
