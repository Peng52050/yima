//! Rime 导入诊断只公开行号、类别与数量，不回显原始规则。

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RimeRuleIssue {
    Unsupported,
    Malformed,
    RegexTooLong,
    InvalidRegex,
    InvalidReplacement,
    InvalidOutput,
    NoEffect,
    AlreadyValid,
    Ambiguous,
    Budget,
}
