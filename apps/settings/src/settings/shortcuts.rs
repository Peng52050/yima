//! 快捷键页的「恢复默认」。

use yima_platform::{GeneralConfig, KeyCombo, PAGE_KEY_OPTIONS, ShortcutConfig, SuperTipsConfig};

use super::Settings;
use crate::message::FieldId;
use crate::support::Feature;

impl Settings {
    /// 快捷键页的各项（含翻页键、模式键）写回缺省；辅码触发键在「输入」页，不动。
    pub(super) fn reset_shortcuts(&mut self) {
        let defaults = ShortcutConfig::default();
        self.write("general", "page_keys", PAGE_KEY_OPTIONS[0]);
        self.write(
            "shortcut",
            "expression",
            defaults.mode.expression.to_string(),
        );
        self.write("shortcut", "question", defaults.mode.question.to_string());
        self.write("shortcut", "question_mark", defaults.mode.question_mark);
        self.write("shortcut", "translation", defaults.translation.key());
        if Feature::EnterTranslation.here() {
            self.write("shortcut", "enter_translation", defaults.enter_translation);
        }
        self.write(
            "shortcut",
            "translation_second",
            defaults.translation_second.key(),
        );
        self.write(
            "shortcut",
            "translate_selection",
            defaults.translate_selection.key_string(),
        );
        if Feature::CloudRequestControls.here() {
            self.write("shortcut", "predict", defaults.predict.key_string());
        }
        if Feature::Pronounce.here() {
            self.write(
                "shortcut",
                "pronounce",
                defaults
                    .pronounce
                    .map_or_else(String::new, |combo| combo.key_string()),
            );
        }
        if Feature::TranslatePanel.here() {
            self.write(
                "shortcut",
                "translate_panel",
                defaults.translate_panel.key_string(),
            );
        }
        if Feature::HighlightKeys.here() {
            self.write("shortcut", "highlight_keys", defaults.highlight_keys.key());
        }
        if Feature::ExtraCandidateNavigation.here() {
            self.write(
                "shortcut",
                "extra_candidate_navigation",
                defaults.extra_candidate_navigation,
            );
        }
        if Feature::ExtraPageKeys.here() {
            self.write_list("shortcut", "extra_page_keys", &[]);
        }
        if Feature::TogglePunctuation.here() {
            self.write("shortcut", "toggle_punctuation", "");
        }
        if Feature::ToggleTraditional.here() {
            self.write("shortcut", "toggle_traditional", "");
        }
        if Feature::SingleChars.here() {
            self.write(
                "shortcut",
                "single_chars",
                KeyCombo::SINGLE_CHARS_DEFAULT.key_string(),
            );
        }
        if Feature::NextWord.here() {
            self.write(
                "shortcut",
                "next_word",
                KeyCombo::NEXT_WORD_DEFAULT.key_string(),
            );
        }
        if Feature::SyllableJump.here() {
            self.write("shortcut", "syllable_jump", defaults.syllable_jump);
        }
        if Feature::PickChar.here() {
            self.write("shortcut", "pick_char", "");
            self.write("shortcut", "pick_char_keys", "");
        }
        if Feature::CommitKeys.here() {
            self.write(
                "shortcut",
                "commit_candidate",
                defaults.commit_candidate.key_string(),
            );
            self.write("shortcut", "commit_raw", defaults.commit_raw.key_string());
        }
        self.write("shortcut", "select_second", "");
        self.write("shortcut", "select_third", "");
        self.write(
            "shortcut",
            "sequence_forward",
            defaults
                .sequence_forward
                .map_or_else(String::new, |combo| combo.key_string()),
        );
        self.write(
            "shortcut",
            "sequence_backward",
            defaults
                .sequence_backward
                .map_or_else(String::new, |combo| combo.key_string()),
        );
        self.write(
            "shortcut",
            "sequence_reset",
            defaults
                .sequence_reset
                .map_or_else(String::new, |combo| combo.key_string()),
        );
        self.write(
            "shortcut",
            "sequence_pin",
            defaults
                .sequence_pin
                .map_or_else(String::new, |combo| combo.key_string()),
        );
        self.write(
            "shortcut",
            "charset_filter",
            defaults
                .charset_filter
                .map_or_else(String::new, |combo| combo.key_string()),
        );
        self.write(
            "shortcut",
            "switch_scheme",
            defaults
                .switch_scheme
                .map_or_else(String::new, |combo| combo.key_string()),
        );
        self.write("shortcut", "shift_quick_select", false);
        self.write(
            "shortcut",
            "commit_make_word",
            defaults
                .commit_make_word
                .map_or_else(String::new, |combo| combo.key_string()),
        );
        if cfg!(windows) {
            self.write(
                "shortcut",
                "delete_user_code_word",
                defaults
                    .delete_user_code_word
                    .map_or_else(String::new, |combo| combo.key_string()),
            );
        }
        self.write(
            "shortcut",
            "toggle_ding_mode",
            defaults
                .toggle_ding_mode
                .map_or_else(String::new, |combo| combo.key_string()),
        );
        let super_tips_defaults = SuperTipsConfig::default();
        self.write(
            "super_tips",
            "toggle_shortcut",
            super_tips_defaults
                .toggle_shortcut
                .map_or_else(String::new, |combo| combo.key_string()),
        );
        self.write("super_tips", "commit_key", super_tips_defaults.commit_key);
        self.reset_field(FieldId::SuperTipsCommitKey);
        let general_defaults = GeneralConfig::default();
        self.write(
            "general",
            "symbol_guide_key",
            general_defaults.symbol_guide_key,
        );
        self.write(
            "general",
            "word_making_key",
            general_defaults.word_making_key,
        );
        self.recording = None;
    }
}
