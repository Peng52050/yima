//! 无管理员权限「临时免注册模式」前端：
//! 在 `YimaServer.exe --hook-mode` 下启动一个独立的 Win32 `WH_KEYBOARD_LL` 低级键盘钩子线程，
//! 直接通过 `Work::Client(ClientMessage, reply_tx)` 对接现有 `Router`，复用全部词库、方案、语言模型与候选窗，
//! 并使用 `SendInput(KEYEVENTF_UNICODE)` + `dwExtraInfo` 防重入完成文本上屏。

pub(crate) mod binding;

pub use self::binding::{Binding, RequestGuard};
use self::binding::{FocusTarget, invalidate};

use std::cell::RefCell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT,
    WPARAM,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY, VK_CAPITAL, VK_CONTROL, VK_LCONTROL, VK_LSHIFT,
    VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, EVENT_OBJECT_FOCUS, EVENT_SYSTEM_FOREGROUND, GUITHREADINFO,
    GetCursorPos, GetGUIThreadInfo, GetMessageW, GetWindowThreadProcessId, HHOOK, KBDLLHOOKSTRUCT,
    KillTimer, LLKHF_INJECTED, MSG, SetTimer, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WINEVENT_OUTOFCONTEXT, WM_KEYDOWN, WM_KEYUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
};
use windows::core::{PWSTR, w};

use yima_platform::KeyCombo;
use yima_platform::protocol::{
    ClientMessage, KeyEvent, KeyModifiers, KeyOutcome, ScreenRect, ServerMessage,
};

use crate::dispatch::RouterConfig;
use crate::ipc::Work;

/// 标记本进程通过 `SendInput` 注入的 Unicode 事件，钩子回调识别后立即放行，防止重入死循环。
const YIMA_INJECTED_EXTRA_INFO: usize = 0x5949_4D41_484F_4F4B;

/// Router 回复超时上限：必须远低于 Windows 默认 `LowLevelHooksTimeout`（约 300ms），超时直接放行。
const ROUTER_TIMEOUT: Duration = Duration::from_millis(120);

/// 定时器间隔（毫秒）：用于拉取鼠标点选上屏、检测前台切窗、保持状态条活跃与同步中英状态。
const HOOK_TIMER_MS: u32 = 60;

static STOPPING: AtomicBool = AtomicBool::new(false);

pub fn begin_shutdown() {
    STOPPING.store(true, Ordering::Release);
    invalidate();
}

fn stopping() -> bool {
    STOPPING.load(Ordering::Acquire)
}

struct HookMutex(HANDLE);

impl HookMutex {
    fn acquire() -> Option<Self> {
        let Ok(handle) = (unsafe { CreateMutexW(None, false, w!("Local\\YimaServerHook")) }) else {
            return None;
        };
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let _ = unsafe { CloseHandle(handle) };
            return None;
        }
        Some(Self(handle))
    }
}

impl Drop for HookMutex {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

/// 从 `RouterConfig` 同步给 `--hook-mode` 钩子线程的快捷键与切换开关快照。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookShortcuts {
    pub shift_switch_mode: bool,
    pub shift_quick_select: bool,
    pub switch_scheme: Option<KeyCombo>,
    pub toggle_status_bar: Option<KeyCombo>,
    pub toggle_traditional: Option<KeyCombo>,
    pub toggle_punctuation: Option<KeyCombo>,
    pub translate_panel: KeyCombo,
    pub single_chars: Option<KeyCombo>,
    pub next_word: Option<KeyCombo>,
    pub charset_filter: Option<KeyCombo>,
    pub sequence_forward: Option<KeyCombo>,
    pub sequence_backward: Option<KeyCombo>,
    pub sequence_reset: Option<KeyCombo>,
    pub sequence_pin: Option<KeyCombo>,
    pub commit_make_word: Option<KeyCombo>,
    pub delete_user_code_word: Option<KeyCombo>,
    pub toggle_ding_mode: Option<KeyCombo>,
    pub toggle_tips: Option<KeyCombo>,
    pub pronounce: Option<KeyCombo>,
    pub predict: Option<KeyCombo>,
    pub pick_char: Option<KeyCombo>,
    pub translation_keys: (KeyModifiers, KeyModifiers),
    pub aux_code_key: char,
    pub syllable_jump: bool,
    pub zhuyin: bool,
}

impl Default for HookShortcuts {
    fn default() -> Self {
        Self::from_config(&RouterConfig::default())
    }
}

impl HookShortcuts {
    pub fn from_router(router: &crate::dispatch::Router) -> Self {
        Self {
            toggle_ding_mode: router.ding_toggle_shortcut(),
            ..Self::from_config(router.config())
        }
    }

    pub fn from_config(config: &RouterConfig) -> Self {
        Self {
            shift_switch_mode: config.switch_mode.shift,
            shift_quick_select: config.shift_quick_select,
            switch_scheme: config.switch_scheme,
            toggle_status_bar: config.toggle_status_bar,
            toggle_traditional: config.toggle_traditional,
            toggle_punctuation: config.toggle_punctuation,
            translate_panel: config.translate_panel,
            single_chars: config.single_chars,
            next_word: config.next_word,
            charset_filter: config.charset_filter,
            sequence_forward: config.sequence_forward,
            sequence_backward: config.sequence_backward,
            sequence_reset: config.sequence_reset,
            sequence_pin: config.sequence_pin,
            commit_make_word: config.commit_make_word,
            delete_user_code_word: config.delete_user_code_word,
            toggle_ding_mode: None,
            toggle_tips: config.super_tips.toggle_shortcut,
            pronounce: config.pronounce,
            predict: config.cloud_enabled.then_some(config.predict),
            pick_char: config.pick_char,
            translation_keys: config.translation_keys,
            aux_code_key: config.aux_code_key,
            syllable_jump: config.syllable_jump,
            zhuyin: config.zhuyin,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShiftTapAction {
    QuickSelect(u32),
    ToggleMode,
}

/// 跟踪单纯按下并抬起左/右 `Shift` 的状态机，用于切换中英文或组句态二三选。
#[derive(Debug, Default)]
pub(crate) struct ShiftTapTracker {
    pending_vk: Option<u32>,
}

impl ShiftTapTracker {
    pub(crate) fn on_key_down(&mut self, vk: u32, has_command_key: bool) {
        if has_command_key || !is_shift_vk(vk) {
            // 组合其他任何键按下或已按住 Ctrl/Alt/Win 即取消 Shift 单击判定
            self.pending_vk = None;
            return;
        }
        match self.pending_vk {
            None => self.pending_vk = Some(vk),
            Some(prev) if prev == vk => {}
            Some(_) => self.pending_vk = None,
        }
    }

    pub(crate) fn on_key_up(&mut self, vk: u32) -> Option<u32> {
        if !is_shift_vk(vk) {
            return None;
        }
        let matched = self.pending_vk.filter(|&pending| {
            pending == vk || pending == u32::from(VK_SHIFT.0) || vk == u32::from(VK_SHIFT.0)
        });
        self.pending_vk = None;
        matched.map(|pending| {
            if vk == u32::from(VK_SHIFT.0) {
                pending
            } else {
                vk
            }
        })
    }

    pub(crate) fn cancel(&mut self) {
        self.pending_vk = None;
    }
}

pub(crate) fn resolve_shift_tap_action(
    tapped_vk: u32,
    composing: bool,
    shortcuts: &HookShortcuts,
) -> Option<ShiftTapAction> {
    if composing && shortcuts.shift_quick_select && matches!(tapped_vk, 0xA0 | 0xA1) {
        Some(ShiftTapAction::QuickSelect(tapped_vk))
    } else if shortcuts.shift_switch_mode {
        Some(ShiftTapAction::ToggleMode)
    } else {
        None
    }
}

fn is_shift_vk(vk: u32) -> bool {
    vk == u32::from(VK_SHIFT.0) || vk == u32::from(VK_LSHIFT.0) || vk == u32::from(VK_RSHIFT.0)
}

fn is_modifier_vk(vk: u32) -> bool {
    is_shift_vk(vk)
        || vk == u32::from(VK_CONTROL.0)
        || vk == u32::from(VK_LCONTROL.0)
        || vk == u32::from(VK_RCONTROL.0)
        || vk == u32::from(VK_MENU.0)
        || vk == u32::from(VK_RMENU.0)
        || vk == 0xA4 // VK_LMENU
        || vk == u32::from(VK_LWIN.0)
        || vk == u32::from(VK_RWIN.0)
        || vk == u32::from(VK_CAPITAL.0)
}

/// 将虚拟键码结合 `Shift` 与 `Caps Lock` 状态解析为字符（美式布局主区 + 小键盘数字运算符）。
pub(crate) fn vk_to_char(vk: u32, shift: bool, caps: bool) -> Option<char> {
    if (0x41..=0x5A).contains(&vk) {
        let lower = (b'a' + (vk - 0x41) as u8) as char;
        return Some(if shift != caps {
            lower.to_ascii_uppercase()
        } else {
            lower
        });
    }
    if (0x30..=0x39).contains(&vk) {
        const NORMAL: [char; 10] = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];
        const SHIFTED: [char; 10] = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];
        let idx = (vk - 0x30) as usize;
        return Some(if shift { SHIFTED[idx] } else { NORMAL[idx] });
    }
    if vk == 0x20 {
        return Some(' ');
    }
    if (0x60..=0x69).contains(&vk) {
        return Some((b'0' + (vk - 0x60) as u8) as char);
    }
    match vk {
        0x6A => Some('*'),
        0x6B => Some('+'),
        0x6D => Some('-'),
        0x6E => Some('.'),
        0x6F => Some('/'),
        0xBA => Some(if shift { ':' } else { ';' }),
        0xBB => Some(if shift { '+' } else { '=' }),
        0xBC => Some(if shift { '<' } else { ',' }),
        0xBD => Some(if shift { '_' } else { '-' }),
        0xBE => Some(if shift { '>' } else { '.' }),
        0xBF => Some(if shift { '?' } else { '/' }),
        0xC0 => Some(if shift { '~' } else { '`' }),
        0xDB => Some(if shift { '{' } else { '[' }),
        0xDC => Some(if shift { '|' } else { '\\' }),
        0xDD => Some(if shift { '}' } else { ']' }),
        0xDE => Some(if shift { '"' } else { '\'' }),
        _ => None,
    }
}

fn combo_matches(combo: KeyCombo, vk: u32, modifiers: KeyModifiers) -> bool {
    vk == combo.virtual_key() && modifiers.chord() == KeyModifiers::from(combo.modifiers)
}

fn ctrl_only(modifiers: KeyModifiers) -> bool {
    let chord = modifiers.chord();
    chord.ctrl && !chord.shift && !chord.alt && !chord.win
}

fn ctrl_without_alt_win(modifiers: KeyModifiers) -> bool {
    let chord = modifiers.chord();
    chord.ctrl && !chord.alt && !chord.win
}

/// 判定该按键事件是否应送入 `Router`（非组句英文/未绑定系统组合键/空闲功能键一律直通放行）。
pub(crate) fn should_forward_to_router(
    vk: u32,
    modifiers: KeyModifiers,
    composing: bool,
    syllable_jump_mask: u32,
    panel_text_box: bool,
    shortcuts: &HookShortcuts,
) -> bool {
    if is_modifier_vk(vk) {
        return false;
    }
    if modifiers.has_command_key() {
        let global_hit = [
            shortcuts.switch_scheme,
            shortcuts.toggle_status_bar,
            shortcuts.toggle_traditional,
            shortcuts.toggle_punctuation,
        ]
        .into_iter()
        .flatten()
        .any(|combo| combo_matches(combo, vk, modifiers))
            || (!modifiers.english_mode
                && shortcuts
                    .toggle_ding_mode
                    .is_some_and(|combo| combo_matches(combo, vk, modifiers)))
            || (!composing && combo_matches(shortcuts.translate_panel, vk, modifiers))
            || (shortcuts.zhuyin
                && !modifiers.caps
                && !modifiers.english_mode
                && ctrl_only(modifiers)
                && matches!(vk, 0xBC | 0xBE | 0xBA | 0xBF | 0xDE | 0xBD));
        if global_hit {
            return true;
        }
        if !composing {
            return false;
        }
        let composing_combo_hit = [
            shortcuts.single_chars,
            shortcuts.next_word,
            shortcuts.charset_filter,
            shortcuts.sequence_forward,
            shortcuts.sequence_backward,
            shortcuts.sequence_reset,
            shortcuts.sequence_pin,
            shortcuts.commit_make_word,
            shortcuts.delete_user_code_word,
            shortcuts.toggle_tips,
            shortcuts.pronounce,
            shortcuts.predict,
        ]
        .into_iter()
        .flatten()
        .any(|combo| combo_matches(combo, vk, modifiers));
        if composing_combo_hit {
            return true;
        }
        if shortcuts.pick_char.is_some_and(|combo| {
            let plain: KeyModifiers = combo.modifiers.into();
            let shifted = KeyModifiers {
                shift: true,
                ..plain
            };
            vk == combo.virtual_key()
                && (modifiers.chord() == plain || modifiers.chord() == shifted)
        }) {
            return true;
        }
        let chord = modifiers.chord();
        if matches!(vk, 0x30..=0x39)
            && chord != KeyModifiers::default()
            && (chord == shortcuts.translation_keys.0 || chord == shortcuts.translation_keys.1)
        {
            return true;
        }
        if ctrl_without_alt_win(modifiers)
            && vk_to_char(vk, modifiers.shift, modifiers.caps) == Some(shortcuts.aux_code_key)
        {
            return true;
        }
        if ctrl_only(modifiers) && matches!(vk, 0x08 | 0x25 | 0x27) {
            return true;
        }
        if panel_text_box && ctrl_only(modifiers) && vk == 0x41 {
            return true;
        }
        if shortcuts.syllable_jump
            && ctrl_only(modifiers)
            && (0x41..=0x5A).contains(&vk)
            && (syllable_jump_mask & (1u32 << (vk - 0x41))) != 0
        {
            return true;
        }
        return false;
    }
    if composing {
        return true;
    }
    if modifiers.english_mode {
        return false;
    }
    matches!(vk, 0x41..=0x5A | 0x30..=0x39 | 0xBA..=0xC0 | 0xDB..=0xDE)
}

struct HookRuntime {
    work_tx: Sender<Work>,
    inject_tx: Sender<PendingCommit>,
    english_mode: bool,
    composing: bool,
    syllable_jump_mask: u32,
    panel_text_box: bool,
    shortcuts: HookShortcuts,
    shift_tap: ShiftTapTracker,
    binding: Option<Binding>,
    last_sync: Instant,
    self_pid: u32,
}

impl HookRuntime {
    fn clear_composition_state(&mut self) {
        self.composing = false;
        self.syllable_jump_mask = 0;
        self.panel_text_box = false;
    }

    fn retire(&mut self) {
        if let Some(binding) = self.binding.take() {
            invalidate();
            let (reply, _) = mpsc::channel();
            let _ = self.work_tx.send(Work::Client(
                ClientMessage::CloseSession {
                    session: binding.session(),
                },
                reply,
            ));
        }
        self.clear_composition_state();
        self.shift_tap.cancel();
    }

    fn refresh(&mut self) -> Option<Binding> {
        if let Some(binding) = self.binding
            && binding.current()
        {
            return Some(binding);
        }
        self.retire();
        let target = FocusTarget::current()?;
        if target.process == self.self_pid {
            return None;
        }
        let binding = Binding::bind(target);
        let app = foreground_exe_name(target.foreground());
        self.work_tx.send(Work::HookOpen(binding, app)).ok()?;
        self.binding = Some(binding);
        Some(binding)
    }

    fn request(&mut self, binding: Binding, message: ClientMessage) -> Option<ServerMessage> {
        let deadline = Instant::now() + ROUTER_TIMEOUT;
        let (reply_tx, reply_rx) = mpsc::channel();
        let guard = RequestGuard::new(binding, deadline);
        if self
            .work_tx
            .send(Work::HookClient(message, guard, reply_tx))
            .is_err()
        {
            self.retire();
            return None;
        }
        if let Ok(Some(mut response)) =
            reply_rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            && guard.current()
            && *response.session_mut() == binding.session()
        {
            return Some(response);
        }
        // Router 若已经开始处理旧键，放行本次按键后作废整段旧组句。
        self.retire();
        None
    }

    fn notify(&self, binding: Binding, message: ClientMessage) {
        let (reply, _) = mpsc::channel();
        let guard = RequestGuard::new(binding, Instant::now() + ROUTER_TIMEOUT);
        let _ = self.work_tx.send(Work::HookClient(message, guard, reply));
    }

    fn queue_commit(&self, binding: Binding, text: String) {
        let _ = self.inject_tx.send(PendingCommit { binding, text });
    }
}

thread_local! {
    static HOOK_STATE: RefCell<Option<HookRuntime>> = const { RefCell::new(None) };
}

/// 启动无管理员权限免注册键盘钩子前端（独立后台线程 + 独立文本注入线程）。
pub fn spawn(work_tx: Sender<Work>, shortcuts: HookShortcuts) -> std::io::Result<Receiver<()>> {
    let (ready, startup) = mpsc::channel();
    let (inject_tx, inject_rx) = mpsc::channel::<PendingCommit>();
    std::thread::Builder::new()
        .name("yima-hook-inject".to_owned())
        .spawn(move || injector_loop(inject_rx))?;

    std::thread::Builder::new()
        .name("yima-hook-ll".to_owned())
        .spawn(move || hook_thread(work_tx, inject_tx, shortcuts, ready))?;
    Ok(startup)
}

struct PendingCommit {
    binding: Binding,

    text: String,
}

fn injector_loop(rx: Receiver<PendingCommit>) {
    while let Ok(PendingCommit { binding, text }) = rx.recv() {
        inject_unicode(binding, &text);
    }
}

fn inject_unicode(binding: Binding, text: &str) {
    if text.is_empty() {
        return;
    }
    let mut inputs = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: YIMA_INJECTED_EXTRA_INFO,
                },
            },
        });
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: YIMA_INJECTED_EXTRA_INFO,
                },
            },
        });
    }
    // SendInput 没有目标 HWND 参数，尽可能贴近提交重新核对窗口、控件与代次。
    if !inputs.is_empty() && !stopping() && binding.current() {
        unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    }
}

fn sync_hook_shortcuts(work_tx: &Sender<Work>) -> Option<HookShortcuts> {
    let (reply_tx, reply_rx) = mpsc::channel();
    if work_tx.send(Work::HookSync(reply_tx)).is_err() {
        return None;
    }
    reply_rx.recv_timeout(ROUTER_TIMEOUT).ok()
}

fn hook_thread(
    work_tx: Sender<Work>,
    inject_tx: Sender<PendingCommit>,
    shortcuts: HookShortcuts,
    ready: Sender<()>,
) {
    let Some(_mutex) = HookMutex::acquire() else {
        tracing::warn!("Hook 互斥体已被占用，跳过重复挂载");
        return;
    };

    let Some(_focus_events) = FocusEvents::install() else {
        tracing::warn!("Hook focus notifications unavailable; leaving native input active");
        return;
    };

    HOOK_STATE.with(|slot| {
        *slot.borrow_mut() = Some(HookRuntime {
            work_tx,
            inject_tx,
            english_mode: false,
            composing: false,
            syllable_jump_mask: 0,
            panel_text_box: false,
            shortcuts,
            shift_tap: ShiftTapTracker::default(),
            binding: None,
            last_sync: Instant::now(),
            self_pid: std::process::id(),
        });
    });

    let Ok(hook) =
        (unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), None, 0) })
    else {
        tracing::error!("安装 WH_KEYBOARD_LL 低级键盘钩子失败");
        HOOK_STATE.with(|slot| *slot.borrow_mut() = None);
        return;
    };
    let timer = unsafe { SetTimer(None, 0, HOOK_TIMER_MS, None) };
    if timer == 0 || ready.send(()).is_err() {
        if timer != 0 {
            let _ = unsafe { KillTimer(None, timer) };
        }
        let _ = unsafe { UnhookWindowsHookEx(HHOOK(hook.0)) };
        HOOK_STATE.with(|slot| *slot.borrow_mut() = None);
        return;
    }
    tracing::info!("已启用无管理员权限临时免注册模式（WH_KEYBOARD_LL）");

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_TIMER {
                on_hook_timer();
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if timer != 0 {
            let _ = KillTimer(None, timer);
        }
        let _ = UnhookWindowsHookEx(HHOOK(hook.0));
    }

    HOOK_STATE.with(|slot| {
        if let Some(mut runtime) = slot.borrow_mut().take() {
            runtime.retire();
        }
    });
    tracing::info!("WH_KEYBOARD_LL 低级键盘钩子已卸载");
}

struct FocusEvents([HWINEVENTHOOK; 2]);

impl FocusEvents {
    fn install() -> Option<Self> {
        let hooks = Self(
            [EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_FOCUS].map(|event| unsafe {
                SetWinEventHook(
                    event,
                    event,
                    None,
                    Some(focus_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            }),
        );
        hooks
            .0
            .iter()
            .all(|hook| !hook.is_invalid())
            .then_some(hooks)
    }
}

impl Drop for FocusEvents {
    fn drop(&mut self) {
        for hook in self.0 {
            if !hook.is_invalid() {
                let _ = unsafe { UnhookWinEvent(hook) };
            }
        }
    }
}

unsafe extern "system" fn focus_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _event_time: u32,
) {
    // 后台应用的可访问性焦点事件不能影响当前组句。
    if event == EVENT_SYSTEM_FOREGROUND
        || (event == EVENT_OBJECT_FOCUS
            && !hwnd.is_invalid()
            && FocusTarget::current().is_some_and(|target| {
                let thread = unsafe { GetWindowThreadProcessId(hwnd, None) };
                target.is_focus_thread(thread)
            }))
    {
        invalidate();
    }
}

fn apply_key_result(rt: &mut HookRuntime, binding: Binding, reply: ServerMessage) -> bool {
    match reply {
        ServerMessage::KeyResult {
            outcome,
            commit,
            frame,
            english,
            ..
        } => {
            if let Some(en) = english {
                rt.english_mode = en;
            }
            rt.composing = !frame.is_empty();
            rt.syllable_jump_mask = frame.syllable_jump_mask;
            rt.panel_text_box = frame.panel_text_box;
            if let Some(text) = commit {
                rt.queue_commit(binding, text);
            }
            if rt.composing {
                let rect = fast_caret_screen_rect(binding.target().foreground());
                rt.notify(
                    binding,
                    ClientMessage::PositionCandidates {
                        session: binding.session(),
                        rect,
                    },
                );
            }
            outcome == KeyOutcome::Consumed
        }
        _ => false,
    }
}

unsafe extern "system" fn low_level_keyboard_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if stopping() {
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }
    if code < 0 {
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }
    let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
    if kb.dwExtraInfo == YIMA_INJECTED_EXTRA_INFO || (kb.flags.0 & LLKHF_INJECTED.0) != 0 {
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }

    let msg = wparam.0 as u32;
    let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    if !is_down && !is_up {
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }

    let consume = HOOK_STATE.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(rt) = guard.as_mut() else {
            return false;
        };
        let Some(binding) = rt.refresh() else {
            return false;
        };
        let vk = kb.vkCode;
        if is_up {
            if let Some(tapped_vk) = rt.shift_tap.on_key_up(vk) {
                match resolve_shift_tap_action(tapped_vk, rt.composing, &rt.shortcuts) {
                    Some(ShiftTapAction::QuickSelect(shift_vk)) => {
                        let mut modifiers = current_modifiers(rt.english_mode);
                        modifiers.shift = false;
                        if !modifiers.has_command_key() {
                            let event = KeyEvent::new(shift_vk, None, modifiers);
                            if let Some(reply) = rt.request(
                                binding,
                                ClientMessage::Key {
                                    session: binding.session(),
                                    event,
                                },
                            ) {
                                let _ = apply_key_result(rt, binding, reply);
                            }
                        }
                    }
                    Some(ShiftTapAction::ToggleMode) => {
                        rt.english_mode = !rt.english_mode;
                        if rt.english_mode && rt.composing {
                            if let Some(ServerMessage::Committed { text: Some(t), .. }) = rt
                                .request(
                                    binding,
                                    ClientMessage::Commit {
                                        session: binding.session(),
                                    },
                                )
                            {
                                rt.queue_commit(binding, t);
                            }
                            rt.clear_composition_state();
                        }
                        rt.notify(
                            binding,
                            ClientMessage::ModeChanged {
                                session: binding.session(),
                                english: rt.english_mode,
                                vietnamese: false,
                            },
                        );
                    }
                    None => {}
                }
            }
            return false;
        }

        // KeyDown 分支
        let modifiers = current_modifiers(rt.english_mode);
        rt.shift_tap.on_key_down(vk, modifiers.has_command_key());
        if !should_forward_to_router(
            vk,
            modifiers,
            rt.composing,
            rt.syllable_jump_mask,
            rt.panel_text_box,
            &rt.shortcuts,
        ) {
            return false;
        }

        let switch_scheme_hit = rt
            .shortcuts
            .switch_scheme
            .is_some_and(|combo| combo_matches(combo, vk, modifiers));
        let character = vk_to_char(vk, modifiers.shift, modifiers.caps);
        let event = KeyEvent::new(vk, character, modifiers);
        let Some(reply) = rt.request(
            binding,
            ClientMessage::Key {
                session: binding.session(),
                event,
            },
        ) else {
            return false;
        };
        let consumed = apply_key_result(rt, binding, reply);
        if consumed
            && switch_scheme_hit
            && let Some(shortcuts) = sync_hook_shortcuts(&rt.work_tx)
        {
            rt.shortcuts = shortcuts;
        }
        consumed
    });

    if consume {
        LRESULT(1)
    } else {
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }
}

fn on_hook_timer() {
    if stopping() {
        return;
    }
    HOOK_STATE.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(rt) = guard.as_mut() else {
            return;
        };
        let Some(binding) = rt.refresh() else {
            return;
        };

        if rt.composing {
            if let Some(ServerMessage::Update { frame, commit, .. }) = rt.request(
                binding,
                ClientMessage::Poll {
                    session: binding.session(),
                },
            ) {
                if let Some(text) = commit {
                    rt.queue_commit(binding, text);
                }
                rt.composing = !frame.is_empty();
                rt.syllable_jump_mask = frame.syllable_jump_mask;
                rt.panel_text_box = frame.panel_text_box;
            }
        } else if rt.last_sync.elapsed() >= Duration::from_millis(300) {
            rt.last_sync = Instant::now();
            if let Some(ServerMessage::ModeSync {
                english: Some(en), ..
            }) = rt.request(
                binding,
                ClientMessage::SyncMode {
                    session: binding.session(),
                },
            ) {
                rt.english_mode = en;
            }
            if let Some(shortcuts) = sync_hook_shortcuts(&rt.work_tx) {
                rt.shortcuts = shortcuts;
            }
        }
    });
}

fn current_modifiers(english_mode: bool) -> KeyModifiers {
    let down = |vk: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(vk.0)) } < 0;
    let toggled = |vk: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(vk.0)) } & 1 != 0;
    KeyModifiers {
        ctrl: down(VK_CONTROL) || down(VK_LCONTROL) || down(VK_RCONTROL),
        shift: down(VK_SHIFT) || down(VK_LSHIFT) || down(VK_RSHIFT),
        alt: down(VK_MENU) || down(VK_RMENU) || unsafe { GetAsyncKeyState(0xA4) } < 0,
        win: down(VK_LWIN) || down(VK_RWIN),
        caps: toggled(VK_CAPITAL),
        english_mode,
        vietnamese_mode: false,
    }
}

fn foreground_exe_name(hwnd: HWND) -> Option<String> {
    if hwnd.is_invalid() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    let Ok(proc) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return None;
    };
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            proc,
            windows::Win32::System::Threading::PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok();
    let _ = unsafe { CloseHandle(proc) };
    if !ok || len == 0 {
        return None;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&path)
        .file_name()
        .and_then(|n| n.to_str())
        .map(ToOwned::to_owned)
}

/// 仅用快速的 `GetGUIThreadInfo` 取光标矩形，拿不到回落鼠标位置，严禁在钩子线程做跨进程 UIA。
fn fast_caret_screen_rect(hwnd: HWND) -> ScreenRect {
    if !hwnd.is_invalid() {
        let tid = unsafe { GetWindowThreadProcessId(hwnd, None) };
        if tid != 0 {
            let mut info = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetGUIThreadInfo(tid, &mut info) }.is_ok()
                && !info.hwndCaret.is_invalid()
                && (info.rcCaret.bottom > info.rcCaret.top
                    || info.rcCaret.right > info.rcCaret.left)
            {
                let mut tl = POINT {
                    x: info.rcCaret.left,
                    y: info.rcCaret.top,
                };
                let mut br = POINT {
                    x: info.rcCaret.right.max(info.rcCaret.left + 1),
                    y: info.rcCaret.bottom.max(info.rcCaret.top + 20),
                };
                if unsafe { ClientToScreen(info.hwndCaret, &mut tl) }.as_bool()
                    && unsafe { ClientToScreen(info.hwndCaret, &mut br) }.as_bool()
                {
                    return ScreenRect {
                        left: tl.x,
                        top: tl.y,
                        right: br.x,
                        bottom: br.y,
                    };
                }
            }
            // 次级兜底：对齐前景窗口矩形左上附近偏移
            let mut win_rect = RECT::default();
            if unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut win_rect)
            }
            .is_ok()
            {
                let mut pt = POINT::default();
                if unsafe { GetCursorPos(&mut pt) }.is_ok()
                    && pt.x >= win_rect.left
                    && pt.x <= win_rect.right
                    && pt.y >= win_rect.top
                    && pt.y <= win_rect.bottom
                {
                    return ScreenRect {
                        left: pt.x,
                        top: pt.y,
                        right: pt.x + 1,
                        bottom: pt.y + 24,
                    };
                }
                return ScreenRect {
                    left: win_rect.left + 40,
                    top: win_rect.top + 80,
                    right: win_rect.left + 41,
                    bottom: win_rect.top + 104,
                };
            }
        }
    }
    let mut pt = POINT::default();
    let _ = unsafe { GetCursorPos(&mut pt) };
    ScreenRect {
        left: pt.x,
        top: pt.y,
        right: pt.x + 1,
        bottom: pt.y + 24,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vk_to_char_maps_letters_digits_and_punctuation() {
        assert_eq!(vk_to_char(0x41, false, false), Some('a'));
        assert_eq!(vk_to_char(0x41, true, false), Some('A'));
        assert_eq!(vk_to_char(0x41, false, true), Some('A'));
        assert_eq!(vk_to_char(0x41, true, true), Some('a'));

        assert_eq!(vk_to_char(0x31, false, false), Some('1'));
        assert_eq!(vk_to_char(0x31, true, false), Some('!'));
        assert_eq!(vk_to_char(0x30, true, false), Some(')'));

        assert_eq!(vk_to_char(0xBA, false, false), Some(';'));
        assert_eq!(vk_to_char(0xBA, true, false), Some(':'));
        assert_eq!(vk_to_char(0xBF, false, false), Some('/'));
        assert_eq!(vk_to_char(0xC0, false, false), Some('`'));
        assert_eq!(vk_to_char(0x0D, false, false), None);
    }

    #[test]
    fn shift_tap_tracker_triggers_only_on_pure_shift_tap() {
        let mut tracker = ShiftTapTracker::default();
        tracker.on_key_down(0xA0, false); // LSHIFT
        assert_eq!(tracker.on_key_up(0xA0), Some(0xA0));

        tracker.on_key_down(0xA1, false); // RSHIFT
        tracker.on_key_down(0x41, false); // 'A'
        assert_eq!(tracker.on_key_up(0xA1), None);

        // Ctrl+Shift or Shift+Ctrl must not trigger pure Shift tap
        tracker.on_key_down(0xA0, true);
        assert_eq!(tracker.on_key_up(0xA0), None);

        tracker.on_key_down(0xA0, false);
        tracker.on_key_down(0xA2, true); // LCONTROL
        assert_eq!(tracker.on_key_up(0xA0), None);
    }

    #[test]
    fn shift_tap_action_routes_quick_select_when_composing_and_toggle_otherwise() {
        let mut shortcuts = HookShortcuts::default();
        assert_eq!(
            resolve_shift_tap_action(0xA0, true, &shortcuts),
            Some(ShiftTapAction::ToggleMode)
        );

        shortcuts.shift_quick_select = true;
        assert_eq!(
            resolve_shift_tap_action(0xA0, true, &shortcuts),
            Some(ShiftTapAction::QuickSelect(0xA0))
        );
        assert_eq!(
            resolve_shift_tap_action(0xA1, true, &shortcuts),
            Some(ShiftTapAction::QuickSelect(0xA1))
        );
        // Non-composing keeps Shift Chinese/English toggle even when shift_quick_select is on
        assert_eq!(
            resolve_shift_tap_action(0xA0, false, &shortcuts),
            Some(ShiftTapAction::ToggleMode)
        );
    }

    #[test]
    fn make_word_shortcut_reaches_router_only_when_composing() {
        let shortcuts = HookShortcuts::default();
        let modified = KeyModifiers {
            shift: true,
            ..KeyModifiers::default()
        };
        assert!(should_forward_to_router(
            0x20, modified, true, 0, false, &shortcuts
        ));
        assert!(!should_forward_to_router(
            0x20, modified, false, 0, false, &shortcuts
        ));
    }

    #[test]
    fn forwarding_rules_respect_mode_and_modifiers() {
        let shortcuts = HookShortcuts::default();
        let zh = KeyModifiers::default();
        let en = KeyModifiers {
            english_mode: true,
            ..Default::default()
        };
        let ctrl = KeyModifiers {
            ctrl: true,
            ..Default::default()
        };
        let ctrl_shift = KeyModifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        let ctrl_alt = KeyModifiers {
            ctrl: true,
            alt: true,
            ..Default::default()
        };

        assert!(!should_forward_to_router(
            0x41, en, false, 0, false, &shortcuts
        ));
        assert!(!should_forward_to_router(
            0x41, ctrl, true, 0, false, &shortcuts
        ));
        assert!(should_forward_to_router(
            0x41, zh, false, 0, false, &shortcuts
        ));
        assert!(should_forward_to_router(
            0xBA, zh, false, 0, false, &shortcuts
        ));
        assert!(!should_forward_to_router(
            0x25, zh, false, 0, false, &shortcuts
        )); // VK_LEFT when idle
        assert!(should_forward_to_router(
            0x25, zh, true, 0, false, &shortcuts
        )); // VK_LEFT when composing
        assert!(should_forward_to_router(
            0x08, zh, true, 0, false, &shortcuts
        )); // VK_BACK when composing
        assert!(!should_forward_to_router(
            0xA0, zh, true, 0, false, &shortcuts
        )); // Shift itself

        // Global shortcuts forward even when idle / english mode
        assert!(should_forward_to_router(
            0x48, ctrl_shift, false, 0, false, &shortcuts
        )); // Ctrl+Shift+H
        assert!(should_forward_to_router(
            0x48,
            KeyModifiers {
                english_mode: true,
                ..ctrl_shift
            },
            false,
            0,
            false,
            &shortcuts
        ));
        assert!(should_forward_to_router(
            0x59, ctrl_alt, false, 0, false, &shortcuts
        )); // Ctrl+Alt+Y

        // Composing shortcuts forward only when composing
        assert!(!should_forward_to_router(
            0x44, ctrl, false, 0, false, &shortcuts
        )); // Ctrl+D idle -> app
        assert!(should_forward_to_router(
            0x44, ctrl, true, 0, false, &shortcuts
        )); // Ctrl+D composing -> router
        assert!(!should_forward_to_router(
            0x47, ctrl, false, 0, false, &shortcuts
        )); // Ctrl+G idle -> app
        assert!(should_forward_to_router(
            0x47, ctrl, true, 0, false, &shortcuts
        )); // Ctrl+G composing -> router
        assert!(!should_forward_to_router(
            0x56, ctrl, false, 0, false, &shortcuts
        )); // Ctrl+V idle -> app
        assert!(should_forward_to_router(
            0x56, ctrl, true, 0, false, &shortcuts
        )); // Ctrl+V composing -> router

        // Unbound shortcuts pass through to app even while composing
        assert!(!should_forward_to_router(
            0x43, ctrl, false, 0, false, &shortcuts
        )); // Ctrl+C idle
        assert!(!should_forward_to_router(
            0x43, ctrl, true, 0, false, &shortcuts
        )); // Ctrl+C composing
        assert!(!should_forward_to_router(
            0x46, ctrl_shift, false, 0, false, &shortcuts
        )); // Ctrl+Shift+F unbound

        // Syllable jump mask forwards only matched syllable initials
        let mask_n = 1u32 << (b'n' - b'a');
        assert!(should_forward_to_router(
            0x4E, ctrl, true, mask_n, false, &shortcuts
        )); // Ctrl+N
        assert!(!should_forward_to_router(
            0x43, ctrl, true, mask_n, false, &shortcuts
        )); // Ctrl+C

        // Digit translation shortcut while composing
        assert!(should_forward_to_router(
            0x31, ctrl, true, 0, false, &shortcuts
        )); // Ctrl+1
        assert!(!should_forward_to_router(
            0x31, ctrl_alt, true, 0, false, &shortcuts
        )); // Ctrl+Alt+1 unbound

        // Custom toggle_traditional bound in config syncs to HookShortcuts
        let mut custom = yima_platform::Config::default();
        custom.shortcut.toggle_traditional = Some(KeyCombo::TRADITIONAL_DEFAULT);
        let custom_shortcuts = HookShortcuts::from_config(&RouterConfig::from(&custom));
        assert!(should_forward_to_router(
            0x46,
            ctrl_shift,
            false,
            0,
            false,
            &custom_shortcuts
        ));
    }
    #[test]
    fn routes_ding_toggle_only_for_explicitly_supported_scheme() {
        let zh = KeyModifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        let en = KeyModifiers {
            english_mode: true,
            ..zh
        };
        let mut shortcuts = HookShortcuts::default();
        assert!(!should_forward_to_router(
            0x44, zh, false, 0, false, &shortcuts
        ));
        assert!(!should_forward_to_router(
            0x44, zh, true, 0, false, &shortcuts
        ));
        shortcuts.toggle_ding_mode = Some(KeyCombo::TOGGLE_DING_MODE_DEFAULT);
        assert!(should_forward_to_router(
            0x44, zh, false, 0, false, &shortcuts
        ));
        assert!(!should_forward_to_router(
            0x44, en, false, 0, false, &shortcuts
        ));
    }

    #[test]
    fn routes_toggle_punctuation_and_delete_user_code_word() {
        let ctrl = KeyModifiers {
            ctrl: true,
            ..Default::default()
        };
        let ctrl_shift = KeyModifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        let mut custom = yima_platform::Config::default();
        custom.shortcut.toggle_punctuation = Some("ctrl+.".parse().unwrap());
        custom.shortcut.delete_user_code_word = Some(KeyCombo::DELETE_USER_CODE_WORD_DEFAULT);
        let shortcuts = HookShortcuts::from_config(&RouterConfig::from(&custom));
        assert!(should_forward_to_router(
            0xBE, ctrl, false, 0, false, &shortcuts
        ));
        assert!(should_forward_to_router(
            0x53, ctrl_shift, true, 0, false, &shortcuts
        ));
        assert!(!should_forward_to_router(
            0x53, ctrl_shift, false, 0, false, &shortcuts
        ));
    }
}
