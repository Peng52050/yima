//! 在 Windows 上编时把逸码图标嵌进 exe（开始菜单、任务栏、Alt+Tab 里显示的就是它）。

fn main() {
    embed_icon();
}

/// 优先调用 `winresource`（MSVC 宿主）；GNU 宿主回退纯 Rust COFF `.rsrc` 嵌入。
#[cfg(windows)]
fn embed_icon() {
    const ICON: &str = "../windows/tsf/resources/yima.ico";
    println!("cargo:rerun-if-changed={ICON}");
    println!("cargo:rerun-if-changed=../windows/scripts/embed_ico_coff.rs");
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
        println!("cargo:warning=嵌入设置程序图标失败: {error}");
    }
}

#[cfg(windows)]
mod coff_icon {
    include!("../windows/scripts/embed_ico_coff.rs");
}

#[cfg(not(windows))]
fn embed_icon() {}
