//! 42 顶在第三键前记录显式导航身份，不能保存会随候选布局变化的下标。

pub(super) struct Ding42Selection {
    pub(super) scheme: String,

    pub(super) after_third: String,

    /// `None`：导航过，但指向前缀或非形码来源，不回退到自动选字。
    pub(super) word: Option<String>,
}
