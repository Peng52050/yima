//! 便携版根目录检测与三个进程共用的基础路径。
//!
//! 检测到模块同级或父级存在 `user/` 目录（兼容旧版 `portable` 标记文件），或设置了 `YIMA_PORTABLE` 时，
//! 自动开启便携模式，配置与用户数据落在 `<根>\user`，日志落在 `<根>\logs`。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// 旧版便携模式的标记文件（向后兼容）。
const PORTABLE_MARKER: &str = "portable";

/// 便携模式下配置与用户数据的子目录。
pub const USER_DIR: &str = "user";

/// 便携模式下日志的子目录。
const LOG_DIR: &str = "logs";

/// 便携模式的根：`user/` 目录、旧版标记文件或环境变量指定的目录；不是便携模式为 `None`。
pub fn portable_root() -> Option<PathBuf> {
    let anchor = module_dir();
    portable_root_from(
        anchor.as_deref(),
        std::env::var_os("YIMA_PORTABLE").as_deref(),
    )
}

/// 从「模块目录 + 环境变量」判断便携根，抽出来便于测试。
pub fn portable_root_from(anchor: Option<&Path>, env: Option<&OsStr>) -> Option<PathBuf> {
    let pf_paths: Vec<PathBuf> = [
        std::env::var_os("ProgramFiles"),
        std::env::var_os("ProgramFiles(x86)"),
    ]
    .into_iter()
    .flatten()
    .map(PathBuf::from)
    .collect();
    portable_root_with(anchor, env, &pf_paths)
}

fn portable_root_with(
    anchor: Option<&Path>,
    env: Option<&OsStr>,
    program_files: &[PathBuf],
) -> Option<PathBuf> {
    if let Some(value) = env {
        if value == OsStr::new("0") || value.eq_ignore_ascii_case("false") {
            return None;
        }
        if value.is_empty() || value == OsStr::new("1") || value.eq_ignore_ascii_case("true") {
            return anchor.map(Path::to_path_buf);
        }
        let path = Path::new(value);
        return Some(if path.is_absolute() {
            path.to_path_buf()
        } else {
            anchor?.join(path)
        });
    }
    let anchor = anchor?;
    if program_files
        .iter()
        .any(|pf| path_starts_with_ignore_ascii_case(anchor, pf))
    {
        return None;
    }
    if is_portable_dir(anchor) {
        return Some(anchor.to_path_buf());
    }
    // 支持 bin/ 子目录布局（如 yima-portable/bin/{YimaServer.exe, YimaConfig.exe, yima_tsf.dll}）
    anchor
        .parent()
        .filter(|parent| is_portable_dir(parent))
        .map(Path::to_path_buf)
}

fn is_portable_dir(dir: &Path) -> bool {
    dir.join(USER_DIR).is_dir() || dir.join(PORTABLE_MARKER).is_file()
}

fn path_starts_with_ignore_ascii_case(path: &Path, base: &Path) -> bool {
    if base.as_os_str().is_empty() {
        return false;
    }
    let mut path_components = path.components();
    for base_comp in base.components() {
        let Some(path_comp) = path_components.next() else {
            return false;
        };
        if cfg!(windows) {
            if !path_comp
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&base_comp.as_os_str().to_string_lossy())
            {
                return false;
            }
        } else if path_comp != base_comp {
            return false;
        }
    }
    true
}

/// 装进当前模块的目录：exe 所在目录，或 TSF 里 DLL 所在目录。
pub fn module_dir() -> Option<PathBuf> {
    module_dir_impl()
}

#[cfg(windows)]
fn module_dir_impl() -> Option<PathBuf> {
    use std::ffi::c_void;

    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };
    use windows::core::PCWSTR;

    let mut module = HMODULE::default();
    // SAFETY: 只查询本进程已加载的模块与它自己的路径，不涉及内存所有权。
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(module_dir_impl as *const c_void as *const u16),
            &mut module,
        )
        .ok()?;
    }
    let mut buffer = vec![0u16; 32_768];
    // SAFETY: buffer 有效且长度已传入，函数只写入这段缓冲。
    let len = unsafe { GetModuleFileNameW(Some(module), &mut buffer) } as usize;
    if len == 0 || len == buffer.len() {
        return None;
    }
    let path = PathBuf::from(String::from_utf16_lossy(&buffer[..len]));
    path.parent().map(Path::to_path_buf)
}

#[cfg(not(windows))]
fn module_dir_impl() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

/// 用户数据目录 `%APPDATA%\Yima`；便携模式是 `<根>\user`。
pub fn user_dir() -> Option<PathBuf> {
    if let Some(root) = portable_root() {
        return Some(root.join(USER_DIR));
    }
    std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join("Yima"))
}

/// 配置文件 `%APPDATA%\Yima\config.toml`；便携模式是 `<根>\user\config.toml`。
pub fn config_path() -> Option<PathBuf> {
    user_dir().map(|dir| dir.join("config.toml"))
}

/// 运行日志目录 `%LOCALAPPDATA%\Yima\logs`；便携模式是 `<根>\logs`，不负责创建。
pub fn log_dir() -> Option<PathBuf> {
    if let Some(root) = portable_root() {
        return Some(root.join(LOG_DIR));
    }
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("Yima").join("logs"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("yima-ipc-portable-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn user_dir_next_to_module_or_parent_turns_portable_on() {
        let root = temp_dir("user-dir");
        let bin = root.join("bin");
        std::fs::create_dir_all(root.join(USER_DIR)).unwrap();
        std::fs::create_dir_all(&bin).unwrap();

        assert_eq!(portable_root_from(Some(&root), None), Some(root.clone()));
        assert_eq!(portable_root_from(Some(&bin), None), Some(root.clone()));

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn user_file_does_not_trigger_portable() {
        let dir = temp_dir("user-file");
        std::fs::write(dir.join(USER_DIR), "").unwrap();
        assert_eq!(portable_root_from(Some(&dir), None), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn legacy_marker_next_to_module_or_parent_turns_portable_on() {
        let dir = temp_dir("marker");
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(dir.join(PORTABLE_MARKER), "").unwrap();
        assert_eq!(portable_root_from(Some(&dir), None), Some(dir.clone()));
        assert_eq!(portable_root_from(Some(&bin), None), Some(dir.clone()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn program_files_paths_do_not_auto_enable_portable() {
        let pf = temp_dir("pf");
        let pf_sibling = temp_dir("pf-sibling");
        let install_root = pf.join("Yima");
        let install_bin = install_root.join("bin");
        std::fs::create_dir_all(install_root.join(USER_DIR)).unwrap();
        std::fs::create_dir_all(&install_bin).unwrap();
        std::fs::write(install_root.join(PORTABLE_MARKER), "").unwrap();
        std::fs::create_dir_all(pf_sibling.join(USER_DIR)).unwrap();

        assert_eq!(
            portable_root_with(Some(&install_bin), None, std::slice::from_ref(&pf)),
            None
        );
        assert_eq!(
            portable_root_with(Some(&install_root), None, std::slice::from_ref(&pf)),
            None
        );
        if cfg!(windows) {
            let pf_upper = PathBuf::from(pf.to_string_lossy().to_ascii_uppercase());
            assert_eq!(
                portable_root_with(Some(&install_bin), None, &[pf_upper]),
                None
            );
        }
        assert_eq!(
            portable_root_with(Some(&pf_sibling), None, std::slice::from_ref(&pf)),
            Some(pf_sibling.clone())
        );
        assert_eq!(
            portable_root_with(
                Some(&install_bin),
                Some(OsStr::new("1")),
                std::slice::from_ref(&pf),
            ),
            Some(install_bin.clone())
        );

        std::fs::remove_dir_all(&pf).unwrap();
        std::fs::remove_dir_all(&pf_sibling).unwrap();
    }

    #[test]
    fn env_var_overrides_auto_detection() {
        let anchor = temp_dir("anchor");
        let target = temp_dir("target");
        std::fs::create_dir_all(anchor.join(USER_DIR)).unwrap();
        assert_eq!(
            portable_root_from(Some(&anchor), Some(target.as_os_str())),
            Some(target.clone())
        );
        assert_eq!(
            portable_root_from(Some(&anchor), Some(OsStr::new("1"))),
            Some(anchor.clone())
        );
        assert_eq!(
            portable_root_from(Some(&anchor), Some(OsStr::new("true"))),
            Some(anchor.clone())
        );
        assert_eq!(
            portable_root_from(Some(&anchor), Some(OsStr::new("profile"))),
            Some(anchor.join("profile"))
        );
        assert_eq!(
            portable_root_from(Some(&anchor), Some(OsStr::new("0"))),
            None
        );
        assert_eq!(
            portable_root_from(Some(&anchor), Some(OsStr::new("false"))),
            None
        );
        std::fs::remove_dir_all(&anchor).unwrap();
        std::fs::remove_dir_all(&target).unwrap();
    }
}
