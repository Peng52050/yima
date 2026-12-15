//! Rime 导入结果是有限的字面映射；运行时不保存或计算原正则。

use super::RimeRuleIssue;
use crate::correction::SpellingRule;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RimeDerivations {
    pub rules: Vec<SpellingRule>,

    /// 有多个不同目标而被忽略的错拼数量。
    pub ambiguous: usize,

    /// 被忽略的其他映射或指令，详见 warnings。
    pub skipped: usize,

    pub warnings: Vec<RimeRuleWarning>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RimeRuleWarning {
    /// 1 基；导入界面可用物理行号定位。
    pub line: usize,

    pub kind: RimeRuleIssue,

    pub count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RimeRuleError {
    pub line: usize,

    pub kind: RimeRuleIssue,
}
