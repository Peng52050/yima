//! 离线预览用例，与设置程序共用内置样例帧。

use yima_render::{Frame, Keyboard, Layout, sample};

pub use yima_render::sample::{panel, status_cells};

pub fn candidate_scenes() -> [(&'static str, Frame, Layout); 3] {
    [
        ("vertical", sample::nihao(), Layout::Vertical),
        (
            "horizontal",
            sample::nihao_with_sentence(),
            Layout::Horizontal,
        ),
        ("strip", sample::nihao(), Layout::Strip),
    ]
}

pub fn keyboard_scenes() -> [(&'static str, Keyboard); 2] {
    [
        ("keyboard-idle", sample::xiaohe_idle()),
        ("keyboard-after-zh", sample::xiaohe_after_zh()),
    ]
}
