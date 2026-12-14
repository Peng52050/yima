/// preedit（marked text）片段的种类，壳按它选样式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkedKind {
    Typed,
    Rest,
    Corrected,
    AuxCode,
}
