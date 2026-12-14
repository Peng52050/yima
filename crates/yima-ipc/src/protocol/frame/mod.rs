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
    pub fn is_empty(&self) -> bool {
        self.preedit.is_empty() && self.candidates.items.is_empty() && !self.symbol_panel
    }
}
