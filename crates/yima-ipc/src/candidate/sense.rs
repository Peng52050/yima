use serde::{Deserialize, Serialize};

use super::part_of_speech::PartOfSpeech;

/// 一条释义：词性 + 目标语言文本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sense {
    pub part_of_speech: Option<PartOfSpeech>,
    pub text: String,
    pub reading: Option<String>,
    #[serde(default)]
    pub pronunciation: Option<String>,
    #[serde(default)]
    pub fresh: bool,
}

impl Sense {
    /// 译文按汉字段配上假名（振り仮名）；没有读音时只有译文本身一段。
    pub fn furigana(&self) -> Vec<super::FuriganaSegment> {
        match &self.reading {
            Some(reading) => super::furigana(&self.text, reading),
            None => vec![super::FuriganaSegment {
                text: self.text.clone(),
                reading: None,
            }],
        }
    }
}
