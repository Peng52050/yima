//! Windows 上用户目录的约定（基础便携路径由 `yima-ipc` 提供并重导出）。

use std::path::PathBuf;

use crate::UserDirs;
pub use yima_ipc::dirs::{config_path, log_dir, module_dir, portable_root, user_dir};

const USER_DIR: &str = "user";

pub fn user_dirs() -> Option<UserDirs> {
    if let Some(root) = portable_root() {
        let user = root.join(USER_DIR);
        return Some(UserDirs::new(user.clone(), user.join("local")));
    }
    let root = user_dir()?;
    let local = std::env::var_os("LOCALAPPDATA")
        .map(|base| PathBuf::from(base).join("Yima"))
        .unwrap_or_else(|| root.clone());
    Some(UserDirs::new(root, local))
}

pub fn fonts_dir() -> Option<PathBuf> {
    user_dir().map(|dir| dir.join("fonts"))
}

pub fn themes_dir() -> Option<PathBuf> {
    user_dirs().map(|dirs| dirs.themes())
}
