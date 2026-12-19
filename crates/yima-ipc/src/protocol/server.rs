use serde::{Deserialize, Serialize};

use super::frame::Frame;
use super::indicator::IndicatorState;
use super::key::{CaretEdit, KeyOutcome};
use super::session::SessionId;
use crate::config::{FontSize, KeyCombo, SwitchKeys, ThirdInputMethod};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputSettings {
    #[serde(default)]
    pub toggle_punctuation: Option<KeyCombo>,
    pub switch_mode: SwitchKeys,
    pub english_mode: bool,
    #[serde(default)]
    pub double_shift_input: ThirdInputMethod,
    #[serde(default)]
    pub shift_letter_compose: bool,
    #[serde(default)]
    pub restore_mode: bool,
    #[serde(default)]
    pub toggle_traditional: Option<KeyCombo>,
    #[serde(default = "english_candidates_default")]
    pub english_candidates: bool,
    #[serde(default)]
    pub predict: Option<KeyCombo>,
    #[serde(default)]
    pub pronounce: Option<KeyCombo>,
    #[serde(default)]
    pub show_english_pronunciation: bool,
    #[serde(default)]
    pub single_chars: Option<KeyCombo>,
    #[serde(default)]
    pub next_word: Option<KeyCombo>,
    #[serde(default)]
    pub sequence_forward: Option<KeyCombo>,
    #[serde(default)]
    pub sequence_backward: Option<KeyCombo>,
    #[serde(default)]
    pub sequence_reset: Option<KeyCombo>,
    #[serde(default)]
    pub sequence_pin: Option<KeyCombo>,
    #[serde(default)]
    pub charset_filter: Option<KeyCombo>,
    #[serde(default)]
    pub syllable_jump: bool,
    #[serde(default)]
    pub candidate_font_size: FontSize,
    #[serde(default)]
    pub annotation_font_size: FontSize,
    #[serde(default)]
    pub candidate_weight: Option<u16>,
    #[serde(default)]
    pub reverse_above: bool,
    #[serde(default)]
    pub tsf_log: bool,
    #[serde(default)]
    pub zhuyin: bool,
    #[serde(default)]
    pub commit_make_word: Option<KeyCombo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_making_key: Option<char>,
    #[serde(default)]
    pub toggle_tips: Option<KeyCombo>,
    #[serde(default)]
    pub toggle_ding_mode: Option<KeyCombo>,
    #[serde(default)]
    pub delete_user_code_word: Option<KeyCombo>,
    #[serde(default)]
    pub switch_scheme: Option<KeyCombo>,
    #[serde(default)]
    pub toggle_status_bar: Option<KeyCombo>,
    #[serde(default)]
    pub pick_char: Option<KeyCombo>,
    #[serde(default = "passthrough_fullscreen_default")]
    pub passthrough_fullscreen_games: bool,
}

fn english_candidates_default() -> bool {
    true
}

fn passthrough_fullscreen_default() -> bool {
    true
}

impl Default for InputSettings {
    fn default() -> Self {
        Self {
            toggle_punctuation: None,
            switch_mode: SwitchKeys::default(),
            english_mode: true,
            double_shift_input: ThirdInputMethod::Off,
            shift_letter_compose: false,
            restore_mode: false,
            toggle_traditional: None,
            english_candidates: true,
            predict: None,
            pronounce: None,
            show_english_pronunciation: false,
            single_chars: None,
            next_word: None,
            sequence_forward: None,
            sequence_backward: None,
            sequence_reset: None,
            sequence_pin: None,
            charset_filter: None,
            syllable_jump: false,
            candidate_font_size: FontSize::default(),
            annotation_font_size: FontSize::default(),
            candidate_weight: None,
            reverse_above: false,
            tsf_log: false,
            zhuyin: false,
            commit_make_word: None,
            word_making_key: None,
            toggle_tips: None,
            toggle_ding_mode: None,
            delete_user_code_word: None,
            switch_scheme: None,
            toggle_status_bar: None,
            pick_char: None,
            passthrough_fullscreen_games: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMessage {
    SessionOpened {
        session: SessionId,
        input: InputSettings,
    },
    KeyResult {
        session: SessionId,
        outcome: KeyOutcome,
        commit: Option<String>,
        frame: Frame,
        #[serde(default)]
        english: Option<bool>,
        #[serde(default)]
        caret: Option<CaretEdit>,
    },
    Committed {
        session: SessionId,
        text: Option<String>,
    },
    Update {
        session: SessionId,
        frame: Frame,
        #[serde(default)]
        commit: Option<String>,
    },
    ModeSync {
        session: SessionId,
        english: Option<bool>,
        #[serde(default)]
        vietnamese: Option<bool>,
        #[serde(default)]
        input: InputSettings,
        #[serde(default)]
        indicator: IndicatorState,
    },
    RequestSelection {
        session: SessionId,
        request: u64,
    },
}

impl ServerMessage {
    pub fn session_mut(&mut self) -> &mut SessionId {
        match self {
            Self::SessionOpened { session, .. }
            | Self::KeyResult { session, .. }
            | Self::Committed { session, .. }
            | Self::Update { session, .. }
            | Self::ModeSync { session, .. }
            | Self::RequestSelection { session, .. } => session,
        }
    }
}
