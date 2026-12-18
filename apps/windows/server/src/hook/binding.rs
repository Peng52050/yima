//! 前台窗口、焦点控件、线程和进程都须一致；焦点变化会使旧代次永久作废。

#[cfg(windows)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

#[cfg(windows)]
use windows::Win32::Foundation::HWND;
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GWL_STYLE, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW,
    GetWindowThreadProcessId,
};
#[cfg(windows)]
use yima_platform::protocol::SessionId;

#[cfg(windows)]
static GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FocusTarget {
    foreground: isize,

    control: isize,

    pub(crate) process: u32,

    thread: u32,
}

impl FocusTarget {
    #[cfg(windows)]
    pub(crate) fn current() -> Option<Self> {
        let foreground = unsafe { GetForegroundWindow() };
        if foreground.is_invalid() {
            return None;
        }
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(foreground, Some(&mut process)) };
        if thread == 0 || process == 0 {
            return None;
        }
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(thread, &mut info) }.is_err()
            || info.hwndFocus.is_invalid()
            || unsafe { GetForegroundWindow() } != foreground
        {
            return None;
        }
        Some(Self {
            foreground: foreground.0 as isize,
            control: info.hwndFocus.0 as isize,
            process,
            thread,
        })
    }

    #[cfg(windows)]
    pub(crate) fn is_focus_thread(self, thread: u32) -> bool {
        self.thread == thread
    }

    #[cfg(windows)]
    pub(crate) fn foreground(self) -> HWND {
        HWND(self.foreground as *mut std::ffi::c_void)
    }

    /// Hook 模式下通过控件样式 `ES_PASSWORD` (0x0020) 识别传统密码输入框。
    #[cfg(windows)]
    pub(crate) fn control_is_password(self) -> bool {
        const ES_PASSWORD_BIT: u32 = 0x0020;
        let hwnd = HWND(self.control as *mut std::ffi::c_void);
        !hwnd.is_invalid() && (unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32 & ES_PASSWORD_BIT) != 0
    }
}

pub(crate) fn is_password_manager_exe(app: Option<&str>) -> bool {
    let Some(name) = app else {
        return false;
    };
    let lower = name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "1password.exe"
            | "bitwarden.exe"
            | "keepass.exe"
            | "keepassxc.exe"
            | "lastpass.exe"
            | "dashlane.exe"
            | "enpass.exe"
            | "roboform.exe"
            | "protonpass.exe"
    )
}

/// 与一个 Windows 焦点代次绑定的 Hook 会话身份。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    target: FocusTarget,

    generation: u64,
}

impl Binding {
    #[cfg(windows)]
    pub(crate) fn bind(target: FocusTarget) -> Self {
        Self {
            target,
            generation: GENERATION.load(Ordering::Acquire),
        }
    }

    #[cfg(windows)]
    pub(crate) fn target(self) -> FocusTarget {
        self.target
    }

    #[cfg(windows)]
    pub(crate) fn session(self) -> SessionId {
        // TSF 管道的会话号从低位分配，Hook 使用独立号段。
        SessionId(self.session_number())
    }

    #[cfg(windows)]
    pub(crate) fn current(self) -> bool {
        let target = FocusTarget::current();
        self.matches(target, GENERATION.load(Ordering::Acquire))
    }

    fn session_number(self) -> u64 {
        0x484f_0000_0000_0000 | (self.generation & 0x0000_ffff_ffff_ffff)
    }

    fn matches(self, target: Option<FocusTarget>, generation: u64) -> bool {
        self.generation == generation && Some(self.target) == target
    }
}

#[cfg(windows)]
pub(crate) fn invalidate() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
}

/// 钩子请求进入 Router 前需要满足的焦点与时间条件。
#[derive(Debug, Clone, Copy)]
pub struct RequestGuard {
    binding: Binding,

    deadline: Instant,
}

impl RequestGuard {
    pub(crate) fn new(binding: Binding, deadline: Instant) -> Self {
        Self { binding, deadline }
    }

    #[cfg(windows)]
    pub(crate) fn current(self) -> bool {
        let target = FocusTarget::current();
        self.accepts(target, GENERATION.load(Ordering::Acquire), Instant::now())
    }

    fn accepts(self, target: Option<FocusTarget>, generation: u64, now: Instant) -> bool {
        self.binding.matches(target, generation) && now < self.deadline
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_rejects_new_window_control_and_aba_generation() {
        let target = FocusTarget {
            foreground: 10,
            control: 11,
            process: 12,
            thread: 13,
        };
        let binding = Binding {
            target,
            generation: 7,
        };
        assert!(binding.matches(Some(target), 7));
        assert!(!binding.matches(
            Some(FocusTarget {
                control: 14,
                ..target
            }),
            7
        ));
        assert!(!binding.matches(
            Some(FocusTarget {
                foreground: 15,
                ..target
            }),
            7
        ));
        assert!(!binding.matches(
            Some(FocusTarget {
                process: 16,
                ..target
            }),
            7
        ));
        assert!(!binding.matches(None, 7));
        assert!(!binding.matches(Some(target), 8));
        assert_ne!(
            binding.session_number(),
            Binding {
                generation: 8,
                ..binding
            }
            .session_number()
        );

        let deadline = Instant::now() + std::time::Duration::from_secs(1);
        let guard = RequestGuard::new(binding, deadline);
        let before = deadline - std::time::Duration::from_millis(1);
        assert!(guard.accepts(Some(target), 7, before));
        assert!(!guard.accepts(Some(target), 7, deadline));
        assert!(!guard.accepts(Some(target), 8, before));
    }
}
