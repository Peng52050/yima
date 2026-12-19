//! 录快捷键：哪几项能录、按下的键能不能用（缺修饰键、跟别的撞了），以及各平台给人看的写法。

use bamboo_slip::{KeyCode, KeyPress};
use yima_platform::{
    CommitKey, Config, KeyBinding, KeyCombo, Modifiers, QuickSelectKeys, validate_key_bindings,
};

use crate::i18n::{tr, tr_args};
use crate::support::Feature;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shortcut {
    Translation,
    TranslationSecond,
    TranslateSelection,
    Predict,
    /// 组句时朗读当前高亮的候选（Windows 用系统语音）。
    Pronounce,
    /// 没在打字时打开符号面板的翻译组。
    TranslatePanel,
    /// 呼出剪贴板面板（全局快捷键）。
    Clipboard,
    /// 辅码触发键（单个符号，不带修饰键）。
    AuxCodeKey,
    /// 双拼直接辅码聚拢键（单个符号，不带修饰键）。
    AuxCodeGatherKey,
    /// 组句时上屏高亮候选的键（空格、回车或一个符号键，可加 Shift）。
    CommitCandidate,
    /// 组句时原样上屏敲的字母的键。
    CommitRaw,
    /// 组句时直接上屏当前页第 2 个候选的符号键。
    SelectSecond,
    /// 组句时直接上屏当前页第 3 个候选的符号键。
    SelectThird,
    /// 组句时切换单字模式（只在组句时拿走）。
    SingleChars,
    /// 组句时按词跳（只在组句时拿走）。
    NextWord,
    /// 组句时以词定字：按一下取高亮候选的第一个字，带 Shift 取最后一个字。
    PickChar,
    /// 手动排序（Super Sequence）：前移、后移、恢复默认、置顶。
    SequenceForward,
    SequenceBackward,
    SequenceReset,
    SequencePin,
    /// 字集过滤（大字集 / 小字集切换）。
    CharsetFilter,
    /// 一键轮切输入方案。
    SwitchScheme,
    ToggleStatusBar,
    /// 符号引导键（读取 `user/schemes/symbols.yaml`，默认 `/`）。
    SymbolGuideKey,
    /// 造词引导键（默认 ``"`"``，空串关闭）。
    WordMakingKey,
    /// 显式造词快捷键（默认 `shift+space`，空串禁用）。
    CommitMakeWord,
    /// 顶功 42顶 ↔ 3定 热切换快捷键（默认 `ctrl+shift+d`，空串禁用）。
    ToggleDingMode,
    DeleteUserCodeWord,
    /// 临时开关超级 Tips 快捷键（默认 `ctrl+t`，空串禁用）。
    SuperTipsToggle,
    TogglePunctuation,
    ToggleTraditional,
}

impl Shortcut {
    #[cfg(test)]
    pub const ALL: [Self; 30] = [
        Self::Translation,
        Self::TranslationSecond,
        Self::TranslateSelection,
        Self::Predict,
        Self::Pronounce,
        Self::TranslatePanel,
        Self::Clipboard,
        Self::AuxCodeKey,
        Self::AuxCodeGatherKey,
        Self::CommitCandidate,
        Self::CommitRaw,
        Self::SelectSecond,
        Self::SelectThird,
        Self::SingleChars,
        Self::NextWord,
        Self::PickChar,
        Self::SequenceForward,
        Self::SequenceBackward,
        Self::SequenceReset,
        Self::SequencePin,
        Self::CharsetFilter,
        Self::SwitchScheme,
        Self::ToggleStatusBar,
        Self::SymbolGuideKey,
        Self::WordMakingKey,
        Self::CommitMakeWord,
        Self::ToggleDingMode,
        Self::DeleteUserCodeWord,
        Self::SuperTipsToggle,
        Self::TogglePunctuation,
        Self::ToggleTraditional,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Translation => tr("shortcut.translation"),
            Self::TranslationSecond => tr("shortcut.translation_second"),
            Self::TranslateSelection => tr("shortcut.translate_selection"),
            Self::Predict => tr("shortcut.predict"),
            Self::Pronounce => tr("shortcut.pronounce"),
            Self::TranslatePanel => tr("shortcut.translate_panel"),
            Self::Clipboard => tr("shortcut.clipboard"),
            Self::AuxCodeKey => tr("shortcut.aux_code_key"),
            Self::AuxCodeGatherKey => tr("shortcut.aux_code_gather_key"),
            Self::CommitCandidate => tr("shortcut.commit_candidate"),
            Self::CommitRaw => tr("shortcut.commit_raw"),
            Self::SelectSecond => tr("shortcut.select_second"),
            Self::SelectThird => tr("shortcut.select_third"),
            Self::SingleChars => tr("shortcut.single_chars"),
            Self::NextWord => tr("shortcut.next_word"),
            Self::PickChar => tr("shortcut.pick_char"),
            Self::SequenceForward => tr("shortcut.sequence_forward"),
            Self::SequenceBackward => tr("shortcut.sequence_backward"),
            Self::SequenceReset => tr("shortcut.sequence_reset"),
            Self::SequencePin => tr("shortcut.sequence_pin"),
            Self::CharsetFilter => tr("shortcut.charset_filter"),
            Self::SwitchScheme => tr("shortcut.switch_scheme"),
            Self::ToggleStatusBar => "悬浮状态条显隐",
            Self::SymbolGuideKey => tr("shortcut.symbol_guide_key"),
            Self::WordMakingKey => tr("shortcut.word_making_key"),
            Self::CommitMakeWord => tr("shortcut.commit_make_word"),
            Self::ToggleDingMode => tr("shortcut.toggle_ding_mode"),
            Self::DeleteUserCodeWord => tr("user_code_edit.title"),
            Self::SuperTipsToggle => tr("shortcut.super_tips_toggle"),
            Self::TogglePunctuation => tr("shortcut.toggle_punctuation"),
            Self::ToggleTraditional => tr("shortcut.toggle_traditional"),
        }
    }

    /// 配置文件里的分节与键。
    pub fn config_key(self) -> (&'static str, &'static str) {
        match self {
            Self::Translation => ("shortcut", "translation"),
            Self::TranslationSecond => ("shortcut", "translation_second"),
            Self::TranslateSelection => ("shortcut", "translate_selection"),
            Self::Predict => ("shortcut", "predict"),
            Self::Pronounce => ("shortcut", "pronounce"),
            Self::TranslatePanel => ("shortcut", "translate_panel"),
            Self::Clipboard => ("shortcut", "clipboard"),
            Self::AuxCodeKey => ("general", "aux_code_key"),
            Self::AuxCodeGatherKey => ("general", "aux_code_gather_key"),
            Self::CommitCandidate => ("shortcut", "commit_candidate"),
            Self::CommitRaw => ("shortcut", "commit_raw"),
            Self::SelectSecond => ("shortcut", "select_second"),
            Self::SelectThird => ("shortcut", "select_third"),
            Self::SingleChars => ("shortcut", "single_chars"),
            Self::NextWord => ("shortcut", "next_word"),
            Self::PickChar => ("shortcut", "pick_char"),
            Self::SequenceForward => ("shortcut", "sequence_forward"),
            Self::SequenceBackward => ("shortcut", "sequence_backward"),
            Self::SequenceReset => ("shortcut", "sequence_reset"),
            Self::SequencePin => ("shortcut", "sequence_pin"),
            Self::CharsetFilter => ("shortcut", "charset_filter"),
            Self::SwitchScheme => ("shortcut", "switch_scheme"),
            Self::ToggleStatusBar => ("shortcut", "toggle_status_bar"),
            Self::SymbolGuideKey => ("general", "symbol_guide_key"),
            Self::WordMakingKey => ("general", "word_making_key"),
            Self::CommitMakeWord => ("shortcut", "commit_make_word"),
            Self::ToggleDingMode => ("shortcut", "toggle_ding_mode"),
            Self::DeleteUserCodeWord => ("shortcut", "delete_user_code_word"),
            Self::SuperTipsToggle => ("super_tips", "toggle_shortcut"),
            Self::TogglePunctuation => ("shortcut", "toggle_punctuation"),
            Self::ToggleTraditional => ("shortcut", "toggle_traditional"),
        }
    }

    /// 录制时的提示。
    pub fn prompt(self) -> &'static str {
        match self {
            Self::Translation | Self::TranslationSecond => tr("shortcut.prompt_digit"),
            Self::TranslateSelection
            | Self::Predict
            | Self::Pronounce
            | Self::TranslatePanel
            | Self::Clipboard
            | Self::SingleChars
            | Self::NextWord
            | Self::PickChar
            | Self::SequenceForward
            | Self::SequenceBackward
            | Self::SequenceReset
            | Self::SequencePin
            | Self::CharsetFilter
            | Self::SwitchScheme
            | Self::ToggleStatusBar
            | Self::CommitMakeWord
            | Self::ToggleDingMode
            | Self::DeleteUserCodeWord
            | Self::SuperTipsToggle
            | Self::TogglePunctuation
            | Self::ToggleTraditional => tr("shortcut.prompt_combo"),
            Self::AuxCodeKey
            | Self::AuxCodeGatherKey
            | Self::SelectSecond
            | Self::SelectThird
            | Self::SymbolGuideKey
            | Self::WordMakingKey => tr("shortcut.prompt_symbol"),
            Self::CommitCandidate | Self::CommitRaw => tr("shortcut.prompt_commit"),
        }
    }

    /// 现在的值，给人看的写法。
    pub fn current(self, config: &Config) -> String {
        let shortcut = &config.shortcut;
        let (first, second) = shortcut.translation_keys();
        match self {
            Self::Translation => digits(first),
            Self::TranslationSecond => digits(second),
            Self::TranslateSelection => combo_label(shortcut.translate_selection),
            Self::Predict => combo_label(shortcut.predict),
            Self::Pronounce => shortcut.pronounce.map_or_else(String::new, combo_label),
            Self::TranslatePanel => combo_label(shortcut.translate_panel),
            Self::Clipboard => combo_label(shortcut.clipboard),
            Self::AuxCodeKey => config.general.aux_code_key().to_string(),
            Self::AuxCodeGatherKey => config
                .general
                .aux_code_gather_key()
                .map_or_else(|| tr("shortcuts.unset").to_owned(), |c| c.to_string()),
            Self::CommitCandidate => shortcut.commit_candidate.label(),
            Self::CommitRaw => shortcut.commit_raw.label(),
            Self::SelectSecond => shortcut
                .select_second
                .unwrap_or(QuickSelectKeys::SECOND_DEFAULT)
                .to_string(),
            Self::SelectThird => shortcut
                .select_third
                .unwrap_or(QuickSelectKeys::THIRD_DEFAULT)
                .to_string(),
            Self::SingleChars => combo_label(
                shortcut
                    .single_chars
                    .unwrap_or(KeyCombo::SINGLE_CHARS_DEFAULT),
            ),
            Self::NextWord => {
                combo_label(shortcut.next_word.unwrap_or(KeyCombo::NEXT_WORD_DEFAULT))
            }
            // 以词定字缺省关着：没配就显示「未设置」（`shortcut.unset`）
            Self::PickChar => shortcut
                .pick_char
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::SequenceForward => shortcut
                .sequence_forward
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::SequenceBackward => shortcut
                .sequence_backward
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::SequenceReset => shortcut
                .sequence_reset
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::SequencePin => shortcut
                .sequence_pin
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::CharsetFilter => shortcut
                .charset_filter
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::SwitchScheme => shortcut
                .switch_scheme
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::ToggleStatusBar => shortcut
                .toggle_status_bar
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::SymbolGuideKey => config
                .general
                .symbol_guide_key()
                .map(|c| c.to_string())
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::WordMakingKey => config
                .general
                .word_making_prefix()
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::CommitMakeWord => shortcut
                .commit_make_word
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::ToggleDingMode => shortcut
                .toggle_ding_mode
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::DeleteUserCodeWord => shortcut
                .delete_user_code_word
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::SuperTipsToggle => config
                .super_tips
                .toggle_shortcut
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::TogglePunctuation => shortcut
                .toggle_punctuation
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
            Self::ToggleTraditional => shortcut
                .toggle_traditional
                .map(combo_label)
                .unwrap_or_else(|| tr("shortcuts.unset").to_owned()),
        }
    }

    /// 录下的全局快捷键被别的程序占着。与现在的相同时不算：多半是剪贴板自己占着。
    pub fn taken(self, value: &str, config: &Config) -> bool {
        #[cfg(windows)]
        if self == Self::Clipboard
            && let Ok(combo) = value.parse::<KeyCombo>()
            && combo != config.shortcut.clipboard
        {
            return !crate::system::hotkey::combo_available(combo);
        }
        #[cfg(not(windows))]
        let _ = (value, config);
        false
    }

    /// 组合键那几项现在的值；不用组合键的项取不到。发音可以关掉，所以这里也是 `Option`。
    #[cfg_attr(not(test), allow(dead_code))]
    fn combo(self, config: &Config) -> Option<KeyCombo> {
        match self {
            Self::TranslateSelection => Some(config.shortcut.translate_selection),
            Self::Predict => Some(config.shortcut.predict),
            Self::Pronounce => config.shortcut.pronounce,
            Self::TranslatePanel => Some(config.shortcut.translate_panel),
            Self::Clipboard => Some(config.shortcut.clipboard),
            Self::SingleChars => config.shortcut.single_chars,
            Self::NextWord => config.shortcut.next_word,
            Self::PickChar => config.shortcut.pick_char,
            Self::SequenceForward => config.shortcut.sequence_forward,
            Self::SequenceBackward => config.shortcut.sequence_backward,
            Self::SequenceReset => config.shortcut.sequence_reset,
            Self::SequencePin => config.shortcut.sequence_pin,
            Self::CharsetFilter => config.shortcut.charset_filter,
            Self::SwitchScheme => config.shortcut.switch_scheme,
            Self::ToggleStatusBar => config.shortcut.toggle_status_bar,
            Self::CommitMakeWord => config.shortcut.commit_make_word,
            Self::ToggleDingMode => config.shortcut.toggle_ding_mode,
            Self::DeleteUserCodeWord => config.shortcut.delete_user_code_word,
            Self::SuperTipsToggle => config.super_tips.toggle_shortcut,
            Self::TogglePunctuation => config.shortcut.toggle_punctuation,
            Self::ToggleTraditional => config.shortcut.toggle_traditional,
            _ => None,
        }
    }

    /// 是否支持在 UI 中一键清除为空串禁用。
    pub fn is_optional(self, config: &Config) -> bool {
        match self {
            Self::Pronounce => config.shortcut.pronounce.is_some(),
            Self::PickChar => config.shortcut.pick_char.is_some(),
            Self::SingleChars => config.shortcut.single_chars.is_some(),
            Self::NextWord => config.shortcut.next_word.is_some(),
            Self::SequenceForward => config.shortcut.sequence_forward.is_some(),
            Self::SequenceBackward => config.shortcut.sequence_backward.is_some(),
            Self::SequenceReset => config.shortcut.sequence_reset.is_some(),
            Self::SequencePin => config.shortcut.sequence_pin.is_some(),
            Self::CharsetFilter => config.shortcut.charset_filter.is_some(),
            Self::SwitchScheme => config.shortcut.switch_scheme.is_some(),
            Self::ToggleStatusBar => config.shortcut.toggle_status_bar.is_some(),
            Self::AuxCodeGatherKey => config.general.aux_code_gather_key().is_some(),
            Self::SymbolGuideKey => config.general.symbol_guide_key().is_some(),
            Self::WordMakingKey => config.general.word_making_prefix().is_some(),
            Self::CommitMakeWord => config.shortcut.commit_make_word.is_some(),
            Self::ToggleDingMode => config.shortcut.toggle_ding_mode.is_some(),
            Self::DeleteUserCodeWord => config.shortcut.delete_user_code_word.is_some(),
            Self::SuperTipsToggle => config.super_tips.toggle_shortcut.is_some(),
            Self::TogglePunctuation => config.shortcut.toggle_punctuation.is_some(),
            Self::ToggleTraditional => config.shortcut.toggle_traditional.is_some(),
            _ => false,
        }
    }

    fn binding(self) -> KeyBinding {
        match self {
            Self::Translation => KeyBinding::Translation,
            Self::TranslationSecond => KeyBinding::TranslationSecond,
            Self::TranslateSelection => KeyBinding::TranslateSelection,
            Self::Predict => KeyBinding::Predict,
            Self::Pronounce => KeyBinding::Pronounce,
            Self::TranslatePanel => KeyBinding::TranslatePanel,
            Self::Clipboard => KeyBinding::Clipboard,
            Self::AuxCodeKey => KeyBinding::AuxCodeKey,
            Self::AuxCodeGatherKey => KeyBinding::AuxCodeGatherKey,
            Self::CommitCandidate => KeyBinding::CommitCandidate,
            Self::CommitRaw => KeyBinding::CommitRaw,
            Self::SelectSecond => KeyBinding::SelectSecond,
            Self::SelectThird => KeyBinding::SelectThird,
            Self::SingleChars => KeyBinding::SingleChars,
            Self::NextWord => KeyBinding::NextWord,
            Self::PickChar => KeyBinding::PickChar,
            Self::SequenceForward => KeyBinding::SequenceForward,
            Self::SequenceBackward => KeyBinding::SequenceBackward,
            Self::SequenceReset => KeyBinding::SequenceReset,
            Self::SequencePin => KeyBinding::SequencePin,
            Self::CharsetFilter => KeyBinding::CharsetFilter,
            Self::SwitchScheme => KeyBinding::SwitchScheme,
            Self::ToggleStatusBar => KeyBinding::ToggleStatusBar,
            Self::SymbolGuideKey => KeyBinding::SymbolGuideKey,
            Self::WordMakingKey => KeyBinding::WordMakingKey,
            Self::CommitMakeWord => KeyBinding::CommitMakeWord,
            Self::ToggleDingMode => KeyBinding::ToggleDingMode,
            Self::DeleteUserCodeWord => KeyBinding::DeleteUserCodeWord,
            Self::SuperTipsToggle => KeyBinding::SuperTipsToggle,
            Self::TogglePunctuation => KeyBinding::TogglePunctuation,
            Self::ToggleTraditional => KeyBinding::ToggleTraditional,
        }
    }

    pub(crate) fn check_conflicts(self, candidate: &Config) -> Result<(), String> {
        let target = self.binding();
        for conflict in validate_key_bindings(candidate, None) {
            let other = if conflict.primary == target {
                conflict.secondary
            } else if conflict.secondary == target {
                conflict.primary
            } else {
                continue;
            };
            return Err(match other {
                KeyBinding::PageKeys | KeyBinding::ExtraPageKeys => {
                    tr_args("shortcut.is_page_key", &[("key", &conflict.key_label)])
                }
                KeyBinding::AuxCodeKey | KeyBinding::AuxCodeGatherKey => {
                    tr_args("shortcut.is_aux_key", &[("key", &conflict.key_label)])
                }
                _ => tr_args("shortcut.clash", &[("other", &binding_title(other))]),
            });
        }
        Ok(())
    }

    /// 按下的键能用就给出要写进配置的值，不能用给出原因（录制接着等）。
    pub fn accept(self, press: &KeyPress, config: &Config) -> Result<String, String> {
        let modifiers = modifiers(press);
        match self {
            Self::SymbolGuideKey | Self::WordMakingKey => {
                let key = match &press.key {
                    KeyCode::Character(text) if modifiers.is_empty() => single(text),
                    _ => None,
                }
                .filter(|c| c.is_ascii_punctuation())
                .ok_or(tr("shortcut.need_symbol"))?;
                let mut candidate = config.clone();
                if self == Self::SymbolGuideKey {
                    candidate.general.symbol_guide_key = key.to_string();
                } else {
                    candidate.general.word_making_key = key.to_string();
                }
                self.check_conflicts(&candidate)?;
                if self == Self::SymbolGuideKey
                    && key == ';'
                    && crate::system::paths::user_dir().is_some_and(|dir| {
                        yima_core::symbol_shortcut_conflicts(
                            &dir.join("schemes"),
                            Some(key),
                            candidate.general.word_making_key(),
                        )
                        .1
                    })
                {
                    return Err(tr("input.symbol_semicolon_conflict").to_owned());
                }
                Ok(key.to_string())
            }
            Self::AuxCodeKey | Self::AuxCodeGatherKey => {
                let key = match &press.key {
                    KeyCode::Character(text) if modifiers.is_empty() => single(text),
                    _ => None,
                }
                .ok_or(tr("shortcut.need_symbol"))?;
                if !yima_core::is_valid_aux_code_key(key, config.general.page_keys()) {
                    return Err(tr_args("shortcut.bad_trigger", &[("key", &key)]));
                }
                let mut candidate = config.clone();
                candidate.aux_code.enabled = true;
                if self == Self::AuxCodeKey {
                    candidate.general.aux_code_key = key.to_string();
                } else {
                    candidate.general.aux_code_mode = "direct".to_owned();
                    candidate.general.aux_code_gather_key = key.to_string();
                }
                self.check_conflicts(&candidate)?;
                Ok(key.to_string())
            }
            Self::SelectSecond | Self::SelectThird => {
                if modifiers.control || modifiers.option || modifiers.command {
                    return Err(tr("shortcut.need_symbol").to_owned());
                }
                let key = match &press.key {
                    KeyCode::Character(text) => {
                        single(text).filter(|symbol| QuickSelectKeys::is_valid_key(*symbol))
                    }
                    _ => None,
                }
                .ok_or(tr("shortcut.need_symbol"))?;
                let mut candidate = config.clone();
                if self == Self::SelectSecond {
                    candidate.shortcut.select_second = Some(key);
                } else {
                    candidate.shortcut.select_third = Some(key);
                }
                self.check_conflicts(&candidate)?;
                Ok(key.to_string())
            }
            Self::CommitCandidate | Self::CommitRaw => {
                if modifiers.control || modifiers.option || modifiers.command {
                    return Err(tr("shortcut.shift_only").to_owned());
                }
                let key = match &press.key {
                    KeyCode::Space => CommitKey::Space {
                        shift: modifiers.shift,
                    },
                    KeyCode::Enter => CommitKey::Enter {
                        shift: modifiers.shift,
                    },
                    KeyCode::Character(text) => single(text)
                        .and_then(|symbol| symbol.to_string().parse().ok())
                        .ok_or(tr("shortcut.letters_reserved"))?,
                    _ => return Err(tr("shortcut.need_commit_key").to_owned()),
                };
                let mut candidate = config.clone();
                candidate.aux_code.enabled = true;
                if self == Self::CommitCandidate {
                    candidate.shortcut.commit_candidate = key;
                } else {
                    candidate.shortcut.commit_raw = key;
                }
                self.check_conflicts(&candidate)?;
                Ok(key.key_string())
            }
            Self::Clipboard => {
                let key = match &press.key {
                    KeyCode::Character(text) => {
                        single(text).filter(|key| key.is_ascii_alphanumeric() || *key == '.')
                    }
                    _ => None,
                }
                .ok_or(tr("shortcut.need_combo"))?;
                // 全局生效：只按一个修饰键的组合（Ctrl + V 这类）一占，所有程序里都用不了了
                let held = [
                    modifiers.control,
                    modifiers.shift,
                    modifiers.option,
                    modifiers.command,
                ];
                if held.iter().filter(|on| **on).count() < 2 {
                    return Err(tr("shortcut.need_two_modifiers").to_owned());
                }
                let combo = KeyCombo {
                    modifiers,
                    key: key.to_ascii_lowercase(),
                };
                let mut candidate = config.clone();
                candidate.shortcut.clipboard = combo;
                self.check_conflicts(&candidate)?;
                Ok(combo.key_string())
            }
            Self::SingleChars
            | Self::NextWord
            | Self::PickChar
            | Self::SequenceForward
            | Self::SequenceBackward
            | Self::SequenceReset
            | Self::SequencePin
            | Self::CharsetFilter
            | Self::SwitchScheme
            | Self::ToggleStatusBar
            | Self::CommitMakeWord
            | Self::ToggleDingMode
            | Self::DeleteUserCodeWord
            | Self::SuperTipsToggle
            | Self::TogglePunctuation
            | Self::ToggleTraditional => {
                let key = match &press.key {
                    KeyCode::Space => Some(' '),
                    KeyCode::Character(text) => single(text).filter(|key| KeyCombo::is_supported_key(*key)),
                    _ => None,
                }
                .ok_or(tr("shortcut.need_combo"))?;
                if modifiers.is_empty() {
                    return Err(tr("shortcut.need_modifier").to_owned());
                }
                if matches!(
                    self,
                    Self::SwitchScheme | Self::ToggleStatusBar | Self::ToggleDingMode
                )
                    && !(modifiers.control || modifiers.option || modifiers.command)
                {
                    return Err(tr("shortcut.need_command_modifier").to_owned());
                }
                let combo = KeyCombo {
                    modifiers,
                    key: key.to_ascii_lowercase(),
                };
                let mut candidate = config.clone();
                match self {
                    Self::SingleChars => candidate.shortcut.single_chars = Some(combo),
                    Self::NextWord => candidate.shortcut.next_word = Some(combo),
                    Self::PickChar => candidate.shortcut.pick_char = Some(combo),
                    Self::SequenceForward => candidate.shortcut.sequence_forward = Some(combo),
                    Self::SequenceBackward => candidate.shortcut.sequence_backward = Some(combo),
                    Self::SequenceReset => candidate.shortcut.sequence_reset = Some(combo),
                    Self::SequencePin => candidate.shortcut.sequence_pin = Some(combo),
                    Self::CharsetFilter => candidate.shortcut.charset_filter = Some(combo),
                    Self::SwitchScheme => candidate.shortcut.switch_scheme = Some(combo),
                    Self::ToggleStatusBar => candidate.shortcut.toggle_status_bar = Some(combo),
                    Self::CommitMakeWord => candidate.shortcut.commit_make_word = Some(combo),
                    Self::ToggleDingMode => candidate.shortcut.toggle_ding_mode = Some(combo),
                    Self::DeleteUserCodeWord => {
                        if !combo.valid_user_code_deletion() {
                            return Err(tr("user_code_edit.need_combo").to_owned());
                        }
                        candidate.shortcut.delete_user_code_word = Some(combo);
                    }
                    Self::SuperTipsToggle => candidate.super_tips.toggle_shortcut = Some(combo),
                    Self::TogglePunctuation => candidate.shortcut.toggle_punctuation = Some(combo),
                    Self::ToggleTraditional => candidate.shortcut.toggle_traditional = Some(combo),
                    _ => {}
                }
                self.check_conflicts(&candidate)?;
                Ok(combo.key_string())
            }
            Self::TranslateSelection | Self::Predict | Self::Pronounce | Self::TranslatePanel => {
                let key = match &press.key {
                    KeyCode::Character(text) => single(text).filter(|key| {
                        key.is_ascii_alphanumeric() || (self == Self::Predict && *key == '.')
                    }),
                    _ => None,
                }
                .ok_or(tr("shortcut.need_combo"))?;
                if modifiers.is_empty() {
                    return Err(tr("shortcut.need_modifier").to_owned());
                }
                let combo = KeyCombo {
                    modifiers,
                    key: key.to_ascii_lowercase(),
                };
                let mut candidate = config.clone();
                match self {
                    Self::TranslateSelection => candidate.shortcut.translate_selection = combo,
                    Self::Predict => candidate.shortcut.predict = combo,
                    Self::Pronounce => candidate.shortcut.pronounce = Some(combo),
                    Self::TranslatePanel => candidate.shortcut.translate_panel = combo,
                    _ => {}
                }
                if Feature::Clipboard.here() && config.shortcut.clipboard == combo {
                    let other = Self::Clipboard.title();
                    return Err(tr_args("shortcut.clash", &[("other", &other)]));
                }
                self.check_conflicts(&candidate)?;
                Ok(combo.key_string())
            }
            Self::Translation | Self::TranslationSecond => {
                if modifiers.is_empty() {
                    return Err(tr("shortcut.hold_modifier").to_owned());
                }
                let (first, second) = config.shortcut.translation_keys();
                let mut candidate = config.clone();
                if self == Self::Translation {
                    candidate.shortcut.translation = modifiers;
                    candidate.shortcut.translation_second = second;
                } else {
                    candidate.shortcut.translation = first;
                    candidate.shortcut.translation_second = modifiers;
                }
                self.check_conflicts(&candidate)?;
                Ok(modifiers.key())
            }
        }
    }
}

fn binding_title(binding: KeyBinding) -> &'static str {
    match binding {
        KeyBinding::Translation => Shortcut::Translation.title(),
        KeyBinding::TranslationSecond => Shortcut::TranslationSecond.title(),
        KeyBinding::TranslateSelection => Shortcut::TranslateSelection.title(),
        KeyBinding::Predict => Shortcut::Predict.title(),
        KeyBinding::Pronounce => Shortcut::Pronounce.title(),
        KeyBinding::TranslatePanel => Shortcut::TranslatePanel.title(),
        KeyBinding::Clipboard => Shortcut::Clipboard.title(),
        KeyBinding::AuxCodeKey => Shortcut::AuxCodeKey.title(),
        KeyBinding::AuxCodeGatherKey => Shortcut::AuxCodeGatherKey.title(),
        KeyBinding::CommitCandidate => Shortcut::CommitCandidate.title(),
        KeyBinding::CommitRaw => Shortcut::CommitRaw.title(),
        KeyBinding::SelectSecond => Shortcut::SelectSecond.title(),
        KeyBinding::SelectThird => Shortcut::SelectThird.title(),
        KeyBinding::SingleChars => Shortcut::SingleChars.title(),
        KeyBinding::NextWord => Shortcut::NextWord.title(),
        KeyBinding::PickChar => Shortcut::PickChar.title(),
        KeyBinding::SequenceForward => Shortcut::SequenceForward.title(),
        KeyBinding::SequenceBackward => Shortcut::SequenceBackward.title(),
        KeyBinding::SequenceReset => Shortcut::SequenceReset.title(),
        KeyBinding::SequencePin => Shortcut::SequencePin.title(),
        KeyBinding::CharsetFilter => Shortcut::CharsetFilter.title(),
        KeyBinding::SwitchScheme => Shortcut::SwitchScheme.title(),
        KeyBinding::ToggleStatusBar => Shortcut::ToggleStatusBar.title(),
        KeyBinding::SymbolGuideKey => Shortcut::SymbolGuideKey.title(),
        KeyBinding::WordMakingKey => Shortcut::WordMakingKey.title(),
        KeyBinding::CommitMakeWord => Shortcut::CommitMakeWord.title(),
        KeyBinding::ToggleDingMode => Shortcut::ToggleDingMode.title(),
        KeyBinding::DeleteUserCodeWord => Shortcut::DeleteUserCodeWord.title(),
        KeyBinding::SuperTipsToggle => Shortcut::SuperTipsToggle.title(),
        KeyBinding::SwitchModeCtrlAltSpace => tr("shortcut.switch_mode_combo"),
        KeyBinding::PageKeys => tr("shortcuts.page_keys"),
        KeyBinding::ExtraPageKeys => tr("shortcuts.extra_page_keys"),
        KeyBinding::SingleCharDelimiter => tr("shortcut.single_char_delimiter"),
        KeyBinding::PickCharKeys => tr("shortcuts.pick_char_keys"),
        KeyBinding::SuperTipsCommitKey => tr("candidates.super_tips_commit_key"),
        KeyBinding::QuestionMark => tr("shortcuts.question_lookup"),
        KeyBinding::ModeExpression => tr("shortcut.mode_expression"),
        KeyBinding::ModeQuestion => tr("shortcut.mode_question"),
        KeyBinding::ToggleTraditional => Shortcut::ToggleTraditional.title(),
        KeyBinding::TogglePunctuation => Shortcut::TogglePunctuation.title(),
    }
}

fn single(text: &str) -> Option<char> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

/// 按键上按住的修饰键，换成配置的写法（Windows 上 command 记的是 Win 键）。
fn modifiers(press: &KeyPress) -> Modifiers {
    Modifiers {
        option: press.modifiers.alt,
        shift: press.modifiers.shift,
        control: press.modifiers.control,
        command: press.modifiers.logo,
    }
}

/// 修饰键的写法：macOS 用符号 ⌃⇧⌥⌘，其他平台写键名。
fn modifiers_label(modifiers: Modifiers) -> String {
    if cfg!(target_os = "macos") {
        return modifiers.label();
    }
    let mut names = Vec::new();
    if modifiers.control {
        names.push("Ctrl");
    }
    if modifiers.shift {
        names.push("Shift");
    }
    if modifiers.option {
        names.push("Alt");
    }
    if modifiers.command {
        names.push("Win");
    }
    names.join(" + ")
}

/// 修饰键配候选序号。
fn digits(modifiers: Modifiers) -> String {
    tr_args(
        "shortcut.digits",
        &[("modifiers", &modifiers_label(modifiers))],
    )
}

fn combo_label(combo: KeyCombo) -> String {
    let key = if combo.key == ' ' {
        "Space".to_owned()
    } else {
        combo.key.to_ascii_uppercase().to_string()
    };
    if cfg!(target_os = "macos") {
        format!("{}{key}", modifiers_label(combo.modifiers))
    } else {
        format!("{} + {key}", modifiers_label(combo.modifiers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bamboo_slip::Modifiers as Held;

    fn press(key: &str, held: Held) -> KeyPress {
        KeyPress::new(KeyCode::Character(key.to_owned()), held)
    }

    fn alt() -> Held {
        Held {
            alt: true,
            ..Held::default()
        }
    }

    #[test]
    fn modifier_sets_must_be_held_and_distinct() {
        let config = Config::default();
        let (first, _) = config.shortcut.translation_keys();
        assert!(
            Shortcut::Translation
                .accept(&press("1", Held::default()), &config)
                .is_err()
        );
        // 第二组译词键不能跟第一组一样
        let same = Held {
            alt: first.option,
            shift: first.shift,
            control: first.control,
            logo: first.command,
            ..Held::default()
        };
        bamboo_slip_i18n::pin_locale("zh-Hans");
        let clash = Shortcut::TranslationSecond.accept(&press("1", same), &config);
        assert_eq!(clash, Err("跟「上屏第一个译词」重复了".to_owned()));
        // 自己跟自己不算撞
        assert_eq!(
            Shortcut::Translation.accept(&press("1", same), &config),
            Ok(first.key())
        );
    }

    #[test]
    fn translate_selection_needs_a_letter_and_aux_key_a_symbol() {
        let config = Config::default();
        assert_eq!(
            Shortcut::TranslateSelection.accept(&press("T", alt()), &config),
            Ok("option+t".to_owned())
        );
        assert!(
            Shortcut::TranslateSelection
                .accept(&press("t", Held::default()), &config)
                .is_err()
        );
        assert_eq!(
            Shortcut::AuxCodeKey.accept(&press("/", Held::default()), &config),
            Ok("/".to_owned())
        );
        assert!(
            Shortcut::AuxCodeKey
                .accept(&press("a", Held::default()), &config)
                .is_err()
        );
        assert!(
            Shortcut::AuxCodeKey
                .accept(&press("[", Held::default()), &config)
                .is_err()
        );
        assert!(
            Shortcut::AuxCodeKey
                .accept(&press(";", alt()), &config)
                .is_err()
        );
    }

    #[test]
    fn commit_keys_take_space_enter_or_symbols_and_must_not_clash() {
        bamboo_slip_i18n::pin_locale("zh-Hans");
        let config = Config::default();
        let shift = Held {
            shift: true,
            ..Held::default()
        };
        let enter = |held| KeyPress::new(KeyCode::Enter, held);
        assert_eq!(
            Shortcut::CommitRaw.accept(&enter(shift), &config),
            Ok("shift+enter".to_owned())
        );
        // 回车已经是「上屏敲的字母」，先得把它挪走
        assert_eq!(
            Shortcut::CommitCandidate.accept(&enter(Held::default()), &config),
            Err("跟「上屏敲的字母」重复了".to_owned())
        );
        assert_eq!(
            Shortcut::CommitCandidate.accept(&press(";", Held::default()), &config),
            Err("「;」已经是辅码触发键".to_owned())
        );
        assert_eq!(
            Shortcut::CommitCandidate.accept(&press("/", Held::default()), &config),
            Ok("/".to_owned())
        );
        for bad in [
            press("a", Held::default()),
            press("1", Held::default()),
            press("[", Held::default()),
            KeyPress::new(KeyCode::Tab, Held::default()),
            KeyPress::new(KeyCode::Space, alt()),
        ] {
            assert!(
                Shortcut::CommitCandidate.accept(&bad, &config).is_err(),
                "{bad:?}"
            );
        }
        let mut moved = Config::default();
        moved.shortcut.commit_candidate = CommitKey::Symbol('/');
        assert!(
            Shortcut::AuxCodeKey
                .accept(&press("/", Held::default()), &moved)
                .is_err()
        );
    }

    #[test]
    fn pronounce_recorder_takes_modified_letters() {
        let config = Config::default();
        let ctrl_alt = Held {
            control: true,
            alt: true,
            ..Held::default()
        };
        assert_eq!(
            Shortcut::Pronounce.accept(&press("p", ctrl_alt), &config),
            Ok("control+option+p".to_owned())
        );
        // 缺省预测键是 Ctrl+Alt+J，不能重
        assert!(
            Shortcut::Pronounce
                .accept(&press("j", ctrl_alt), &config)
                .is_err()
        );
    }

    #[test]
    fn clipboard_hotkey_needs_two_modifiers_and_must_not_clash() {
        bamboo_slip_i18n::pin_locale("zh-Hans");
        let config = Config::default();
        let ctrl_alt = Held {
            control: true,
            alt: true,
            ..Held::default()
        };
        assert_eq!(
            Shortcut::Clipboard.accept(&press("K", ctrl_alt), &config),
            Ok("control+option+k".to_owned())
        );
        for held in [
            Held::default(),
            Held {
                control: true,
                ..Held::default()
            },
            Held {
                shift: true,
                ..Held::default()
            },
        ] {
            assert!(
                Shortcut::Clipboard
                    .accept(&press("v", held), &config)
                    .is_err()
            );
        }
        assert_eq!(
            Shortcut::Clipboard.accept(&press("j", ctrl_alt), &config),
            Err(format!("跟「{}」重复了", Shortcut::Predict.title()))
        );
    }

    #[test]
    fn prediction_recorder_accepts_modified_letters_and_period() {
        let config = Config::default();
        assert_eq!(Shortcut::Predict.config_key(), ("shortcut", "predict"));
        assert_eq!(
            Shortcut::Predict.accept(&press("J", alt()), &config),
            Ok("option+j".to_owned())
        );
        assert_eq!(
            Shortcut::Predict.accept(&press(".", alt()), &config),
            Ok("option+.".to_owned())
        );
        assert!(
            Shortcut::Predict
                .accept(&press("j", Held::default()), &config)
                .is_err()
        );
    }

    #[test]
    fn quick_select_recorders_accept_symbols_and_check_conflicts() {
        bamboo_slip_i18n::pin_locale("zh-Hans");
        let mut config = Config::default();
        // 缺省分号被单字优先占用；清空该绑定后才允许录成次选键。
        assert!(
            Shortcut::SelectSecond
                .accept(&press(";", Held::default()), &config)
                .is_err()
        );
        config.general.single_char_delimiter.clear();
        // 辅码关着时 `;` 可录成选第 2 候选，`'` 可录成选第 3 候选。
        assert_eq!(
            Shortcut::SelectSecond.accept(&press(";", Held::default()), &config),
            Ok(";".to_owned())
        );
        assert_eq!(
            Shortcut::SelectThird.accept(&press("'", Held::default()), &config),
            Ok("'".to_owned())
        );
        // 辅码开着时不能与激活的辅码键撞
        config.aux_code.enabled = true;
        assert!(
            Shortcut::SelectSecond
                .accept(&press(";", Held::default()), &config)
                .is_err()
        );
        assert_eq!(
            Shortcut::SelectSecond.accept(&press(",", Held::default()), &config),
            Ok(",".to_owned())
        );
        // 不能与彼此、翻页键、字母数字或带 Ctrl 组合撞
        config.aux_code.enabled = false;
        config.shortcut.select_second = Some(';');
        assert!(
            Shortcut::SelectThird
                .accept(&press(";", Held::default()), &config)
                .is_err()
        );
        for bad in [
            press("a", Held::default()),
            press("2", Held::default()),
            press("[", Held::default()),
            press(";", alt()),
        ] {
            assert!(
                Shortcut::SelectSecond.accept(&bad, &config).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn commit_make_word_and_super_tips_toggle_are_recorded_optional_and_conflict_checked() {
        bamboo_slip_i18n::pin_locale("zh-Hans");
        let config = Config::default();
        assert_eq!(
            Shortcut::CommitMakeWord.config_key(),
            ("shortcut", "commit_make_word")
        );
        assert_eq!(
            Shortcut::SuperTipsToggle.config_key(),
            ("super_tips", "toggle_shortcut")
        );
        assert!(Shortcut::CommitMakeWord.is_optional(&config));
        assert!(Shortcut::SuperTipsToggle.is_optional(&config));
        assert_eq!(
            Shortcut::CommitMakeWord.combo(&config),
            Some(KeyCombo::COMMIT_MAKE_WORD_DEFAULT)
        );
        assert_eq!(
            Shortcut::SuperTipsToggle.combo(&config),
            Some(KeyCombo::TOGGLE_TIPS_DEFAULT)
        );
        // Shift + Space can be recorded for CommitMakeWord
        let shift = Held {
            shift: true,
            ..Held::default()
        };
        assert_eq!(
            Shortcut::CommitMakeWord.accept(&KeyPress::new(KeyCode::Space, shift), &config),
            Ok("shift+space".to_owned())
        );
        // SuperTipsToggle rejects colliding with single_chars (ctrl+d)
        let ctrl = Held {
            control: true,
            ..Held::default()
        };
        assert!(
            Shortcut::SuperTipsToggle
                .accept(&press("d", ctrl), &config)
                .is_err()
        );
        // WordMakingKey rejects colliding with symbol_guide_key ('/')
        assert!(
            Shortcut::WordMakingKey
                .accept(&press("/", Held::default()), &config)
                .is_err()
        );
        // SwitchScheme and ToggleDingMode reject Shift-only bindings (require Ctrl/Alt/Win)
        assert!(Shortcut::SwitchScheme.accept(&press("h", shift), &config).is_err());
        assert!(Shortcut::ToggleDingMode.accept(&press("d", shift), &config).is_err());
    }
}
