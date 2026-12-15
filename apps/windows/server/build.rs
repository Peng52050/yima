//! 嵌 uiAccess manifest：候选窗口要盖过商店 / 任务栏搜索这些高 z-band 宿主，`SetWindowPos(HWND_TOPMOST)`
//! 才能升进 UIAccess 高带。系统只对签名且装在 Program Files 的 exe 授予，光有 manifest 不够；
//! **没签名的 exe 带 uiAccess=true 会直接起不来**（「从服务器返回了一个参照」），所以缺省不带，签过名的构建才设
//! `YIMA_UIACCESS=1` 打开（`build.ps1 -Sign`）；不带的代价是候选窗在 UWP 宿主里可能被盖住（用户文档已列为已知问题）。
//! manifest 缺省含 PerMonitorV2 DPI 感知，与运行时那次 `SetProcessDpiAwarenessContext` 一致。
//! 另把逸码图标嵌进 exe（任务管理器 / 启动项里显示）。

use embed_manifest::manifest::ExecutionLevel;
use embed_manifest::{embed_manifest, new_manifest};

fn main() {
    // build.rs 跑在宿主机上，只有目标是 Windows 时才嵌。
    println!("cargo:rerun-if-env-changed=YIMA_UIACCESS");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // cmd 里 `set YIMA_UIACCESS=1 && …` 会把 && 前的空格一起写进值
        let ui_access = std::env::var("YIMA_UIACCESS").is_ok_and(|v| v.trim() == "1");
        if ui_access {
            println!("cargo:warning=YIMA_UIACCESS=1：Server 带 uiAccess，没签名的话起不来");
        }
        let manifest = new_manifest("Yima.Server")
            .requested_execution_level(ExecutionLevel::AsInvoker)
            .ui_access(ui_access);
        embed_manifest(manifest).expect("嵌入 Server manifest 失败");
    }
    embed_icon();
    println!("cargo:rerun-if-changed=build.rs");
}

/// 优先调用 `winresource`（MSVC 宿主）；若失败或缺少真实 `windres` 工具（如无 binutils 的 GNU 宿主），
/// 回退用纯 Rust COFF `.rsrc` 生成器直接把主图标链接进 PE。
#[cfg(windows)]
fn embed_icon() {
    const ICON: &str = "../tsf/resources/yima.ico";
    println!("cargo:rerun-if-changed={ICON}");
    println!("cargo:rerun-if-changed=../scripts/embed_ico_coff.rs");
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env != "gnu"
        && winresource::WindowsResource::new()
            .set_icon(ICON)
            .compile()
            .is_ok()
    {
        return;
    }
    if let Err(error) = coff_icon::embed_ico_fallback(std::path::Path::new(ICON)) {
        println!("cargo:warning=嵌入 Server 图标失败: {error}");
    }
}

#[cfg(windows)]
mod coff_icon {
    include!("../scripts/embed_ico_coff.rs");
}

#[cfg(not(windows))]
fn embed_icon() {}
