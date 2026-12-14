use serde::{Deserialize, Serialize};

/// 组句中的键入字母（preedit）显示在哪里。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PreeditMode {
    /// 行内 marked text 与候选窗口顶部都显示。
    #[default]
    Both,

    /// 只在行内（应用里的 marked text），候选窗口不带拼音行。
    Inline,

    /// 只在候选窗口顶部，应用里不放 marked text。
    Window,

    /// 内嵌：行内直接显示首选项，候选窗口隐藏顶部统计/拼音行，且从原第 2 候选起展示并重编号为 1..N。
    Embedded,

    /// 盲打：行内直接显示首选项，不显示候选窗口（翻页/方向键可临时呼出）。
    Blind,
}

impl PreeditMode {
    pub const ALL: [Self; 5] = [
        Self::Both,
        Self::Inline,
        Self::Window,
        Self::Embedded,
        Self::Blind,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Inline => "inline",
            Self::Window => "window",
            Self::Embedded => "embedded",
            Self::Blind => "blind",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Both => "preedit.both",
            Self::Inline => "preedit.inline",
            Self::Window => "preedit.window",
            Self::Embedded => "preedit.embedded",
            Self::Blind => "preedit.blind",
        }
    }

    pub fn inline(self) -> bool {
        !matches!(self, Self::Window)
    }

    pub fn in_window(self) -> bool {
        matches!(self, Self::Both | Self::Window)
    }

    /// 行内是否直接展示首选项文本（内嵌 / 盲打）。
    pub fn shows_lead_inline(self) -> bool {
        matches!(self, Self::Embedded | Self::Blind)
    }

    /// 是否隐藏候选窗口（盲打）。
    pub fn hides_window(self) -> bool {
        matches!(self, Self::Blind)
    }
}
