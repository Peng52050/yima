//! 便携模式（方案 A 零脚本融合）：双击 `yima-server.exe` 时自动检测便携 TSF 注册状态，
//! 并通过命令行参数与 UAC `runas` 完成提权注册、AppContainer ACL 授权与反注册，彻底省去 `.bat` / `.ps1`。

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitCode};

    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken, WaitForSingleObject,
    };
    use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW, ShellExecuteW};
    use windows::Win32::UI::WindowsAndMessaging::{
        IDCANCEL, IDNO, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK,
        MB_YESNOCANCEL, MessageBoxW, SW_SHOWNORMAL,
    };
    use windows::core::{HSTRING, PCWSTR, w};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CLSID_INPROC_KEY: &str = r"CLSID\{4FDCA82D-E923-49BF-9E75-BB906B93B8BB}\InprocServer32";
    const TSF_DLL_NAME: &str = "yima_tsf.dll";

    pub enum PreRun {
        Continue,
        Exit(ExitCode),
    }

    pub fn handle_startup(args: &[String]) -> PreRun {
        let silent = args.iter().any(|a| a == "--silent");
        if args
            .iter()
            .any(|a| a == "--hook-mode" || a == "--restart-wait")
        {
            return PreRun::Continue;
        }
        if args.iter().any(|a| a == "--settings") {
            launch_settings();
            return PreRun::Exit(ExitCode::SUCCESS);
        }
        if args.iter().any(|a| a == "--elevated-register-portable") {
            let ok = run_elevated_register();
            return PreRun::Exit(if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE });
        }
        if args.iter().any(|a| a == "--register-portable") {
            let ok = ensure_registered_with_uac();
            if !silent {
                if ok {
                    msg_info(
                        "yima 便携版已注册启用。\n请按 Win + Space 切换到「yima」即可使用。",
                    );
                } else {
                    msg_err("yima 便携版注册未完成（需要管理员权限）。");
                }
            }
            return if ok { PreRun::Continue } else { PreRun::Exit(ExitCode::FAILURE) };
        }
        if args.iter().any(|a| a == "--unregister-portable") {
            let ok = if is_elevated() {
                run_elevated_unregister()
            } else {
                let flag = if silent {
                    "--unregister-portable --silent"
                } else {
                    "--unregister-portable"
                };
                run_elevated_self(flag).unwrap_or(false)
            };
            if is_elevated() && !silent {
                if ok {
                    msg_info("已停用并注销 yima 便携版。");
                } else {
                    msg_err("注销 yima 便携版时出现错误，请确认已关闭占用输入法的应用后重试。");
                }
            }
            return PreRun::Exit(if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE });
        }

        // 普通双击启动：仅在存在 `portable` 标记、存在 `yima_tsf.dll`、且系统尚无其他 server 实例时检测是否已注册
        if yima_platform::dirs::portable_root().is_some() && !is_tsf_registered_here() {
            let ans = unsafe {
                MessageBoxW(
                    None,
                    &HSTRING::from(
                        "检测到当前处于 yima 便携模式，且此目录的输入法 (yima_tsf.dll) 尚未向系统注册。\n\n是否立即请求管理员权限注册启用？（选「否」仅启动后台服务）",
                    ),
                    w!("yima 便携版启用向导"),
                    MB_YESNOCANCEL | MB_ICONQUESTION,
                )
            };
            if ans == IDCANCEL {
                return PreRun::Exit(ExitCode::SUCCESS);
            }
            if ans == IDYES {
                if ensure_registered_with_uac() {
                    msg_info(
                        "yima 便携版已注册启用。\n请按 Win + Space 切换到「yima」即可使用。",
                    );
                } else {
                    msg_err("未能完成管理员注册，请右键以管理员身份运行或在「设置 → 高级」中重试。");
                }
            } else if ans == IDNO {
                // 仅继续启动服务
            }
        }
        PreRun::Continue
    }

    fn current_exe() -> Option<PathBuf> {
        std::env::current_exe().ok()
    }

    fn exe_dir() -> Option<PathBuf> {
        current_exe()?.parent().map(Path::to_path_buf)
    }

    fn dll_path() -> Option<PathBuf> {
        let p = exe_dir()?.join(TSF_DLL_NAME);
        p.is_file().then_some(p)
    }

    fn is_tsf_registered_here() -> bool {
        let Some(expected) = dll_path() else {
            // 没有 yima_tsf.dll 时不弹窗干扰（例如开发环境单测/只跑 server）
            return true;
        };
        let Ok(key) = windows_registry::CLASSES_ROOT.open(CLSID_INPROC_KEY) else {
            return false;
        };
        let Ok(registered) = key.get_string("") else {
            return false;
        };
        same_path(Path::new(&registered), &expected)
    }

    fn same_path(a: &Path, b: &Path) -> bool {
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(ca), Ok(cb)) => ca.to_string_lossy().eq_ignore_ascii_case(&cb.to_string_lossy()),
            _ => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
        }
    }

    fn ensure_registered_with_uac() -> bool {
        if is_elevated() {
            run_elevated_register()
        } else {
            run_elevated_self("--elevated-register-portable").unwrap_or(false)
        }
    }

    fn run_elevated_register() -> bool {
        let Some(dir) = exe_dir() else {
            return false;
        };
        let Some(dll) = dll_path() else {
            return false;
        };
        // 1. 授予 AppContainer 与受限 AppContainer（商店应用 / 任务栏搜索 / Edge·Chrome 沙箱）读取执行权限
        let acl_root = yima_platform::dirs::portable_root().unwrap_or(dir);
        let _ = Command::new("icacls")
            .arg(&acl_root)
            .args([
                "/grant",
                "*S-1-15-2-1:(OI)(CI)RX",
                "/grant",
                "*S-1-15-2-2:(OI)(CI)RX",
                "/T",
                "/C",
                "/Q",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        // 同时放开 %ProgramData%\Yima 写权限，保证普通用户态 YimaServer 随系统深浅色切换更新任务栏图标
        if let Some(program_data) = std::env::var_os("ProgramData") {
            let icon_dir = PathBuf::from(program_data).join("Yima");
            let _ = std::fs::create_dir_all(&icon_dir);
            let _ = Command::new("icacls")
                .arg(&icon_dir)
                .args([
                    "/grant",
                    "*S-1-5-32-545:(OI)(CI)M",
                    "/grant",
                    "*S-1-15-2-1:(OI)(CI)RX",
                    "/grant",
                    "*S-1-15-2-2:(OI)(CI)RX",
                    "/T",
                    "/C",
                    "/Q",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }
        // 2. 关闭旧的 yima-server 实例（排除自身 PID）
        kill_other_servers();
        // 3. 静默注册 yima_tsf.dll
        Command::new("regsvr32")
            .args(["/s"])
            .arg(&dll)
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .is_ok_and(|s| s.success())
    }

    fn run_elevated_unregister() -> bool {
        let Some(dll) = dll_path() else {
            return false;
        };
        kill_other_servers();
        Command::new("regsvr32")
            .args(["/u", "/s"])
            .arg(&dll)
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .is_ok_and(|s| s.success())
    }

    fn kill_other_servers() {
        let pid = std::process::id();
        let filter = format!("PID ne {pid}");
        let _ = Command::new("taskkill")
            .args(["/F", "/FI", &filter, "/IM", "YimaServer.exe"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }

    fn launch_settings() {
        let Some(dir) = exe_dir() else {
            return;
        };
        let settings = dir.join("YimaConfig.exe");
        if !settings.is_file() {
            msg_err("未找到同目录下的 YimaConfig.exe。");
            return;
        }
        let file = HSTRING::from(settings.as_os_str());
        let cwd = HSTRING::from(dir.as_os_str());
        unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &file,
                PCWSTR::null(),
                &cwd,
                SW_SHOWNORMAL,
            );
        }
    }

    fn is_elevated() -> bool {
        let mut token = HANDLE::default();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = unsafe {
            GetTokenInformation(
                token,
                TokenElevation,
                Some((&mut elev as *mut TOKEN_ELEVATION).cast::<c_void>()),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
        }
        .is_ok();
        let _ = unsafe { CloseHandle(token) };
        ok && elev.TokenIsElevated != 0
    }

    fn run_elevated_self(params: &str) -> Option<bool> {
        let exe = current_exe()?;
        let dir = exe.parent()?;
        let file = HSTRING::from(exe.as_os_str());
        let args = HSTRING::from(params);
        let cwd = HSTRING::from(dir.as_os_str());

        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            lpDirectory: PCWSTR(cwd.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if unsafe { ShellExecuteExW(&mut sei) }.is_err() {
            return Some(false);
        }
        if !sei.hProcess.is_invalid() {
            unsafe { WaitForSingleObject(sei.hProcess, INFINITE) };
            let mut code = 1u32;
            let got = unsafe { GetExitCodeProcess(sei.hProcess, &mut code) }.is_ok();
            let _ = unsafe { CloseHandle(sei.hProcess) };
            return Some(got && code == 0);
        }
        Some(false)
    }

    fn msg_info(text: &str) {
        let body = HSTRING::from(text);
        unsafe {
            MessageBoxW(None, &body, w!("yima"), MB_OK | MB_ICONINFORMATION);
        }
    }

    fn msg_err(text: &str) {
        let body = HSTRING::from(text);
        unsafe {
            MessageBoxW(None, &body, w!("yima"), MB_OK | MB_ICONERROR);
        }
    }
}

#[cfg(windows)]
pub use imp::{PreRun, handle_startup};
