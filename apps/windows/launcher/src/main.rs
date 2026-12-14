//! yima 便携版主控程序（`yima.exe`）：
//! - 双击（无参数）：显示轻量原生控制窗口，实时展示 TSF 注册状态与 `YimaServer.exe` 运行状态，
//!   一键完成输入法注册加载、服务启停、打开 `YimaConfig.exe`、停用卸载。
//! - 命令行：`--register` / `--unregister` / `--start` / `--stop` / `--settings`。
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod app {
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitCode};
    use std::sync::OnceLock;

    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        COLOR_WINDOW, CreateFontW, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION,
        FONT_QUALITY, FW_NORMAL, FW_SEMIBOLD, HBRUSH, HFONT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{
        BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CW_USEDEFAULT, CreateWindowExW,
        DefWindowProcW, DispatchMessageW, GetMessageW, GetSystemMetrics, HMENU, ICON_BIG,
        ICON_SMALL, IDC_ARROW, IDYES, LoadCursorW, LoadIconW, MB_DEFBUTTON2, MB_ICONERROR,
        MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO, MSG, MessageBoxW,
        PostQuitMessage, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, SW_SHOWNORMAL,
        SendMessageW, SetTimer, SetWindowTextW, ShowWindow, TranslateMessage, WINDOW_EX_STYLE,
        WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_SETFONT, WM_TIMER, WNDCLASSW, WS_CAPTION, WS_CHILD,
        WS_MINIMIZEBOX, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    };
    use windows::core::{HSTRING, PCWSTR, w};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CLSID_INPROC_KEY: &str = r"CLSID\{4FDCA82D-E923-49BF-9E75-BB906B93B8BB}\InprocServer32";
    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_VALUE: &str = "YimaServer";
    const SERVER_MUTEX: PCWSTR = w!("Local\\YimaServer");
    const SERVER_HOOK_MUTEX: PCWSTR = w!("Local\\YimaServerHook");
    const BM_GETCHECK: u32 = 0x00F0;
    const BM_SETCHECK: u32 = 0x00F1;
    const BST_CHECKED: usize = 1;

    const ID_BTN_REGISTER: isize = 1001;
    const ID_BTN_SETTINGS: isize = 1002;
    const ID_BTN_RESTART: isize = 1003;
    const ID_BTN_UNREGISTER: isize = 1004;
    const ID_CHK_AUTOSTART: isize = 1005;
    const ID_BTN_HOOK_MODE: isize = 1006;
    const TIMER_REFRESH: usize = 1;

    struct UiHandles {
        status_tsf: isize,
        status_srv: isize,
        chk_autostart: isize,
    }

    static UI: OnceLock<UiHandles> = OnceLock::new();

    pub fn run() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if let Some(cmd) = args.first().map(String::as_str) {
            return match cmd {
                "--register" | "--enable" => {
                    if run_server(&["--register-portable"]) {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
                "--unregister" | "--disable" => {
                    if unregister_and_release(false) {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
                "--start" | "--serve" => {
                    if run_server(&[]) {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
                "--stop" => {
                    stop_server();
                    ExitCode::SUCCESS
                }
                "--hook" | "--hook-mode" => {
                    stop_server();
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    if run_server(&["--hook-mode"]) {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
                "--settings" | "--config" => {
                    if open_config() {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
                "--autostart-on" => {
                    if set_autostart(true) {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
                "--autostart-off" => {
                    if set_autostart(false) {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
                _ => show_panel(),
            };
        }
        show_panel()
    }

    fn bin_dir() -> Option<PathBuf> {
        let root = std::env::current_exe().ok()?.parent()?.to_path_buf();
        let sub = root.join("bin");
        if sub.join("YimaServer.exe").is_file() || sub.join("yima_tsf.dll").is_file() {
            Some(sub)
        } else {
            Some(root)
        }
    }

    fn server_exe() -> Option<PathBuf> {
        let p = bin_dir()?.join("YimaServer.exe");
        p.is_file().then_some(p)
    }

    fn config_exe() -> Option<PathBuf> {
        let p = bin_dir()?.join("YimaConfig.exe");
        p.is_file().then_some(p)
    }

    fn tsf_dll() -> Option<PathBuf> {
        let p = bin_dir()?.join("yima_tsf.dll");
        p.is_file().then_some(p)
    }

    fn is_tsf_registered() -> bool {
        let Some(expected) = tsf_dll() else {
            return false;
        };
        let Ok(key) = windows_registry::CLASSES_ROOT.open(CLSID_INPROC_KEY) else {
            return false;
        };
        let Ok(current) = key.get_string("") else {
            return false;
        };
        match (
            std::fs::canonicalize(Path::new(&current)),
            std::fs::canonicalize(&expected),
        ) {
            (Ok(a), Ok(b)) => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
            _ => current.eq_ignore_ascii_case(&expected.to_string_lossy()),
        }
    }

    fn is_autostart_enabled() -> bool {
        let Some(expected) = server_exe() else {
            return false;
        };
        let Ok(key) = windows_registry::CURRENT_USER.open(RUN_KEY) else {
            return false;
        };
        let Ok(val) = key.get_string(RUN_VALUE) else {
            return false;
        };
        let trimmed = val.trim().trim_matches('"');
        match (
            std::fs::canonicalize(Path::new(trimmed)),
            std::fs::canonicalize(&expected),
        ) {
            (Ok(a), Ok(b)) => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
            _ => trimmed.eq_ignore_ascii_case(&expected.to_string_lossy()),
        }
    }

    fn set_autostart(enable: bool) -> bool {
        let Ok(key) = windows_registry::CURRENT_USER.create(RUN_KEY) else {
            msg_err("无法写入当前用户的开机启动注册表项。");
            return false;
        };
        if enable {
            let Some(exe) = server_exe() else {
                msg_err("未找到 bin\\YimaServer.exe，无法设置开机自启。");
                return false;
            };
            let cmd = format!("\"{}\"", exe.display());
            key.set_string(RUN_VALUE, &cmd).is_ok()
        } else {
            let _ = key.remove_value(RUN_VALUE);
            true
        }
    }

    fn is_server_running() -> bool {
        let Ok(handle) = (unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, SERVER_MUTEX) })
        else {
            return false;
        };
        let _ = unsafe { CloseHandle(handle) };
        true
    }

    fn is_hook_mode_running() -> bool {
        let Ok(handle) = (unsafe {
            OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, SERVER_HOOK_MUTEX)
        }) else {
            return false;
        };
        let _ = unsafe { CloseHandle(handle) };
        true
    }

    fn start_hook_mode(show_guide: bool) -> bool {
        stop_server();
        std::thread::sleep(std::time::Duration::from_millis(250));
        let ok = run_server(&["--hook-mode"]);
        if ok && show_guide {
            msg_info(
                "已启动「免注册临时模式」（无需管理员权限，不写注册表）。\n\n\
                 • 请保持系统输入法为英文状态，即可直接中文打字；\n\
                 • 单击 Shift 切换中/英文；关闭服务即彻底退出不留痕迹；\n\
                 • 注：受 Windows 安全机制限制，此模式无法在管理员权限窗口中使用。",
            );
        } else if !ok {
            msg_err("启动免注册临时模式失败，请确认 bin\\YimaServer.exe 存在。");
        }
        ok
    }

    fn run_server(args: &[&str]) -> bool {
        let Some(exe) = server_exe() else {
            msg_err("未找到 bin\\YimaServer.exe，请确认便携包目录完整。");
            return false;
        };
        let mut cmd = Command::new(&exe);
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        cmd.args(args).spawn().is_ok()
    }

    fn run_server_wait(args: &[&str]) -> bool {
        let Some(exe) = server_exe() else {
            msg_err("未找到 bin\\YimaServer.exe，请确认便携包目录完整。");
            return false;
        };
        let mut cmd = Command::new(&exe);
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        cmd.args(args).status().is_ok_and(|s| s.success())
    }

    fn stop_server() {
        let _ = Command::new("taskkill")
            .args(["/F", "/IM", "YimaServer.exe"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }

    /// 停用并卸载输入法：
    /// 1) 弹窗确认后卸载 TSF 注册并停止 YimaServer / YimaConfig（默认不强杀用户其他程序）；
    /// 2) 如用户明确确认需要立即释放 DLL 锁，再关闭占用进程并重启资源管理器。
    fn unregister_and_release(show_dialog: bool) -> bool {
        if show_dialog {
            let confirm = HSTRING::from(
                "确定要停用并卸载逸码输入法吗？\n\n点击「是」将注销输入法并停止逸码后台服务（不会关闭您的其他应用）。",
            );
            let ans = unsafe {
                MessageBoxW(
                    None,
                    &confirm,
                    w!("yima"),
                    MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                )
            };
            if ans != IDYES {
                return false;
            }
        }
        let ok = run_server_wait(&["--unregister-portable"]);
        stop_server();
        let _ = Command::new("taskkill")
            .args(["/F", "/IM", "YimaConfig.exe"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        if show_dialog {
            let prompt = if ok {
                "已停用并卸载逸码输入法。\n\n如需立刻移动、更新或删除便携目录，是否强制关闭占用 yima_tsf.dll 的程序并重启 Windows 资源管理器？\n（警告：未保存的文档可能丢失；常规使用请选「否」，注销或重启后 DLL 会自动释放）"
            } else {
                "卸载命令返回异常，但已停止逸码后台。\n\n是否强制关闭占用 yima_tsf.dll 的程序并重启 Windows 资源管理器？"
            };
            let body = HSTRING::from(prompt);
            let force_release = unsafe {
                MessageBoxW(
                    None,
                    &body,
                    w!("yima"),
                    MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                )
            } == IDYES;
            if force_release {
                let closed = close_tsf_holders();
                restart_explorer();
                msg_info(&format!(
                    "已关闭 {closed} 个占用 yima_tsf.dll 的程序，并已重启 Windows 资源管理器。\n现在可安全移动、更新或删除便携目录。"
                ));
            }
        }
        ok
    }

    /// 找出加载了 `yima_tsf.dll` 的进程并关闭（跳过关键系统进程、explorer.exe 与自身）。
    fn close_tsf_holders() -> usize {
        const PROTECTED: &[&str] = &[
            "system",
            "smss.exe",
            "csrss.exe",
            "wininit.exe",
            "winlogon.exe",
            "services.exe",
            "lsass.exe",
            "svchost.exe",
            "dwm.exe",
            "sihost.exe",
            "ctfmon.exe",
            "conhost.exe",
            "explorer.exe",
            "yima.exe",
        ];
        let Ok(out) = Command::new("tasklist")
            .args(["/M", "yima_tsf.dll", "/FO", "CSV", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        else {
            return 0;
        };
        let self_pid = std::process::id();
        let text = String::from_utf8_lossy(&out.stdout);
        let mut closed = 0usize;
        for line in text.lines() {
            let parts: Vec<&str> = line.split("\",\"").collect();
            if parts.len() < 2 {
                continue;
            }
            let image = parts[0].trim_matches('"').to_ascii_lowercase();
            let Ok(pid) = parts[1].trim_matches('"').parse::<u32>() else {
                continue;
            };
            if pid == self_pid || PROTECTED.contains(&image.as_str()) {
                continue;
            }
            if Command::new("taskkill")
                .args(["/F", "/PID", &pid.to_string()])
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .is_ok_and(|s| s.success())
            {
                closed += 1;
            }
        }
        closed
    }

    /// 重启 Windows 资源管理器 (`explorer.exe`)，释放任务栏/桌面持有的 TSF DLL 句柄。
    fn restart_explorer() {
        let _ = Command::new("taskkill")
            .args(["/F", "/IM", "explorer.exe"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        std::thread::sleep(std::time::Duration::from_millis(400));
        let _ = Command::new("explorer.exe").spawn();
    }

    fn msg_info(text: &str) {
        let body = HSTRING::from(text);
        unsafe {
            MessageBoxW(None, &body, w!("yima"), MB_OK | MB_ICONINFORMATION);
        }
    }

    fn open_config() -> bool {
        let Some(exe) = config_exe() else {
            msg_err("未找到 bin\\YimaConfig.exe，请确认便携包目录完整。");
            return false;
        };
        let file = HSTRING::from(exe.as_os_str());
        let dir = exe.parent().map(|d| HSTRING::from(d.as_os_str()));
        let dir_ptr = dir.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
        let ret = unsafe {
            ShellExecuteW(None, w!("open"), &file, PCWSTR::null(), dir_ptr, SW_SHOWNORMAL)
        };
        if (ret.0 as isize) <= 32 {
            msg_err(&format!(
                "启动 bin\\YimaConfig.exe 失败（错误码 {}）。",
                ret.0 as isize
            ));
            return false;
        }
        true
    }

    fn msg_err(text: &str) {
        let body = HSTRING::from(text);
        unsafe {
            MessageBoxW(None, &body, w!("yima"), MB_OK | MB_ICONERROR);
        }
    }

    fn refresh_status() {
        let Some(ui) = UI.get() else {
            return;
        };
        let tsf_text = if is_tsf_registered() {
            "系统输入法 (TSF)：已注册启用"
        } else {
            "系统输入法 (TSF)：未注册（点击下方按钮启用）"
        };
        let srv_text = if is_server_running() {
            if is_hook_mode_running() {
                "后台服务 (YimaServer)：运行中（免注册临时模式）"
            } else {
                "后台服务 (YimaServer)：运行中"
            }
        } else {
            "后台服务 (YimaServer)：未运行"
        };
        unsafe {
            let _ = SetWindowTextW(HWND(ui.status_tsf as *mut _), &HSTRING::from(tsf_text));
            let _ = SetWindowTextW(HWND(ui.status_srv as *mut _), &HSTRING::from(srv_text));
            let checked = if is_autostart_enabled() { BST_CHECKED } else { 0 };
            SendMessageW(
                HWND(ui.chk_autostart as *mut _),
                BM_SETCHECK,
                Some(WPARAM(checked)),
                Some(LPARAM(0)),
            );
        }
    }

    fn make_font(height: i32, bold: bool) -> HFONT {
        unsafe {
            CreateFontW(
                height,
                0,
                0,
                0,
                if bold { FW_SEMIBOLD.0 as i32 } else { FW_NORMAL.0 as i32 },
                0,
                0,
                0,
                FONT_CHARSET(1),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                FONT_QUALITY(5),
                0,
                w!("Microsoft YaHei UI"),
            )
        }
    }

    fn set_font(hwnd: HWND, font: HFONT) {
        unsafe {
            SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        }
    }

    fn show_panel() -> ExitCode {
        let instance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
        let class_name = w!("YimaLauncherWindow");
        let icon = unsafe {
            LoadIconW(Some(instance.into()), PCWSTR(std::ptr::without_provenance::<u16>(1)))
        }
        .ok();

        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance.into(),
            hIcon: icon.unwrap_or_default(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as *mut _),
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassW(&wc) };

        let width = 410;
        let height = 358;
        let x = (unsafe { GetSystemMetrics(SM_CXSCREEN) } - width) / 2;
        let y = (unsafe { GetSystemMetrics(SM_CYSCREEN) } - height) / 2;

        let Ok(hwnd) = (unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("yima 便携版控制中心"),
                WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
                if x > 0 { x } else { CW_USEDEFAULT },
                if y > 0 { y } else { CW_USEDEFAULT },
                width,
                height,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }) else {
            return ExitCode::FAILURE;
        };

        if let Some(ico) = icon {
            unsafe {
                SendMessageW(hwnd, 0x0080, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(ico.0 as isize)));
                SendMessageW(hwnd, 0x0080, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(ico.0 as isize)));
            }
        }

        let title_font = make_font(-20, true);
        let body_font = make_font(-15, false);

        unsafe {
            if let Ok(lbl) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("yima 输入法便携版"),
                WS_CHILD | WS_VISIBLE,
                24,
                18,
                350,
                28,
                Some(hwnd),
                None,
                Some(instance.into()),
                None,
            ) {
                set_font(lbl, title_font);
            }

            let status_tsf = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("系统输入法 (TSF)：检测中…"),
                WS_CHILD | WS_VISIBLE,
                24,
                56,
                350,
                22,
                Some(hwnd),
                None,
                Some(instance.into()),
                None,
            )
            .unwrap_or_default();
            set_font(status_tsf, body_font);

            let status_srv = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("后台服务 (YimaServer)：检测中…"),
                WS_CHILD | WS_VISIBLE,
                24,
                82,
                350,
                22,
                Some(hwnd),
                None,
                Some(instance.into()),
                None,
            )
            .unwrap_or_default();
            set_font(status_srv, body_font);

            let chk_autostart = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                w!("系统启动时自动加载后台服务 (开机自启)"),
                WS_CHILD
                    | WS_VISIBLE
                    | WS_TABSTOP
                    | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
                24,
                276,
                350,
                24,
                Some(hwnd),
                Some(HMENU(ID_CHK_AUTOSTART as *mut _)),
                Some(instance.into()),
                None,
            )
            .unwrap_or_default();
            set_font(chk_autostart, body_font);

            let _ = UI.set(UiHandles {
                status_tsf: status_tsf.0 as isize,
                status_srv: status_srv.0 as isize,
                chk_autostart: chk_autostart.0 as isize,
            });

            let buttons = [
                ("启用并注册输入法", 24, 122, 168, 40, ID_BTN_REGISTER, true),
                ("打开设置 (YimaConfig)", 206, 122, 168, 40, ID_BTN_SETTINGS, false),
                ("启动 / 重启服务", 24, 174, 168, 40, ID_BTN_RESTART, false),
                ("停用并卸载输入法", 206, 174, 168, 40, ID_BTN_UNREGISTER, false),
                ("临时免注册模式（免管理员）", 24, 226, 350, 38, ID_BTN_HOOK_MODE, false),
            ];
            for (label, bx, by, bw, bh, id, primary) in buttons {
                let style = WS_CHILD
                    | WS_VISIBLE
                    | WS_TABSTOP
                    | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(if primary {
                        BS_DEFPUSHBUTTON as u32
                    } else {
                        BS_PUSHBUTTON as u32
                    });
                if let Ok(btn) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("BUTTON"),
                    &HSTRING::from(label),
                    style,
                    bx,
                    by,
                    bw,
                    bh,
                    Some(hwnd),
                    Some(HMENU(id as *mut _)),
                    Some(instance.into()),
                    None,
                ) {
                    set_font(btn, body_font);
                }
            }

            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetTimer(Some(hwnd), TIMER_REFRESH, 1500, None);
        }

        refresh_status();

        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        ExitCode::SUCCESS
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TIMER => {
                refresh_status();
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as isize;
                match id {
                    ID_BTN_REGISTER => {
                        std::thread::spawn(|| {
                            if run_server_wait(&["--register-portable", "--silent"]) {
                                let _ = run_server(&[]);
                                msg_info(
                                    "yima 便携版已注册启用。\n请按 Win + Space 切换到「yima」即可使用。",
                                );
                            } else {
                                let body = HSTRING::from(
                                    "无法完成系统输入法 (TSF) 注册（可能未授予管理员权限）。\n\n是否改用「免注册临时模式」直接启动输入法？（无需管理员、不写注册表，保持系统英文态即可打字）",
                                );
                                let fallback = unsafe {
                                    MessageBoxW(
                                        None,
                                        &body,
                                        w!("yima"),
                                        MB_YESNO | MB_ICONQUESTION,
                                    )
                                } == IDYES;
                                if fallback {
                                    let _ = start_hook_mode(true);
                                }
                            }
                        });
                    }
                    ID_BTN_HOOK_MODE => {
                        std::thread::spawn(|| {
                            let _ = start_hook_mode(true);
                        });
                    }
                    ID_BTN_SETTINGS => {
                        let _ = open_config();
                    }
                    ID_BTN_RESTART => {
                        std::thread::spawn(|| {
                            stop_server();
                            std::thread::sleep(std::time::Duration::from_millis(250));
                            let _ = run_server(&[]);
                        });
                    }
                    ID_BTN_UNREGISTER => {
                        std::thread::spawn(|| {
                            let _ = unregister_and_release(true);
                        });
                    }
                    ID_CHK_AUTOSTART => {
                        if let Some(ui) = UI.get() {
                            let state = unsafe {
                                SendMessageW(
                                    HWND(ui.chk_autostart as *mut _),
                                    BM_GETCHECK,
                                    Some(WPARAM(0)),
                                    Some(LPARAM(0)),
                                )
                            };
                            let _ = set_autostart(state.0 as usize == BST_CHECKED);
                        }
                    }
                    _ => {}
                }
                refresh_status();
                LRESULT(0)
            }
            WM_CLOSE => {
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    app::run()
}

#[cfg(not(windows))]
fn main() {}
