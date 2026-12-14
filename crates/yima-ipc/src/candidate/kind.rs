use serde::{Deserialize, Serialize};

use super::Candidate;

/// 候选的来源类型，平台层可据此区别显示。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CandidateKind {
    Chinese,
    Code,
    English,
    Cloud,
    Shortcut,
    Custom(usize),
    Emoji,
    Kaomoji,
    Symbol,
    Sentence,
    Generated,
}

impl CandidateKind {
    /// 跟在某个词后面配出来的（emoji、颜文字、符号）。
    pub fn follows_word(self) -> bool {
        matches!(self, Self::Emoji | Self::Kaomoji | Self::Symbol)
    }

    /// 删得掉的候选来源。
    pub fn forgettable(self) -> bool {
        match self {
            Self::Chinese
            | Self::Code
            | Self::Cloud
            | Self::English
            | Self::Sentence
            | Self::Generated => true,
            Self::Shortcut | Self::Custom(_) | Self::Emoji | Self::Kaomoji | Self::Symbol => false,
        }
    }
}

/// 候选能不能「屏蔽这个词」（仅三字以上中文词）。
pub fn blockable(candidate: &Candidate) -> bool {
    candidate.kind == CandidateKind::Chinese && candidate.text.chars().count() >= 3
}
