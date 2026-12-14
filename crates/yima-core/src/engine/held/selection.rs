use crate::composition::Composition;

/// 一段拼音分几次选完时，前面选好、还没交给应用的一次选择。
#[derive(Debug, Clone)]
pub(in crate::engine) struct HeldSelection {
    /// 交给应用的文本（含自动空格补的前导空格）。
    pub text: String,

    /// 这次选择吃掉的那段拼音，撤回时原样接回缓冲区开头。
    pub keys: Composition,

    /// 这次选择是否写入了学习记录，取消时据此精确退回。
    pub learned: bool,

    /// 这次选择对应的音节序列（供显式 `Shift+Space` 造词拼接）。
    pub syllables: Vec<String>,

    /// 这次选择中各字命中的辅码提示（供直接辅码单字编组存码）。
    pub aux_codes: Vec<Option<String>>,
}
