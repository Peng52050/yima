//! 会话信息。

/// 一个活跃会话在 Server 侧记下的信息，开会话时由 DLL 报来。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionInfo {
    /// 宿主应用的 exe 文件名（如 `Code.exe`），查 `[apps]` 用；取不到为 `None`。
    pub(crate) app: Option<String>,

    /// 该会话当前输入框的三级隐私级别（DLL / Hook 随 `Privacy` / `PrivacyLevel` 报来）。
    pub(crate) privacy: yima_core::InputPrivacy,

    /// 取不到宿主名时，模式仅按会话隔离；不让未知应用共享同一个占位名称。
    pub(crate) english: Option<bool>,

    /// 未知宿主按会话隔离的越南语状态。
    pub(crate) vietnamese: Option<bool>,

    /// DLL 报来的协议版本。比 Server 低的（应用还没重启、加载着旧 DLL）要按老协议发帧，
    /// 见 composed 里的 downgrade_for_old_dll。
    pub(crate) protocol: u32,
}
