use embed_manifest::manifest::ExecutionLevel;
use embed_manifest::{embed_manifest, new_manifest};

fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let manifest = new_manifest("Yima.Launcher")
            .requested_execution_level(ExecutionLevel::AsInvoker);
        embed_manifest(manifest).expect("嵌入 yima.exe manifest 失败");
    }
    embed_icon();
    println!("cargo:rerun-if-changed=build.rs");
}

#[cfg(windows)]
fn embed_icon() {
    const ICON: &str = "../tsf/resources/yima.ico";
    println!("cargo:rerun-if-changed={ICON}");
    println!("cargo:rerun-if-changed=../scripts/embed_ico_coff.rs");
    if let Err(error) = coff_icon::embed_ico_fallback(std::path::Path::new(ICON)) {
        println!("cargo:warning=嵌入 yima.exe 图标失败: {error}");
    }
}

#[cfg(not(windows))]
fn embed_icon() {}

#[cfg(windows)]
mod coff_icon {
    include!("../scripts/embed_ico_coff.rs");
}
