//! 平台层共用的、与具体窗口系统无关的部分：配置文件，以及将来 Core 与壳之间的协议类型。
//!
//! 这里的类型必须可序列化：macOS / Linux 上 Core 与壳同进程，Windows 上 Core 在独立
//! Server 进程，同一套类型两边都用。

pub mod aux_schemes;
pub mod candidate_menu;
pub mod code_schemes;
pub mod code_tables;
mod config;
pub mod deploy;
pub mod dirs;
mod error;
pub mod extra_dictionaries;
pub mod glyph_locale;
mod i18n;
pub mod input_indicator;
pub mod logs;
#[cfg(windows)]
pub use yima_ipc::pipe;
pub mod pronunciations;
pub use yima_ipc::protocol;
pub mod resources;
pub mod rime_config;
mod scheme;
pub mod scheme_dict_cache;
pub mod scheme_manifest;
pub mod shuangpin_schemes;
mod spelling_config;
pub use spelling_config::apply_spelling_rules;
#[cfg(test)]
mod test_support;
mod user_dirs;

pub use config::{
    Appearance, AppsConfig, AutoPhraseConfig, AuxCodeConfig, BUILTIN_MARKER_SYMBOLS,
    CLIPBOARD_HISTORY_LIMITS, CandidateRenderer, ClipboardConfig, ClipboardEdge, CodeRules,
    CommitKey, CommitKeys, CommitRoute, Config, DEFAULT_CLIPBOARD_EXCLUDED_APPS, DEFAULT_DOMAINS,
    DEFAULT_DOWNLOAD_CONNECT_TIMEOUT_SEC, DEFAULT_DOWNLOAD_MAX_RETRIES, DEFAULT_DOWNLOAD_PROXY,
    DEFAULT_DOWNLOAD_READ_TIMEOUT_SEC, DEFAULT_ENGLISH_CANDIDATES_ON,
    DEFAULT_ENGLISH_CANDIDATES_ON_LINUX, DEFAULT_ENGLISH_CANDIDATES_ON_MACOS,
    DEFAULT_ENGLISH_CANDIDATES_ON_WINDOWS, DEFAULT_GLASS_OPACITY, DEFAULT_KEY_HINT_OPACITY,
    DEFAULT_PAGE_KEYS, DEFAULT_PAGE_SIZE, DEFAULT_THEME, DictionariesConfig, DownloadConfig,
    DownloadMirror, DownloadProxy, EmojiCount, FontSize, GeneralConfig, HighlightKeys, KeyBinding,
    KeyCombo, KeyConflict, KeyHintMode, KeyScope, LEARNING_LANGUAGE_OFF, LayoutMode, LocalModel,
    LocalModelConfig, LogLevel, MAX_PAGE_SIZE, MAX_PHRASE_IMPORT_BYTES, MarkerFactor,
    ModelFilesStamp, Modifiers, NumpadDigit, PAGE_KEY_OPTIONS, PageKeys, PickCharKeys, PreeditMode,
    QuickSelectKeys, ReverseLookupConfig, Scheme, ShiftLetter, ShortcutConfig, SuperCommentConfig,
    SuperTipsConfig, SwitchKey, SwitchKeys, ThirdInputMethod, UI_LANGUAGE_DEFAULT,
    UI_LANGUAGE_SYSTEM, UpdateChannel, UpdateConfig, WEBDAV_PASSWORD_ENV, WebDavConfig, ZhiyiTier,
    appearance_label, export_phrases, export_settings, font_size_to_toml, import_phrases,
    import_settings, layout_mode_label, load_webdav_password, model_dir_stamp, preedit_mode_label,
    save_webdav_password, scheme_label, scheme_name, slot_label, switch_key_label,
    switch_keys_describe, gather_symbol_guide_conflict, validate_key_bindings,
};
pub use config::{
    MAX_SPELLING_RULE_BYTES, SpellingInputError, SpellingRulesConfig, SpellingRulesSummary,
};
pub use error::ConfigError;
pub use scheme::{PreparedScheme, SchemeMeta, SchemeSlot, scheme_switch_notice};
pub use user_dirs::UserDirs;
