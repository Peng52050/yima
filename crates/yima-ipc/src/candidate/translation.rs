use serde::{Deserialize, Serialize};

use super::language::Language;
use super::sense::Sense;

/// 候选词在单一学习语言下的翻译。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Translation {
    pub language: Language,
    senses: Vec<Sense>,
}

impl Translation {
    pub const MAX_SENSES: usize = 2;

    pub fn new(language: Language, mut senses: Vec<Sense>) -> Self {
        senses.truncate(Self::MAX_SENSES);
        Self { language, senses }
    }

    pub fn senses(&self) -> &[Sense] {
        &self.senses
    }

    pub fn senses_mut(&mut self) -> &mut [Sense] {
        &mut self.senses
    }
}
