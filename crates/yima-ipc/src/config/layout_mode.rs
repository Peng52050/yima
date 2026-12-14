use serde::{Deserialize, Serialize};

/// 候选窗口排布。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LayoutMode {
    #[default]
    Vertical,
    Horizontal,
}

impl LayoutMode {
    pub const ALL: [Self; 2] = [Self::Vertical, Self::Horizontal];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Vertical => "vertical",
            Self::Horizontal => "horizontal",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Vertical => "layout.vertical",
            Self::Horizontal => "layout.horizontal",
        }
    }
}
