//! 候选窗口输出：Router 只产出 [`Frame`]（符号面板开着时是 [`PanelFrame`](super::PanelFrame)）与光标矩形，
//! 交给 [`CandidateSink`] 去画；帧没变就不重画。

mod sink;

use yima_platform::glyph_locale::TypedText;
use yima_platform::input_indicator::input_indicator;
use yima_platform::protocol::{Frame, ScreenRect, SessionId};
use yima_render::Mode;

pub use self::sink::{CandidateMenu, CandidateMouse, CandidateSink, NoopSink, RenderSettings};
use super::Router;

impl Router {
    /// 空帧收窗口；非空且已知光标矩形就重绘；还没收到矩形（组句刚起）先不显示，免得在旧位置闪一下。
    /// 符号面板开着时画面板，候选窗收起。
    pub(super) fn reconcile_candidates(&mut self, frame: &Frame) {
        if let Some(panel) = self.panel_frame() {
            self.reconcile_panel(panel);
            return;
        }
        self.hide_panel_window();
        let word_notice_only =
            frame.is_empty() && self.word_notice.is_some() && frame.windows_candidate_chrome();
        if frame.is_empty() && !word_notice_only {
            self.engine.note_displayed(std::iter::empty());
            // 组句结束：顺带清掉键位提示「卡住时显示」的状态
            self.key_hint_view();
            self.hide_candidate_window();
        } else if !word_notice_only && !frame.windows_candidate_window_visible() {
            self.engine.note_displayed(std::iter::empty());
            if self.last_shown.take().is_some() {
                self.candidates.hide();
            }
        } else if let Some(rect) = self.last_rect.or_else(|| {
            word_notice_only.then(cursor_fallback_rect).flatten()
        }) {
            let mode = self.input_mode();
            let key_hint = frame
                .windows_candidate_chrome()
                .then(|| self.key_hint_view())
                .flatten();
            let unchanged = matches!(&self.last_shown,
                Some((f, m, r, k)) if f == frame && *m == mode && *r == rect && *k == key_hint);
            if !unchanged {
                // 词汇记录的「看到轮次」按真正显示的页算，与 macOS 壳对齐。
                self.engine.note_displayed(frame.candidates.items.iter());
                self.candidate_display_generation =
                    self.candidate_display_generation.wrapping_add(1);
                self.candidates.show(
                    frame.clone(),
                    mode.clone(),
                    rect,
                    key_hint.clone(),
                    self.candidate_display_generation,
                );
                self.last_shown = Some((frame.clone(), mode, rect, key_hint));
            }
        }
    }

    /// 只接受此时仍代表画面上的组句、候选顺序及页码的击中位置。
    pub(in crate::dispatch) fn accepts_candidate_display_click(&self, generation: u64) -> bool {
        self.focused.is_some()
            && self.candidate_display_generation == generation
            && self
                .last_shown
                .as_ref()
                .is_some_and(|(frame, ..)| *frame == self.self_drawn_frame())
    }

    /// 给主题显示的输入状态，候选窗口与状态条共用。
    pub(super) fn input_mode(&self) -> Mode {
        Mode {
            english: self.english,
            input: input_indicator(self.english, self.vietnamese_mode).to_owned(),
            traditional: self.config.traditional,
            full_width: self.full_width_for(self.english),
            scheme: self.scheme_name(),
            locale: self.glyph_locale(),
        }
    }

    /// 显示面上汉字的地区字形，跟简繁输出走（英文、越南语也是：画的汉字只有状态字与中文译文）。
    pub(super) fn glyph_locale(&self) -> String {
        TypedText::Chinese(self.engine.traditional())
            .glyph_locale()
            .to_owned()
    }

    pub(super) fn hide_candidate_window(&mut self) {
        self.last_rect = None;
        self.last_shown = None;
        self.candidates.hide();
        self.hide_panel_window();
    }

    pub(super) fn position_candidates(&mut self, session: SessionId, rect: ScreenRect) {
        if self.focused != Some(session) {
            return;
        }
        self.last_rect = Some(rect);
        // 自绘窗吃未降级的帧（降级只作用于发给 DLL 的那份）
        let frame = self.self_drawn_frame();
        self.reconcile_candidates(&frame);
    }
}

#[cfg(windows)]
fn cursor_fallback_rect() -> Option<ScreenRect> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pt = POINT::default();
    unsafe { GetCursorPos(&mut pt) }.ok()?;
    Some(ScreenRect {
        left: pt.x,
        top: pt.y,
        right: pt.x + 1,
        bottom: pt.y + 20,
    })
}

#[cfg(not(windows))]
fn cursor_fallback_rect() -> Option<ScreenRect> {
    None
}
