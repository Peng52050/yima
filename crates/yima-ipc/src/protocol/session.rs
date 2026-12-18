use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SessionId(pub u64);

/// 三级输入框隐私保护模型：区分常规输入框、无痕/免注册保护区、明确密码/PIN 禁区。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputPrivacy {
    /// 普通文本输入框：允许读取前文、学习、造词、联想。
    Standard,
    /// 无痕窗口 / 免注册 Hook / 无法读选区但无密码标记：禁止后台日志、云端与自动造词，允许主动显式造词。
    Incognito,
    /// 密码框 / PIN / `KEYBOARD_DISABLED` / 密码管理器：严格禁止所有学习、前文与造词。
    #[default]
    Password,
}

impl InputPrivacy {
    /// 是否禁止后台自动记录、云端请求与前文保留（`Incognito` 与 `Password` 均禁止）。
    pub const fn mutes_background(self) -> bool {
        !matches!(self, Self::Standard)
    }
}
