use std::sync::mpsc::Sender;

use yima_platform::protocol::{ClientMessage, ServerMessage};

use crate::dispatch::{CandidateMouse, PanelMouse, StatusEvent};

/// 工人线程（独占 [`crate::dispatch::Router`]）的一件活：DLL 的一条消息，或状态条 / 候选窗口 / 符号面板上的一次点击。
pub enum Work {
    /// 某条连接收到的消息 + 回结果的通道（`None` 表示不用回话）。
    Client(ClientMessage, Sender<Option<ServerMessage>>),

    /// UI 线程发来的状态条操作。
    Status(StatusEvent),

    /// UI 线程发来的候选窗口鼠标操作（点击、右键、菜单里点中的项）。
    Click(CandidateMouse),

    /// UI 线程发来的符号面板上的鼠标操作。
    Panel(PanelMouse),

    /// 本地模型的后台线程交了结果：马上推进一次重排，不等下一次轮询。
    Wake,

    /// 同实例启停事件触发：立即有序退出服务循环。
    Stop,

    /// Hook 使用不可信输入范围；必须在同一件活内打开会话并设置私密。
    #[cfg(windows)]
    HookOpen(crate::hook::Binding, Option<String>),

    /// Hook 事件带窗口代次和截止时刻；失焦或在队列等待过久不交给 Router。
    #[cfg(windows)]
    HookClient(
        ClientMessage,
        crate::hook::RequestGuard,
        Sender<Option<ServerMessage>>,
    ),

    /// `--hook-mode` 钩子线程拉取最新快捷键配置。
    #[cfg(windows)]
    HookSync(Sender<crate::hook::HookShortcuts>),
}
