//! 输入框的编号：编辑状态按它存在 `Settings::fields` 里。

/// 输入框：云服务页的三个，中英文页的保持半角符号，输入页的自定义模糊音，短语编辑卡片里的三个，生词本页的搜索框。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldId {
    BaseUrl,
    Model,
    ApiKey,

    /// 中英文页「保持半角的符号」（`[general] half_width_symbols`）。
    HalfWidthSymbols,

    /// 输入页「自定义规则」（`[fuzzy] custom`）：几条 `音=音` 空格隔开。
    FuzzyCustom,
    PhraseCode,
    PhraseWeight,
    PhraseText,
    /// 生词本页的搜索框，不存进配置。
    VocabularySearch,
    /// 外观页主题卡片搜索框，不存进配置。
    ThemeSearch,

    /// 词库页「加一条屏蔽词」的输入框：回车加进去、顺手清空，不直接对应某个配置键。
    BlockedWord,

    /// 高级页 WebDAV 云同步配置（密码仅写本地 `.env`，不写进 `config.toml`）。
    WebDavUrl,
    WebDavUsername,
    WebDavPassword,

    /// 输入页直接辅码自定义：分隔符（如 `;` / `/`）与辅码字母集（如 `aeiuvo`）。
    AuxSeparator,
    AuxAlphabet,

    /// `[super_comment]` 来源标记自定义文本。
    MarkerShortcode,
    MarkerUserPhrase,
    MarkerUserDict,
    MarkerSystemWord,
    MarkerAiWord,
    MarkerCustomPhrase,
    MarkerSentence,

    /// 《顶功·集萃》大小码集合与逐位模板。
    DingMajorKeys,
    DingMinorKeys,
    DingPattern,

    /// Super Tips 快捷上屏单键。
    SuperTipsCommitKey,

    /// `[reverse_lookup]` 多路反查前缀（拆字 / 独立笔画 / 形码 / 独立拼音 / 形码临时拼音）。
    ReverseChaiziPrefix,
    ReverseStrokePrefix,
    ReverseShapePrefix,
    ReverseStandalonePinyinPrefix,
    ReversePinyinPrefix,

    /// `[download]` 自定义镜像基址与代理地址。
    DownloadCustomMirror,
    DownloadProxy,

    /// `[general]` 单独禁用的成对符号与自定义配对。
    PairDisabled,
    PairCustom,
}

impl FieldId {
    /// 存进配置的那几个（短语的几个随卡片一起存）。
    pub const ALL: [Self; 31] = [
        Self::BaseUrl,
        Self::Model,
        Self::ApiKey,
        Self::HalfWidthSymbols,
        Self::FuzzyCustom,
        Self::BlockedWord,
        Self::WebDavUrl,
        Self::WebDavUsername,
        Self::WebDavPassword,
        Self::AuxSeparator,
        Self::AuxAlphabet,
        Self::MarkerShortcode,
        Self::MarkerUserPhrase,
        Self::MarkerUserDict,
        Self::MarkerSystemWord,
        Self::MarkerAiWord,
        Self::MarkerCustomPhrase,
        Self::MarkerSentence,
        Self::DingMajorKeys,
        Self::DingMinorKeys,
        Self::DingPattern,
        Self::SuperTipsCommitKey,
        Self::ReverseChaiziPrefix,
        Self::ReverseStrokePrefix,
        Self::ReverseShapePrefix,
        Self::ReverseStandalonePinyinPrefix,
        Self::ReversePinyinPrefix,
        Self::DownloadCustomMirror,
        Self::DownloadProxy,
        Self::PairDisabled,
        Self::PairCustom,
    ];

    /// 配置文件里的键（[`Self::HalfWidthSymbols`] 在 `[general]`，[`Self::FuzzyCustom`] 在 `[fuzzy]`，其余在 `[predict]`）。
    pub fn key(self) -> &'static str {
        match self {
            Self::BaseUrl => "base_url",
            Self::Model => "model",
            Self::ApiKey => "api_key",
            Self::HalfWidthSymbols => "half_width_symbols",
            Self::FuzzyCustom => "custom",
            Self::PhraseCode => "code",
            Self::PhraseWeight => "weight",
            Self::PhraseText => "text",
            Self::VocabularySearch => "vocabulary-search",
            Self::ThemeSearch => "theme-search",
            // 屏蔽词输入框不直接对应某个键（提交时整张表一起写）
            Self::BlockedWord => "blocked",
            Self::WebDavUrl => "url",
            Self::WebDavUsername => "username",
            Self::WebDavPassword => "password",
            Self::AuxSeparator => "separator",
            Self::AuxAlphabet => "alphabet",
            Self::MarkerShortcode => "shortcode_marker",
            Self::MarkerUserPhrase => "user_phrase_marker",
            Self::MarkerUserDict => "user_dict_marker",
            Self::MarkerSystemWord => "system_word_marker",
            Self::MarkerAiWord => "ai_word_marker",
            Self::MarkerCustomPhrase => "custom_phrase_marker",
            Self::MarkerSentence => "sentence_marker",
            Self::DingMajorKeys => "ding_major_keys",
            Self::DingMinorKeys => "ding_minor_keys",
            Self::DingPattern => "ding_pattern",
            Self::SuperTipsCommitKey => "commit_key",
            Self::ReverseChaiziPrefix => "chaizi_prefix",
            Self::ReverseStrokePrefix => "stroke_prefix",
            Self::ReverseShapePrefix => "shape_prefix",
            Self::ReverseStandalonePinyinPrefix => "standalone_pinyin_prefix",
            Self::ReversePinyinPrefix => "pinyin_prefix",
            Self::DownloadCustomMirror => "custom_mirror_url",
            Self::DownloadProxy => "proxy",
            Self::PairDisabled => "pair_disabled",
            Self::PairCustom => "pair_custom",
        }
    }
}
