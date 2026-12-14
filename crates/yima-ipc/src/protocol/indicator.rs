use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndicatorCommand {
    TogglePunctuation,
    ToggleStatusBar,
    OpenSettings,
    OpenLegacySettings,
    OpenDownload,
    OpenSymbolPanel,
    ShowMenu { x: i32, y: i32 },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IndicatorState {
    pub full_width_punctuation: bool,
    pub english_full_width_punctuation: bool,
    pub status_bar: bool,
    pub update_available: bool,
    pub symbol_panel: bool,
}
