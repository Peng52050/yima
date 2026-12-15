//! 方向键选待上屏词组中的字；只改目标，不把词或字提交到应用。

use yima_core::candidate::arrows::Focus;
use yima_platform::protocol::KeyEvent;

use super::{Effect, codes};
use crate::dispatch::Router;

impl Router {
    pub(super) fn apply_phrase_aux_arrow(&mut self, event: &KeyEvent) -> Option<Effect> {
        let delta = match event.virtual_key {
            codes::LEFT => -1,
            codes::RIGHT => 1,
            _ => return None,
        };
        if !event.modifiers.shift
            || event.modifiers.has_command_key()
            || event.modifiers.caps
            || event.modifiers.english_mode
            || event.character.is_some()
            || self.translation.is_some()
            || self.config.preedit.hides_window()
        {
            return None;
        }
        if self.engine.in_aux()
            && !self.engine.aux_code().is_empty()
            && self.engine.phrase_aux_focus().is_some()
        {
            // 已输辅码不重新解释到另一个字上，也不把 Shift+方向键回落为移动拼音光标。
            return Some(Effect::Navigated);
        }
        let candidate = self.layout_candidate(self.highlight)?;
        if !self.engine.move_phrase_aux_focus(&candidate, delta) {
            return None;
        }
        // 目标绑定高亮候选；迟到的预测不能替用户换掉此项。
        self.navigated = true;
        self.focus = Focus::Candidates;
        Some(Effect::Navigated)
    }

    pub(super) fn enter_highlighted_aux(&mut self) -> Effect {
        let selected = self
            .engine
            .phrase_aux_focus()
            .and_then(|_| self.layout_candidate(self.highlight));
        self.engine.enter_aux();
        let Some(selected) = selected else {
            return Effect::Changed(None);
        };
        // 引导键刚入态，没有新辅码参与筛选。重建预编辑，保留用户已定的候选身份。
        self.recompose();
        if let Some(index) = (0..self.candidate_count()).find(|&index| {
            self.layout_candidate(index).is_some_and(|candidate| {
                candidate.kind == selected.kind
                    && candidate.text == selected.text
                    && candidate.syllables == selected.syllables
            })
        }) {
            self.highlight = index;
            self.navigated = true;
        }
        Effect::Navigated
    }
}

#[cfg(test)]
mod tests;
