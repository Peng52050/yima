//! 候选词数据模型（纯 IPC 类型由 `yima-ipc` 提供并在此原样重导出）。

mod diff;
mod language;
mod layout;

pub use diff::differs_from_lead;
pub use language::learning_languages;
pub use layout::{CandidateLayout, Cell, GRID_ROWS, Grid, MAX_CELL_EMS, arrows};
pub use yima_ipc::{
    Candidate, CandidateKind, CandidateList, FuriganaSegment, LEARNING_LANGUAGE_OFF, Language,
    PartOfSpeech, Sense, Translation, UnknownLanguage, UnknownPartOfSpeech, blockable, furigana,
};
