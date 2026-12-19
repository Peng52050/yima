use yima_core::TraditionalVariant;
use yima_platform::protocol::KeyModifiers;
use yima_platform::{
    Appearance, AppsConfig, CandidateRenderer, CommitKeys, Config, FontSize, HighlightKeys,
    KeyBinding, KeyCombo, KeyHintMode, LayoutMode, LogLevel, NumpadDigit, PageKeys, PreeditMode,
    QuickSelectKeys, Scheme, SuperCommentConfig, SuperTipsConfig, SwitchKeys, ThirdInputMethod,
    validate_key_bindings,
};

use super::RenderSettings;

/// Router 要用的配置项，与 macOS 壳的 `Host` 字段对齐。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouterConfig {
    /// 每页候选数（`[general] page_size`）。
    pub page_size: usize,

    /// 云端候选在第一页预留的格数（`[predict] slots`）。
    pub cloud_slots: usize,

    /// 是否请求云端候选词和整句补全（`[predict] enabled`）。
    pub cloud_enabled: bool,

    /// 中文模式下 Shift+字母收进组句缓冲区（`[general] shift_letter = "compose"`）。
    /// 关着（缺省）时壳把大写字母交给应用，与以前一致。
    pub shift_letter_compose: bool,

    /// 中文组句中小键盘数字的用途（`[general] numpad_digit`）。
    pub numpad_digit: NumpadDigit,

    /// 候选排布（`[general] layout`）。
    pub layout: LayoutMode,

    /// 横排时上 / 下键把单行展开成多行矩阵（`[general] horizontal_grid`）。
    pub horizontal_grid: bool,

    /// 横排时翻页键也把单行展开成矩阵（`[general] grid_page_keys`）。
    pub grid_page_keys: bool,

    /// 候选窗口外观（`[general] appearance`，兼容旧写法见 [`yima_platform::GeneralConfig::appearance`]）。
    pub appearance: Appearance,

    /// 候选窗口 / 状态条由逸码渲染器还是 GDI 画（`[general] renderer`）。
    pub renderer: CandidateRenderer,

    /// 候选窗口字体的字族名（`[general] font`），空为系统字体；只对逸码渲染器生效。
    pub font: String,

    /// 候选窗口主题 id（`[general] theme`）；只对逸码渲染器生效。
    pub theme: String,

    /// 候选字、译文字号（`[general] candidate_font_size` / `annotation_font_size`）。
    pub font_sizes: (FontSize, FontSize),

    /// 候选字字重（`[general] candidate_font_weight`）；只对逸码渲染器生效。
    pub candidate_weight: Option<u16>,

    /// 过渡动画（`[general] animations`）。
    pub animations: bool,

    /// 玻璃态系统模糊材质开关（`[general] glass_backdrop`）。
    pub glass_backdrop: bool,

    /// 玻璃态底色不透明度（`[general] glass_opacity`，20–95）。
    pub glass_opacity: u8,

    /// 紧凑高占比候选面板开关（`[general] compact_panel`）。
    pub compact_panel: bool,

    /// 候选窗圆角半径（`[general] corner_radius`）。
    pub corner_radius: Option<u8>,

    /// 竖排窗口在光标上方时倒着排（`[general] vertical_reverse_above`）。
    pub reverse_above: bool,

    /// 开启译文显示时横排固定预留译文行高度（`!config.general.learning_language_off()`）。
    pub keep_annotation_line: bool,

    /// 用户主题目录的戳，热加载轮询时更新；不来自配置文件，重读配置时沿用。
    pub themes_stamp: u64,

    /// 拼音显示位置（`[general] preedit`）。
    pub preedit: PreeditMode,

    /// 翻页键对（`[general] page_keys`，上一页 / 下一页）。
    pub page_keys: (char, char),

    /// 同时启用的额外翻页键。
    pub extra_page_keys: PageKeys,

    /// 英文模式给不给英文候选（`[general] english_candidates`）。
    pub english_candidates: bool,

    /// 内置英文模式总开关（`[general] english_mode`）：关掉后状态条上的「中 / 英」不再切模式
    /// （切换键与语言栏按钮由 DLL 按同一项拦住，见 `com::service::mode`）。
    pub english_mode: bool,

    /// 首次使用时的中英模式。
    pub default_english: bool,

    /// 按应用 exe 名记住模式，缺省仍为全局共享。
    pub remember_mode_per_app: bool,

    /// 中英切换键（`[shortcut] switch_mode`）：由 Server 经协议下发给 DLL，由它认键。
    pub switch_mode: SwitchKeys,

    /// 双击 Shift 切换到的第三输入法。
    pub double_shift_input: ThirdInputMethod,

    /// 候选高亮由哪对方向键移动（`[shortcut] highlight_keys`）。
    pub highlight_keys: HighlightKeys,

    /// 标点切换组合键；空为禁用。
    pub toggle_punctuation: Option<KeyCombo>,

    /// 中文模式下不在组句时的标点转全角（`[general] full_width_punctuation`）；状态条可切。
    pub full_width: bool,

    /// 英文模式的那一份（`[general] english_full_width_punctuation`）。
    pub english_full_width: bool,

    /// 中文与日文模式的成对符号自动补全（`[general] pair_punctuation`）。
    pub pair_punctuation: bool,

    /// 英文模式的成对符号自动补全（`[general] english_pair_punctuation`）。
    pub english_pair_punctuation: bool,

    /// 单独关闭的成对符号左符号与自定义配对列表（`[general] pair_disabled` / `pair_custom`）。
    pub pair_disabled: Vec<char>,
    pub pair_custom: Vec<(String, String)>,

    /// 组句中可转全角的标点先把高亮候选上屏再补标点（`[general] punct_commits`）；
    /// 关掉恢复老行为：标点进英文直输段。缺省开。
    pub punct_commits: bool,

    /// 大千注音（`[general]` zhuyin）。
    pub zhuyin: bool,

    /// 按应用的设置（`[apps]`），按宿主 exe 名认。
    pub apps: AppsConfig,

    /// 上屏第一 / 第二个译词的修饰键（`[shortcut] translation` / `translation_second`）。
    pub translation_keys: (KeyModifiers, KeyModifiers),

    /// 「翻译选中文字」快捷键（`[shortcut] translate_selection`）。
    pub translate_selection: KeyCombo,

    /// 没在组句时打开符号面板翻译组的快捷键（`[shortcut] translate_panel`）。
    pub translate_panel: KeyCombo,

    /// 组句中按需调用 AI 的快捷键（`[shortcut] predict`）。
    pub predict: KeyCombo,

    /// 朗读当前高亮候选的快捷键（`[shortcut] pronounce`），空串表示关闭。
    pub pronounce: Option<KeyCombo>,

    /// 组句时上屏高亮候选与原样上屏字母的键（`[shortcut] commit_candidate` / `commit_raw`）。
    pub commit_keys: CommitKeys,

    /// 组句时直接上屏当前页第 2 / 第 3 个候选的符号键（`[shortcut] select_second` / `select_third`）。
    pub quick_select: QuickSelectKeys,

    /// 简繁切换快捷键；与选区翻译相同时不登记，保留翻译行为。
    pub toggle_traditional: Option<KeyCombo>,

    /// 组句中切换单字模式的快捷键（`[shortcut] single_chars`）；与别的组合键撞了时不用（见本文件的 `single_chars_key`）。
    pub single_chars: Option<KeyCombo>,

    /// 组句中按词跳的快捷键（`[shortcut] next_word`）；与别的组合键撞了时不用，同 `single_chars`。
    pub next_word: Option<KeyCombo>,

    /// 手动排序（Super Sequence）快捷键（前移 / 后移 / 恢复默认 / 置顶）。
    pub sequence_forward: Option<KeyCombo>,
    pub sequence_backward: Option<KeyCombo>,
    pub sequence_reset: Option<KeyCombo>,
    pub sequence_pin: Option<KeyCombo>,
    pub charset_filter: Option<KeyCombo>,
    pub switch_scheme: Option<KeyCombo>,
    pub toggle_status_bar: Option<KeyCombo>,
    pub shift_quick_select: bool,

    /// 组句中按 `Ctrl + 字母` 跳到对应首字母音节前（`[shortcut] syllable_jump`）。
    pub syllable_jump: bool,

    /// 以词定字的快捷键（`[shortcut] pick_char`）：取高亮候选的第一个字，带 Shift 取最后一个字。
    /// 缺省关；撞了组合键、或那个键是翻页键时不用。
    pub pick_char: Option<KeyCombo>,

    /// 以词定字内置键对（`[shortcut] pick_char_keys`）：前键取首字、后键取尾字。
    pub pick_char_pair: Option<(char, char)>,

    /// 悬浮状态条开关（`[status_bar] enabled`）。
    pub status_enabled: bool,

    /// 状态条记住的位置（`[status_bar] x` / `y`，内容左上角物理像素）。
    pub status_pos: Option<(i32, i32)>,

    /// 状态条大小（`[status_bar] size`，百分比，已收到 60–150）。
    pub status_size: u8,

    /// 拼音侧方案（`[general] scheme`）。
    pub scheme: Scheme,

    /// 繁体输出（`[general] traditional_variant`），给候选窗口主题显示简 / 繁。
    pub traditional: bool,

    /// 简繁快捷键从简体切回去的那一档（`[general] last_traditional`）。
    pub last_traditional: TraditionalVariant,

    /// 辅码触发键（`[general] aux_code_key`，缺省 `;`）；非法值退回缺省。
    pub aux_code_key: char,

    /// 造词引导键首字符（兼容 TSF 隐私放行检查，缺省 ``'`'``）。
    pub word_making_key: Option<char>,

    /// 造词引导前缀（`[general] word_making_key`，缺省 ``"``"``，支持 1–2 位 ASCII 标点，空串关闭）。
    pub word_making_prefix: Option<String>,

    /// 候选上是否显示辅码（`[general] aux_code_show`）。随帧下发给候选窗。
    pub aux_code_show: bool,

    /// 译词旁是否显示词性标注（`[general] translation_pos`）。随帧下发给候选窗。
    pub translation_pos: bool,

    /// 英文候选的 `reading` 是音标、用淡色画（`[general] show_english_pronunciation`）。随帧下发。
    pub show_english_pronunciation: bool,

    /// 长候选（4 字及以上）里与首选不一样的字用主题差异色标出（`[general] candidate_diff_highlight`）。
    pub candidate_diff_highlight: bool,

    /// 键位提示（`[general] key_hint`）。
    pub key_hint: KeyHintMode,

    /// 键位提示窗口的不透明度与键盘大小，百分比（`[general] key_hint_opacity` / `key_hint_size`，已夹到范围内）。
    pub key_hint_look: (u8, u8),

    /// 日志级别（`[general] log_level`）：`Debug` 时允许 TSF DLL 写排查日志，缺省 `Info` 不落盘。
    pub log_level: LogLevel,

    /// 显式造词快捷键（`[shortcut] commit_make_word`，缺省 `shift+space`）。
    pub commit_make_word: Option<KeyCombo>,

    /// 顶功 42顶 ↔ 3定 热切换快捷键（`[shortcut] toggle_ding_mode`，缺省 `ctrl+shift+d`）。
    pub toggle_ding_mode: Option<KeyCombo>,

    pub delete_user_code_word: Option<KeyCombo>,

    /// 连续输入临时单字优先间隔符（`[general] single_char_delimiter`，缺省 `;`）。
    pub single_char_delimiter: Option<char>,

    /// 候选来源标记与个人词排序（`[super_comment]`）。
    pub super_comment: SuperCommentConfig,

    /// 超级 Tips（`[super_tips]`）。
    pub super_tips: SuperTipsConfig,

    /// 本地模型最大上下文字符数（`[model] max_context_chars`）。
    pub model_max_context_chars: usize,

    /// 知意每页最多预测的上下文标点数（`[model] next_marks_per_page`）。
    pub next_marks_per_page: usize,

    /// 是否标记被本地模型重排置顶的候选（`[model] mark_reranked`）。
    pub mark_reranked: bool,

    /// 本地模型重排触发时机（`[model] trigger_mode`）。
    pub rescore_trigger_mode: String,

    /// 停顿触发延迟毫秒数（`[model] pause_delay_ms`）。
    pub rescore_pause_delay_ms: u64,

    /// 重排等待超时毫秒数（`[model] timeout_ms`）。
    pub rescore_timeout_ms: u64,

    /// L1 置信度短路门控阈值（`[model] confidence_gate`）。
    pub model_confidence_gate_bits: u64,
}

impl RouterConfig {
    /// 全局开关开着，且应用在 `[apps] english_candidates_on` 白名单里；没报应用名按不给。
    pub fn english_candidates_in(&self, app: Option<&str>) -> bool {
        self.english_candidates && self.apps.english_candidates_on(app)
    }

    /// 横排矩阵这套按键是否生效：开关开着（`[general] horizontal_grid`）而且排布是横排。
    pub fn grid_keys(&self) -> bool {
        self.horizontal_grid && self.layout == LayoutMode::Horizontal
    }

    /// 翻页键展开矩阵是否生效：开关开着（`[general] grid_page_keys`）而且排布是横排。
    pub fn page_keys_expand(&self) -> bool {
        self.grid_page_keys && self.layout == LayoutMode::Horizontal
    }

    /// 方向键分拼音行与候选两区（Core 的 `arrows::route`）：横排，而且高亮移动键选了 `←` / `→`。
    pub fn two_area_arrows(&self) -> bool {
        self.layout == LayoutMode::Horizontal && self.highlight_keys == HighlightKeys::LeftRight
    }

    /// 交给 UI 线程的画法。
    pub fn render_settings(&self) -> RenderSettings {
        RenderSettings {
            renderer: self.renderer,
            font: self.font.clone(),
            theme: self.theme.clone(),
            font_sizes: self.font_sizes,
            candidate_weight: self.candidate_weight,
            animations: self.animations,
            glass_backdrop: self.glass_backdrop,
            glass_opacity: self.glass_opacity,
            compact_panel: self.compact_panel,
            corner_radius: self.corner_radius,
            reverse_above: self.reverse_above,
            keep_annotation_line: self.keep_annotation_line,
            themes_stamp: self.themes_stamp,
        }
    }
}

impl From<&Config> for RouterConfig {
    fn from(config: &Config) -> Self {
        let conflicts = validate_key_bindings(config, None);
        for conflict in &conflicts {
            tracing::warn!(%conflict, "配置文件存在快捷键冲突，已自动忽略次要绑定");
        }
        let allowed = |binding: KeyBinding| !conflicts.iter().any(|c| c.secondary == binding);
        let mut super_tips = config.super_tips.clone();
        if !allowed(KeyBinding::SuperTipsToggle) {
            super_tips.toggle_shortcut = None;
        }
        Self {
            page_size: config.general.page_size(),
            cloud_slots: config.predict.slots,
            cloud_enabled: config.predict.prediction_allowed(),
            shift_letter_compose: config.general.shift_letter.compose(),
            numpad_digit: config.general.numpad_digit,
            layout: config.general.layout,
            horizontal_grid: config.general.horizontal_grid,
            grid_page_keys: config.general.grid_page_keys,
            appearance: config.general.appearance(),
            renderer: config.general.renderer,
            font: config.active_font().to_owned(),
            theme: config.general.theme_id().to_owned(),
            font_sizes: (
                config.general.candidate_font_size,
                config.general.annotation_font_size,
            ),
            candidate_weight: config.general.candidate_font_weight(),
            animations: config.general.animations,
            glass_backdrop: config.general.glass_backdrop,
            glass_opacity: config.general.glass_opacity(),
            compact_panel: config.general.compact_panel,
            corner_radius: (config.general.corner_radius > 0)
                .then_some(config.general.corner_radius.clamp(2, 32)),
            reverse_above: config.general.vertical_reverse_above,
            keep_annotation_line: !config.general.learning_language_off(),
            themes_stamp: 0,
            preedit: config.general.preedit,
            page_keys: config.general.page_keys(),
            extra_page_keys: config.shortcut.extra_page_keys,
            english_candidates: config.general.english_candidates,
            english_mode: config.general.english_mode,
            default_english: config.general.default_english,
            remember_mode_per_app: config.general.remember_mode_per_app,
            switch_mode: config.shortcut.switch_mode,
            double_shift_input: config.general.double_shift_input,
            highlight_keys: config.shortcut.highlight_keys,
            toggle_punctuation: config
                .shortcut
                .toggle_punctuation
                .filter(|_| allowed(KeyBinding::TogglePunctuation)),
            full_width: config.general.full_width_punctuation,
            english_full_width: config.general.english_full_width_punctuation,
            pair_punctuation: config.general.pair_punctuation,
            english_pair_punctuation: config.general.english_pair_punctuation,
            pair_disabled: config.general.parse_pair_rules().0,
            pair_custom: config.general.parse_pair_rules().1,
            punct_commits: config.general.punct_commits,
            zhuyin: config.general.is_zhuyin(),
            apps: config.apps.clone(),
            translation_keys: {
                let (first, second) = config.shortcut.translation_keys();
                (first.into(), second.into())
            },
            translate_selection: config.shortcut.translate_selection,
            translate_panel: config.shortcut.translate_panel,
            predict: config.shortcut.predict,
            pronounce: config
                .shortcut
                .pronounce
                .filter(|_| allowed(KeyBinding::Pronounce)),
            commit_keys: config.shortcut.commit_keys(),
            quick_select: config.shortcut.quick_select_keys(),
            toggle_traditional: config
                .shortcut
                .toggle_traditional
                .filter(|_| allowed(KeyBinding::ToggleTraditional)),
            single_chars: config
                .shortcut
                .single_chars
                .filter(|_| allowed(KeyBinding::SingleChars)),
            next_word: config
                .shortcut
                .next_word
                .filter(|_| allowed(KeyBinding::NextWord)),
            sequence_forward: config
                .shortcut
                .sequence_forward
                .filter(|_| allowed(KeyBinding::SequenceForward)),
            sequence_backward: config
                .shortcut
                .sequence_backward
                .filter(|_| allowed(KeyBinding::SequenceBackward)),
            sequence_reset: config
                .shortcut
                .sequence_reset
                .filter(|_| allowed(KeyBinding::SequenceReset)),
            sequence_pin: config
                .shortcut
                .sequence_pin
                .filter(|_| allowed(KeyBinding::SequencePin)),
            charset_filter: config
                .shortcut
                .charset_filter
                .filter(|_| allowed(KeyBinding::CharsetFilter)),
            switch_scheme: config
                .shortcut
                .switch_scheme
                .filter(|_| allowed(KeyBinding::SwitchScheme)),
            toggle_status_bar: config
                .shortcut
                .toggle_status_bar
                .filter(|_| allowed(KeyBinding::ToggleStatusBar)),
            shift_quick_select: config.shortcut.shift_quick_select,
            syllable_jump: config.shortcut.syllable_jump,
            pick_char: config
                .shortcut
                .pick_char
                .filter(|_| allowed(KeyBinding::PickChar)),
            pick_char_pair: config
                .shortcut
                .pick_char_pair()
                .filter(|_| allowed(KeyBinding::PickCharKeys)),
            status_enabled: config.status_bar.enabled,
            status_pos: config.status_bar.x.zip(config.status_bar.y),
            status_size: config.status_bar.size.clamp(60, 150),
            scheme: config.general.scheme(),
            traditional: config.general.traditional() != TraditionalVariant::Off,
            last_traditional: config.general.last_traditional(),
            aux_code_key: config.general.aux_code_key(),
            word_making_key: config
                .general
                .word_making_prefix()
                .filter(|_| allowed(KeyBinding::WordMakingKey))
                .and_then(|pfx| pfx.chars().next()),
            word_making_prefix: config
                .general
                .word_making_prefix()
                .filter(|_| allowed(KeyBinding::WordMakingKey)),
            aux_code_show: config.general.aux_code_show,
            translation_pos: config.general.translation_pos,
            show_english_pronunciation: config.general.show_english_pronunciation,
            candidate_diff_highlight: config.general.candidate_diff_highlight,
            key_hint: config.general.key_hint,
            key_hint_look: (
                config.general.key_hint_opacity.clamp(30, 100),
                config.general.key_hint_size.clamp(60, 150),
            ),
            log_level: config.general.log_level,
            commit_make_word: config
                .shortcut
                .commit_make_word
                .filter(|_| allowed(KeyBinding::CommitMakeWord)),
            toggle_ding_mode: config
                .shortcut
                .toggle_ding_mode
                .filter(|_| allowed(KeyBinding::ToggleDingMode)),
            delete_user_code_word: config.shortcut.delete_user_code_word.filter(|combo| {
                combo.valid_user_code_deletion() && allowed(KeyBinding::DeleteUserCodeWord)
            }),
            single_char_delimiter: config.general.single_char_delimiter_char(),
            super_comment: config.super_comment.clone(),
            super_tips,
            model_max_context_chars: config.model.max_context_chars,
            next_marks_per_page: config.model.next_marks_per_page,
            mark_reranked: config.model.mark_reranked,
            rescore_trigger_mode: config.model.normalized_trigger_mode().to_owned(),
            rescore_pause_delay_ms: config.model.pause_delay_ms,
            rescore_timeout_ms: config.model.timeout_ms,
            model_confidence_gate_bits: f64::from(config.model.confidence_gate.0).to_bits(),
        }
    }
}

impl Default for RouterConfig {
    fn default() -> Self {
        Self::from(&Config::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_guide_and_shift_space_default_to_distinct_bindings() {
        let config = Config::default();
        let router = RouterConfig::from(&config);
        assert_eq!(router.word_making_prefix.as_deref(), Some("``"));
        assert_eq!(router.word_making_key, Some('`'));
        assert_eq!(
            router.commit_make_word,
            Some(KeyCombo::COMMIT_MAKE_WORD_DEFAULT)
        );

        let mut conflict = config;
        conflict.general.word_making_key = conflict.general.symbol_guide_key.clone();
        assert_eq!(RouterConfig::from(&conflict).word_making_key, None);
        assert_eq!(RouterConfig::from(&conflict).word_making_prefix, None);
        conflict.shortcut.commit_candidate = yima_platform::CommitKey::Space { shift: true };
        assert_eq!(RouterConfig::from(&conflict).commit_make_word, None);
    }

    #[test]
    fn router_config_filters_conflicting_bindings_via_validate_key_bindings() {
        let mut config = Config::default();
        let clash: KeyCombo = "ctrl+alt+t".parse().unwrap(); // translate_selection default
        config.shortcut.switch_scheme = Some(clash);
        config.shortcut.commit_make_word = Some(clash);
        config.super_tips.toggle_shortcut = Some(config.shortcut.single_chars.unwrap());
        config.shortcut.pick_char_keys = yima_platform::PickCharKeys::Brackets;

        let router = RouterConfig::from(&config);
        assert_eq!(router.switch_scheme, None);
        assert_eq!(router.commit_make_word, None);
        assert_eq!(router.super_tips.toggle_shortcut, None);
        assert_eq!(router.pick_char_pair, None);
    }
}
