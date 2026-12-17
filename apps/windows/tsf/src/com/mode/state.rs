//! 当前中 / 英模式与语言栏更新回调，文本服务与语言栏按钮（[`super::ModeButton`]）共享。

use core::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::Win32::UI::TextServices::{ITfLangBarItemSink, TF_LBI_ICON, TF_LBI_STATUS};

use yima_ipc::{SwitchKey, SwitchKeys, ThirdInputMethod};

use super::icon::taskbar_is_light;

/// 当前中英模式 + 语言栏更新回调，文本服务与语言栏按钮共享（STA 单线程）。
pub(crate) struct ModeState {
    /// `true` 是英文模式。
    english: Cell<bool>,

    /// 双击 Shift 切出的越南语模式。
    vietnamese: Cell<bool>,

    /// 中文单击 Shift 返回的上次外文：false 英文，true 越南语。
    last_foreign_vietnamese: Cell<bool>,

    /// 内置英文模式开关（`[general] english_mode`）：关掉后谁都不许切到英文。
    enabled: Cell<bool>,

    /// 勾着的中英切换键（`[shortcut] switch_mode`），单击判定与语言栏提示用。
    switch_keys: Cell<SwitchKeys>,

    third: Cell<ThirdInputMethod>,

    /// 上次看到的任务栏深浅（`true` 浅色），还没看过是 `None`；变了要让系统重取图标，见 [`Self::follow_taskbar_theme`]。
    light_taskbar: Cell<Option<bool>>,

    /// 系统登记进来的语言栏更新回调列表；由 [`super::ModeButton`] 的 `ITfSource` 按 cookie 登记 / 撤销。
    sinks: RefCell<SinkList<ITfLangBarItemSink>>,
}

struct SinkList<T> {
    items: Vec<(u32, T)>,
    next_cookie: u32,
}

impl<T> SinkList<T> {
    const fn new() -> Self {
        Self {
            items: Vec::new(),
            next_cookie: 0,
        }
    }
    fn insert(&mut self, item: T) -> u32 {
        self.next_cookie = self.next_cookie.wrapping_add(1).max(1);
        while self.items.iter().any(|(c, _)| *c == self.next_cookie) {
            self.next_cookie = self.next_cookie.wrapping_add(1).max(1);
        }
        let cookie = self.next_cookie;
        self.items.push((cookie, item));
        cookie
    }

    fn remove(&mut self, cookie: u32) -> bool {
        let before = self.items.len();
        self.items.retain(|(c, _)| *c != cookie);
        self.items.len() != before
    }
}

impl ModeState {
    pub(crate) fn new() -> Rc<Self> {
        Rc::new(Self {
            english: Cell::new(false),
            vietnamese: Cell::new(false),
            last_foreign_vietnamese: Cell::new(false),
            enabled: Cell::new(true),
            switch_keys: Cell::new(SwitchKeys::default()),
            third: Cell::new(ThirdInputMethod::Off),
            light_taskbar: Cell::new(None),
            sinks: RefCell::new(SinkList::new()),
        })
    }

    pub(crate) fn english(&self) -> bool {
        self.english.get()
    }

    pub(crate) fn set_english(&self, english: bool) {
        self.english.set(english);
        if english {
            self.vietnamese.set(false);
            self.last_foreign_vietnamese.set(false);
        }
    }

    pub(crate) fn vietnamese(&self) -> bool {
        self.vietnamese.get()
    }

    pub(crate) fn set_vietnamese(&self, vietnamese: bool) {
        self.vietnamese.set(vietnamese);
        if vietnamese {
            self.english.set(false);
            self.last_foreign_vietnamese.set(true);
        }
    }

    /// 双击 Shift：英文 / 越南语互换；中文时切到“另一个外文”。
    pub(crate) fn switch_foreign(&self) {
        if self.english.get() {
            self.english.set(false);
            self.vietnamese.set(true);
            self.last_foreign_vietnamese.set(true);
        } else if self.vietnamese.get() {
            self.vietnamese.set(false);
            self.english.set(true);
            self.last_foreign_vietnamese.set(false);
        } else if self.last_foreign_vietnamese.get() {
            self.english.set(true);
            self.last_foreign_vietnamese.set(false);
        } else {
            self.vietnamese.set(true);
            self.last_foreign_vietnamese.set(true);
        }
    }

    /// 配置启用的单击切换键：中文 ↔ 上次外文。
    pub(crate) fn switch_chinese_foreign(&self) {
        if self.english.get() {
            self.last_foreign_vietnamese.set(false);
            self.english.set(false);
        } else if self.vietnamese.get() {
            self.last_foreign_vietnamese.set(true);
            self.vietnamese.set(false);
        } else if self.last_foreign_vietnamese.get() && self.third_enabled() {
            self.vietnamese.set(true);
        } else {
            self.english.set(true);
        }
    }

    /// 内置英文模式是否可用。
    pub(crate) fn enabled(&self) -> bool {
        self.enabled.get()
    }

    pub(crate) fn switch_keys(&self) -> SwitchKeys {
        self.switch_keys.get()
    }

    /// 单击切换键加上第三输入法需要监听的 Shift；第三输入法关着时就是用户勾的切换键。
    pub(crate) fn tap_keys(&self) -> SwitchKeys {
        let keys = self.switch_keys.get();
        keys.with(SwitchKey::Shift, keys.shift || self.third_enabled())
    }

    /// 激活时按配置设一次。
    pub(crate) fn set_settings(
        &self,
        enabled: bool,
        switch_keys: SwitchKeys,
        third: ThirdInputMethod,
    ) {
        self.enabled.set(enabled);
        self.switch_keys.set(switch_keys);
        self.third.set(third);
        if third == ThirdInputMethod::Off {
            self.vietnamese.set(false);
        }
    }

    pub(crate) fn third_enabled(&self) -> bool {
        self.third.get() == ThirdInputMethod::Vietnamese
    }

    /// 任务栏深浅变了就通知系统重取图标。图标在 `GetIcon` 时按当时的深浅现画，但切深浅色时系统不会来取，
    /// DLL 又没有顶层窗口收不到 `WM_SETTINGCHANGE`，所以由轮询定时器在前台时顺带看一眼。
    pub(crate) fn follow_taskbar_theme(&self) {
        let light = taskbar_is_light();
        if self
            .light_taskbar
            .replace(Some(light))
            .is_some_and(|seen| seen != light)
        {
            self.notify();
        }
    }

    pub(super) fn advise_sink(&self, sink: ITfLangBarItemSink) -> u32 {
        self.sinks.borrow_mut().insert(sink)
    }

    pub(super) fn unadvise_sink(&self, cookie: u32) {
        self.sinks.borrow_mut().remove(cookie);
    }

    /// 通知系统重取图标 / 文字（先快照再回调，防止宿主流式重入 `UnadviseSink` 引起借用冲突）。
    pub(crate) fn notify(&self) {
        let sinks: Vec<ITfLangBarItemSink> = self
            .sinks
            .borrow()
            .items
            .iter()
            .map(|(_, sink)| sink.clone())
            .collect();
        for sink in sinks {
            let _ = unsafe { sink.OnUpdate(TF_LBI_ICON | TF_LBI_STATUS) };
        }
    }
}

#[cfg(test)]
mod tests {
    use yima_ipc::{SwitchKey, SwitchKeys, ThirdInputMethod};

    use super::ModeState;

    #[test]
    fn tap_keys_keep_shift_when_third_input_is_off() {
        let state = ModeState::new();
        let shift = SwitchKeys::NONE.with(SwitchKey::Shift, true);
        state.set_settings(true, shift, ThirdInputMethod::Off);
        assert!(state.tap_keys().shift);

        let control = SwitchKeys::NONE.with(SwitchKey::Control, true);
        state.set_settings(true, control, ThirdInputMethod::Off);
        assert!(!state.tap_keys().shift);

        state.set_settings(true, control, ThirdInputMethod::Vietnamese);
        assert!(state.tap_keys().shift && state.tap_keys().control);
    }

    #[test]
    fn sink_list_allocates_distinct_cookies_and_removes_by_cookie() {
        let mut list = super::SinkList::new();
        let c1 = list.insert("msctf");
        let c2 = list.insert("text_input_host");
        assert_ne!(c1, c2);
        assert!(list.remove(c1));
        assert!(!list.remove(c1));
        assert_eq!(list.items, vec![(c2, "text_input_host")]);
    }
}
