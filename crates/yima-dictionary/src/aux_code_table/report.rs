//! 一次码表导入的统计口径。

/// 一次码表导入的统计。与词库导入不同，「有词无码」不静默跳过：码表少一行就是少一个词可用。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AuxCodeTableImportReport {
    /// 读入的正文行数（不含注释、空行与前导的 YAML 头）。
    pub read: usize,

    /// 成功建成条目的行数。
    pub with_code: usize,

    /// 有词但没有码的行数（码列为空，或表里根本没有码列）。
    pub no_code: usize,

    /// 码非法（不是 a-z、或长度不在 1–8）被丢掉的行数。
    pub skipped: usize,

    /// 单字索引中的不同汉字数；通用码表导入不统计。
    pub characters: usize,

    /// 单字索引中的不同「字、辅码」对数。
    pub character_codes: usize,

    /// 单字导入中排除的词组或非汉字条目数。
    pub non_character_entries: usize,

    /// 单字导入中合并的重复「字、辅码」对数。
    pub duplicate_entries: usize,
}
