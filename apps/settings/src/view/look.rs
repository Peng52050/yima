//! 这次画哪套外观：macOS 照「系统设置」、Windows 照 Windows 11「设置」，其余平台用逸码自己的竹青外观。
//! 开发时设环境变量 `YIMA_SETTINGS_LOOK=mac|fluent|plain` 换一套看（在 Mac 上截 Windows 那套的图）。

use std::sync::OnceLock;

use bamboo_slip::{Backdrop, Look};

pub fn current() -> Look {
    static LOOK: OnceLock<Look> = OnceLock::new();
    *LOOK.get_or_init(
        || match std::env::var("YIMA_SETTINGS_LOOK").as_deref() {
            Ok("mac") => Look::Mac,
            Ok("fluent") => Look::Fluent,
            Ok("plain") => Look::Plain,
            _ if cfg!(target_os = "macos") => Look::Mac,
            _ if cfg!(windows) => Look::Fluent,
            _ => Look::Plain,
        },
    )
}

/// 窗口背后垫不垫系统材质：只在本平台自己那套外观上垫（macOS 侧栏毛玻璃、Windows 亚克力），
/// 系统不支持或用户关了透明效果时不垫。Windows 用 `Transient` 的亚克力而不是 Mica：设置页要的是
/// 半透明卡片浮在模糊底上的玻璃感，Mica 只在桌面上取色、模糊很淡。
pub fn backdrop(look: Look) -> Option<Backdrop> {
    match look {
        Look::Mac if cfg!(target_os = "macos") => {
            Backdrop::Window.available().then_some(Backdrop::Window)
        }
        Look::Fluent if cfg!(windows) => {
            Backdrop::Transient.available().then_some(Backdrop::Transient)
        }
        _ => None,
    }
}

/// 窗口初始的内容区大小（点）：Windows 照「设置」开得宽一些，左侧导航约占三成。
pub fn window_size(look: Look) -> (f32, f32) {
    match look {
        Look::Fluent => (1040.0, 680.0),
        Look::Mac | Look::Plain => (900.0, 680.0),
    }
}
