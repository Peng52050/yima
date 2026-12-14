//! 选词请求。

/// 一次选词请求：前文、敲的键的输入单元、要比的候选文本。三样都相同才算同一页，缓存按它对上。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChoiceRequest {
    pub context: String,

    /// 前文来自应用里光标前的文字（壳给的）；`false` 是应用给不出、退回本会话最近上屏的字。只写输入日志用。
    pub from_app: bool,

    pub typed: Vec<u32>,
    pub texts: Vec<String>,
}

/// 一次上下文标点预测请求：拼接好首选后的上文、当前中英模式、每页上限。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarksRequest {
    pub context: String,
    pub english: bool,
    pub limit: usize,
}
