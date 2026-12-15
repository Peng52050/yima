pub mod preedit;

pub use preedit::{PreeditKind, PreeditSegment};

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::candidate::CandidateList;
use crate::config::{Appearance, LayoutMode, PreeditMode};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub preedit: Vec<PreeditSegment>,
    #[serde(default)]
    pub preedit_mode: PreeditMode,
    pub cursor: usize,
    #[serde(default)]
    pub window_preedit: Option<Box<(Vec<PreeditSegment>, usize)>>,
    pub candidates: CandidateList,
    #[serde(default)]
    pub differs: Vec<Vec<Range<usize>>>,
    pub highlight: usize,
    /// Render-only Unicode scalar index in the highlighted candidate, when correcting one Han character.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phrase_aux_index: Option<usize>,
    pub page: usize,
    pub page_count: usize,
    pub layout: LayoutMode,
    #[serde(default)]
    pub columns: usize,
    #[serde(default)]
    pub column_ems: Vec<f32>,
    #[serde(rename = "theme")]
    pub appearance: Appearance,
    #[serde(default)]
    pub aux_code_show: bool,
    #[serde(default)]
    pub translation_pos: bool,
    #[serde(default)]
    pub english_reading_ipa: bool,
    pub sentence: Option<String>,
    #[serde(default)]
    pub notice: Option<String>,
    #[serde(default)]
    pub symbol_panel: bool,
    #[serde(default)]
    pub panel_text_box: bool,
    #[serde(default)]
    pub syllable_jump_mask: u32,
    #[serde(default)]
    pub markers: Vec<String>,
    #[serde(default)]
    pub marker_position: String,
    #[serde(default)]
    pub marker_scale: f32,
    #[serde(default)]
    pub marker_opacity: f32,
    #[serde(default)]
    pub tip: Option<String>,
}

impl Frame {
    /// Windows 自绘与 TSF 进程内窗口共用的可见性；不影响行内组句或实际候选索引。
    pub fn windows_candidate_window_visible(&self) -> bool {
        if self.symbol_panel || self.preedit_mode.hides_window() {
            return false;
        }
        if self.preedit_mode == PreeditMode::Embedded {
            return self
                .candidates
                .items
                .iter()
                .any(|item| !item.text.is_empty());
        }
        !self.is_empty()
    }

    /// 是否绘制候选之外的分页、提示等附属界面。
    pub fn windows_candidate_chrome(&self) -> bool {
        !self.preedit_mode.shows_lead_inline()
    }

    pub fn is_empty(&self) -> bool {
        self.preedit.is_empty() && self.candidates.items.is_empty() && !self.symbol_panel
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::{Frame, PreeditKind, PreeditSegment};
    use crate::candidate::{Candidate, CandidateKind};
    use crate::config::PreeditMode;

    #[test]
    fn windows_visibility_is_distinct_from_inline_composition() {
        let mut frame = Frame {
            preedit_mode: PreeditMode::Embedded,
            preedit: vec![PreeditSegment {
                text: "你".into(),
                kind: PreeditKind::Typed,
            }],
            page: 1,
            page_count: 3,
            ..Frame::default()
        };
        assert!(!frame.is_empty(), "首选仍在应用内组字");
        assert!(
            !frame.windows_candidate_window_visible(),
            "分页不能独自唤出候选窗"
        );
        assert!(!frame.windows_candidate_chrome());

        frame.candidates.items.push(Candidate {
            text: "".into(),
            kind: CandidateKind::Chinese,
            syllables: Vec::new(),
            reading: None,
            translation: None,
            aux_code: None,
        });
        assert!(
            !frame.windows_candidate_window_visible(),
            "候选矩阵占位空格不是候选"
        );
        frame.candidates.items[0].text = "呢".into();
        assert!(frame.windows_candidate_window_visible());

        frame.preedit_mode = PreeditMode::Blind;
        assert!(!frame.is_empty());
        assert!(
            !frame.windows_candidate_window_visible(),
            "盲打即使有候选或翻页也不显示"
        );
        assert!(!frame.windows_candidate_chrome());

        frame.preedit_mode = PreeditMode::Inline;
        assert!(frame.windows_candidate_window_visible());
        assert!(frame.windows_candidate_chrome());
        frame.symbol_panel = true;
        assert!(
            !frame.windows_candidate_window_visible(),
            "显式面板不重复绘制候选窗"
        );
    }

    #[test]
    fn phrase_aux_cue_is_optional_and_does_not_encode_text() {
        let ordinary = serde_json::to_value(Frame::default()).unwrap();
        assert!(ordinary.get("phrase_aux_index").is_none());
        let mut frame: Frame = serde_json::from_value(ordinary).unwrap();
        assert!(frame.phrase_aux_index.is_none());
        frame.phrase_aux_index = Some(0);
        let encoded = serde_json::to_value(&frame).unwrap();
        assert_eq!(encoded["phrase_aux_index"], 0);
        assert_eq!(serde_json::from_value::<Frame>(encoded).unwrap(), frame);
    }
}
