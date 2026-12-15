//! 按键转发给 Server 之后要做的事：Server 交互在引擎借用里做完，放掉借用再按这个枚举走编辑会话。

use yima_ipc::protocol::{CaretEdit, KeyEvent};

/// 仅允许同一焦点和同一按键消费预检结果一次。
pub(super) struct Pending {
    pub event: KeyEvent,

    pub epoch: u64,

    pub message_time: i32,

    pub next: Next,
}

/// 一次按键转发给 Server 后、放掉引擎借用要做的事。
pub(super) enum Next {
    /// 把上屏文本 / 组句拼音行写进文档。
    Document {
        /// 本次要立即上屏的文本。
        commit: Option<String>,

        /// 组句拼音行；空串表示收组句。
        preedit: String,

        /// 这个键吃不吃。
        consumed: bool,

        /// 成对符号要做的光标编辑（#928）。
        caret: Option<CaretEdit>,
    },

    /// 「翻译选中文字」：起异步只读会话读当前选区。
    ReadSelection {
        /// 请求标识，回给 Server 对上是哪一次询问。
        request: u64,
    },

    /// 转发出错、已断连：放行本键。
    Abort,
}
