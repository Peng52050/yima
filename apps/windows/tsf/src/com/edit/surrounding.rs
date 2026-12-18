//! 组句起始时读应用光标前的文字，给本地整句模型当前文（对应 macOS 壳的 `surrounding_text`），
//! 顺手按输入范围判这个输入框私密不私密（[`private_input`]）。在起组句的那次读写会话里做（此时选区还是原来的插入点，
//! 拼音还没插进去），不另开会话。

use std::cell::Cell;
use std::mem::ManuallyDrop;
use std::rc::Rc;

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VT_UNKNOWN;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::TextServices::{
    GUID_PROP_INPUTSCOPE, IS_ALPHANUMERIC_PIN, IS_NUMERIC_PASSWORD, IS_NUMERIC_PIN, IS_PASSWORD,
    IS_PRIVATE, ITfContext, ITfEditSession, ITfEditSession_Impl, ITfInputScope, ITfRange,
    InputScope, TF_ANCHOR_START, TF_DEFAULT_SELECTION, TF_ES_ASYNCDONTCARE, TF_ES_READ,
    TF_SELECTION,
};
use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetWindowLongW};
use windows::core::{Interface, Result as WinResult, implement};
use yima_ipc::protocol::InputPrivacy;

/// 往前读多少字（与 macOS 壳的 `RESCORE_LOOKBACK` 一致）。
const LOOKBACK: i32 = 64;

/// 起组句时对输入框的三级隐私判断与光标前文。
pub(crate) struct InputContext {
    /// 三级隐私分类（`Standard` / `Incognito` / `Password`）。
    pub(crate) privacy: InputPrivacy,

    /// 当前选区起点之前最多 [`LOOKBACK`] 个 UTF-16 单元的文本。仅在 `Standard` 下读取。
    pub(crate) before: Option<String>,
}

/// 起组句时读一次：先判三级隐私，仅 `Standard` 才读前文。
pub(crate) fn input_context(context: &ITfContext, ec: u32) -> InputContext {
    if focus_window_is_password() {
        return InputContext {
            privacy: InputPrivacy::Password,
            before: None,
        };
    }
    let Some(range) = selection_start(context, ec) else {
        return InputContext {
            privacy: InputPrivacy::Incognito,
            before: None,
        };
    };
    let privacy = classify_privacy(context, ec, &range);
    let before = if privacy == InputPrivacy::Standard {
        text_before_caret(context, ec, range)
    } else {
        None
    };
    InputContext { privacy, before }
}

/// 引导键可在组字前按下。检查输入范围：仅在明确密码框下拒绝，`Incognito` 与 `Standard` 均返回可用级别。
pub(crate) fn verify_word_guide_scope(context: &ITfContext, client_id: u32) -> Option<InputPrivacy> {
    if focus_window_is_password() {
        return None;
    }
    let verified = Rc::new(Cell::new(None));
    let session: ITfEditSession = ScopeSession {
        context: context.clone(),
        verified: verified.clone(),
    }
    .into();
    super::update::request(context, client_id, session, TF_ES_READ | TF_ES_ASYNCDONTCARE).ok()?;
    verified.get().filter(|&lvl| lvl != InputPrivacy::Password)
}

#[implement(ITfEditSession)]
struct ScopeSession {
    context: ITfContext,
    verified: Rc<Cell<Option<InputPrivacy>>>,
}

impl ITfEditSession_Impl for ScopeSession_Impl {
    fn DoEditSession(&self, ec: u32) -> WinResult<()> {
        let level = if focus_window_is_password() {
            InputPrivacy::Password
        } else if let Some(range) = selection_start(&self.context, ec) {
            classify_privacy(&self.context, ec, &range)
        } else {
            InputPrivacy::Incognito
        };
        self.verified.set(Some(level));
        Ok(())
    }
}

/// `range`（已折成插入点）之前最多 [`LOOKBACK`] 个 UTF-16 单元的文本；读不到 / 为空是 `None`。
fn text_before_caret(context: &ITfContext, ec: u32, range: ITfRange) -> Option<String> {
    let _ = context;
    let mut shifted = 0i32;
    unsafe { range.ShiftStart(ec, -LOOKBACK, &mut shifted, std::ptr::null()) }.ok()?;
    if shifted == 0 {
        return None;
    }
    let mut buf = [0u16; LOOKBACK as usize];
    let mut fetched = 0u32;
    unsafe { range.GetText(ec, 0, &mut buf, &mut fetched) }.ok()?;
    let text = String::from_utf16_lossy(&buf[..fetched as usize]);
    (!text.is_empty()).then_some(text)
}

/// 选区折成起点（插入点）。
fn selection_start(context: &ITfContext, ec: u32) -> Option<ITfRange> {
    let mut selection = [TF_SELECTION::default()];
    let mut fetched = 0u32;
    unsafe {
        context
            .GetSelection(ec, TF_DEFAULT_SELECTION, &mut selection, &mut fetched)
            .ok()?;
    }
    if fetched == 0 {
        return None;
    }
    // GetSelection 移交 range 的所有权（ManuallyDrop），取出后由这里释放。
    let range = unsafe { ManuallyDrop::take(&mut selection[0].range) }?;
    unsafe { range.Collapse(ec, TF_ANCHOR_START) }.ok()?;
    Some(range)
}

/// 明确的密码 / PIN 输入范围：严格禁止所有学习与造词。
const PASSWORD_SCOPES: [InputScope; 4] = [
    IS_PASSWORD,
    IS_NUMERIC_PASSWORD,
    IS_NUMERIC_PIN,
    IS_ALPHANUMERIC_PIN,
];

/// 前台焦点控件是否声明了经典 `ES_PASSWORD` (0x0020) 窗口样式。
pub(crate) fn focus_window_is_password() -> bool {
    const ES_PASSWORD_BIT: u32 = 0x0020;
    let focus = unsafe { GetFocus() };
    !focus.is_invalid()
        && (unsafe { GetWindowLongW(focus, GWL_STYLE) } as u32 & ES_PASSWORD_BIT) != 0
}

/// 根据 `GUID_PROP_INPUTSCOPE` 与 `ES_PASSWORD` 进行三级分类：
/// - `ES_PASSWORD` 或 `PASSWORD_SCOPES` -> `Password`
/// - `IS_PRIVATE` -> `Incognito`
/// - 未声明 `GUID_PROP_INPUTSCOPE`（`VT_EMPTY`/空列表）且无密码标记 -> `Standard`（解决记事本/VS Code 等传统应用误判私密）
pub(super) fn classify_privacy(context: &ITfContext, ec: u32, range: &ITfRange) -> InputPrivacy {
    if focus_window_is_password() {
        return InputPrivacy::Password;
    }
    match input_scopes(context, ec, range) {
        Ok(scopes) => {
            if scopes.iter().any(|s| PASSWORD_SCOPES.contains(s)) {
                InputPrivacy::Password
            } else if scopes.iter().any(|s| *s == IS_PRIVATE) {
                InputPrivacy::Incognito
            } else {
                InputPrivacy::Standard
            }
        }
        Err(_) => InputPrivacy::Standard,
    }
}

/// 是否应屏蔽选区前文读取与后台静默学习（`Incognito` 与 `Password` 均禁止）。
pub(super) fn private_input(context: &ITfContext, ec: u32, range: &ITfRange) -> bool {
    classify_privacy(context, ec, range).mutes_background()
}

/// 应用给 `range` 声明的全部输入范围；哪一步拿不到就说哪一步。
fn input_scopes(
    context: &ITfContext,
    ec: u32,
    range: &ITfRange,
) -> Result<Vec<InputScope>, String> {
    let property = unsafe { context.GetAppProperty(&GUID_PROP_INPUTSCOPE) }
        .map_err(|error| format!("GetAppProperty {error}"))?;
    let value =
        unsafe { property.GetValue(ec, range) }.map_err(|error| format!("GetValue {error}"))?;
    // SAFETY: 只在 vt 是 VT_UNKNOWN 时读 punkVal 那个联合体成员。
    let scope: ITfInputScope = unsafe {
        let inner = &value.Anonymous.Anonymous;
        if inner.vt != VT_UNKNOWN {
            return Err(format!("vt={}", inner.vt.0));
        }
        inner
            .Anonymous
            .punkVal
            .as_ref()
            .ok_or_else(|| "punkVal 空".to_owned())?
            .cast()
            .map_err(|error| format!("cast ITfInputScope {error}"))?
    };
    let mut scopes: *mut InputScope = std::ptr::null_mut();
    let mut count = 0u32;
    unsafe { scope.GetInputScopes(&mut scopes, &mut count) }
        .map_err(|error| format!("GetInputScopes {error}"))?;
    if scopes.is_null() {
        return Err("GetInputScopes 返回空数组".to_owned());
    }
    // SAFETY: GetInputScopes 返回 count 个元素的 CoTaskMem 数组，由调用方释放。
    unsafe {
        let list = std::slice::from_raw_parts(scopes, count as usize).to_vec();
        CoTaskMemFree(Some(scopes.cast()));
        Ok(list)
    }
}
