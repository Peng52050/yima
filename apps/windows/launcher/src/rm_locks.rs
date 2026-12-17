use std::ffi::c_void;
use std::path::Path;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

use windows::Win32::Foundation::{FreeLibrary, HMODULE, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::{HSTRING, PCWSTR, s, w};

const RM_SESSION_KEY_LEN: usize = 33;
const CCH_RM_MAX_APP_NAME: usize = 255;
const CCH_RM_MAX_SVC_NAME: usize = 63;
const ERROR_MORE_DATA_CODE: u32 = 234;

#[repr(C)]
#[derive(Clone, Copy)]
struct RmUniqueProcess {
    dw_process_id: u32,
    process_start_time: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RmProcessInfo {
    process: RmUniqueProcess,
    str_app_name: [u16; CCH_RM_MAX_APP_NAME + 1],
    str_service_short_name: [u16; CCH_RM_MAX_SVC_NAME + 1],
    application_type: u32,
    app_status: u32,
    ts_session_id: u32,
    b_restartable: i32,
}

impl Default for RmProcessInfo {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

type FnRmStartSession = unsafe extern "system" fn(*mut u32, u32, *mut u16) -> u32;
type FnRmRegisterResources = unsafe extern "system" fn(
    u32,
    u32,
    *const PCWSTR,
    u32,
    *const RmUniqueProcess,
    u32,
    *const PCWSTR,
) -> u32;
type FnRmGetList =
    unsafe extern "system" fn(u32, *mut u32, *mut u32, *mut RmProcessInfo, *mut u32) -> u32;
type FnRmEndSession = unsafe extern "system" fn(u32) -> u32;
type FnCoFreeUnusedLibrariesEx = unsafe extern "system" fn(u32, u32);

/// 广播设置变更并请求当前进程及 COM 清理未引用 DLL。
pub(crate) fn release_com_and_broadcast() {
    if let Ok(ole) = unsafe { LoadLibraryW(w!("ole32.dll")) } {
        if let Some(proc) = unsafe { GetProcAddress(ole, s!("CoFreeUnusedLibrariesEx")) } {
            let func: FnCoFreeUnusedLibrariesEx = unsafe { std::mem::transmute(proc) };
            unsafe { func(0, 0) };
        }
        let _ = unsafe { FreeLibrary(ole) };
    }
    let _ = unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            500,
            None,
        )
    };
}

/// 查询正在占用 `path` 的进程列表 `[(pid, 描述名)]`。
pub(crate) fn query_file_locks(path: &Path) -> Vec<(u32, String)> {
    let Ok(rm) = (unsafe { LoadLibraryW(w!("rstrtmgr.dll")) }) else {
        return Vec::new();
    };
    let result = query_with_library(rm, path);
    let _ = unsafe { FreeLibrary(rm) };
    result
}

fn query_with_library(rm: HMODULE, path: &Path) -> Vec<(u32, String)> {
    let (Some(p_start), Some(p_reg), Some(p_list), Some(p_end)) = (unsafe {
        (
            GetProcAddress(rm, s!("RmStartSession")),
            GetProcAddress(rm, s!("RmRegisterResources")),
            GetProcAddress(rm, s!("RmGetList")),
            GetProcAddress(rm, s!("RmEndSession")),
        )
    }) else {
        return Vec::new();
    };
    let start: FnRmStartSession = unsafe { std::mem::transmute(p_start) };
    let register: FnRmRegisterResources = unsafe { std::mem::transmute(p_reg) };
    let get_list: FnRmGetList = unsafe { std::mem::transmute(p_list) };
    let end: FnRmEndSession = unsafe { std::mem::transmute(p_end) };

    let mut session = 0u32;
    let mut key = [0u16; RM_SESSION_KEY_LEN];
    if unsafe { start(&mut session, 0, key.as_mut_ptr()) } != 0 {
        return Vec::new();
    }

    let wide = HSTRING::from(path.as_os_str());
    let ptr = PCWSTR(wide.as_ptr());
    let mut locks = Vec::new();
    if unsafe { register(session, 1, &ptr, 0, std::ptr::null(), 0, std::ptr::null()) } == 0 {
        let mut needed = 0u32;
        let mut count = 0u32;
        let mut reboot = 0u32;
        let rc = unsafe {
            get_list(
                session,
                &mut needed,
                &mut count,
                std::ptr::null_mut(),
                &mut reboot,
            )
        };
        if (rc == ERROR_MORE_DATA_CODE || rc == 0) && needed > 0 {
            let mut items = vec![RmProcessInfo::default(); needed as usize];
            count = needed;
            if unsafe {
                get_list(
                    session,
                    &mut needed,
                    &mut count,
                    items.as_mut_ptr(),
                    &mut reboot,
                )
            } == 0
            {
                let mut seen = Vec::new();
                for item in &items[..(count as usize).min(items.len())] {
                    let pid = item.process.dw_process_id;
                    if seen.contains(&pid) {
                        continue;
                    }
                    seen.push(pid);
                    let len = item
                        .str_app_name
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(item.str_app_name.len());
                    let name = String::from_utf16_lossy(&item.str_app_name[..len]);
                    let label = if name.trim().is_empty() {
                        format!("PID {pid}")
                    } else {
                        name
                    };
                    locks.push((pid, label));
                }
            }
        }
    }
    let _ = unsafe { end(session) };
    let _ = std::ptr::null::<c_void>();
    locks
}

pub(crate) fn query_with_retry(path: &Path) -> Vec<(u32, String)> {
    let first = query_file_locks(path);
    if first.is_empty() {
        return first;
    }
    sleep(Duration::from_millis(250));
    query_file_locks(path)
}

pub(crate) fn has_explorer_lock(locks: &[(u32, String)]) -> bool {
    locks.iter().any(|(_, name)| {
        let lower = name.to_ascii_lowercase();
        lower.contains("explorer") || name.contains("资源管理器")
    })
}

pub(crate) fn format_locks(locks: &[(u32, String)]) -> String {
    locks
        .iter()
        .map(|(pid, name)| format!("• {name} (PID {pid})"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn restart_explorer() -> bool {
    let killed = Command::new("taskkill")
        .args(["/F", "/IM", "explorer.exe"])
        .status()
        .is_ok_and(|s| s.success());
    sleep(Duration::from_millis(300));
    let started = Command::new("explorer.exe").spawn().is_ok();
    sleep(Duration::from_millis(400));
    killed && started
}

pub(crate) fn schedule_delete_on_reboot(path: &Path) -> bool {
    let wide = HSTRING::from(path.as_os_str());
    unsafe { MoveFileExW(&wide, None, MOVEFILE_DELAY_UNTIL_REBOOT) }.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlocked_temp_file_has_no_locks_and_formats_cleanly() {
        let path = std::env::temp_dir().join(format!("yima-rm-lock-{}.tmp", std::process::id()));
        std::fs::write(&path, b"probe").unwrap();
        assert!(query_file_locks(&path).is_empty());
        let _ = std::fs::remove_file(&path);
        assert!(has_explorer_lock(&[(100, "Windows 资源管理器".to_owned())]));
        assert!(has_explorer_lock(&[(200, "explorer.exe".to_owned())]));
        assert_eq!(
            format_locks(&[(10, "Notepad".to_owned())]),
            "• Notepad (PID 10)"
        );
    }
}
