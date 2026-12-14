//! 轻量 IPC 协议、命名管道校验、便携目录约定与纯候选数据结构。
//!
//! 供 Windows TSF DLL（注入全系统应用进程）与各前端壳直接依赖，
//! 不引入词库、推理、配置解析库或渲染器等重依赖。

pub mod candidate;
pub mod config;
pub mod dirs;
pub mod logs;
#[cfg(windows)]
pub mod pipe;
pub mod protocol;

pub use candidate::{
    Candidate, CandidateKind, CandidateList, FuriganaSegment, LEARNING_LANGUAGE_OFF, Language,
    MarkedKind, MarkedSegment, PartOfSpeech, Sense, SurroundingText, Translation, UnknownLanguage,
    UnknownPartOfSpeech, blockable, furigana,
};
pub use config::{
    Appearance, FontSize, KeyCombo, LayoutMode, MAX_PAGE_SIZE, Modifiers, PreeditMode, SwitchKey,
    SwitchKeys, ThirdInputMethod, slot_label,
};
