//! An explicit, reversible single-character correction of an uncommitted dictionary phrase.
use std::borrow::Cow;

use super::Engine;
use crate::{Candidate, CandidateKind};

#[derive(Debug)]
pub(super) struct PhraseAux {
    scope: String,
    text: Vec<char>,
    syllables: Vec<String>,
    index: usize,
    original: Candidate,
}

impl Engine {
    pub fn set_phrase_aux_enabled(&mut self, enabled: bool) {
        if self.phrase_aux_enabled != enabled {
            self.clear_phrase_aux_focus();
            self.phrase_aux_enabled = enabled;
        }
    }

    pub(super) fn active_phrase_aux(&self) -> Option<&PhraseAux> {
        self.phrase_aux.as_ref().filter(|focus| {
            self.phrase_aux_enabled
                && self.aux_enabled
                && self.phonetic
                && !self.english_mode
                && !self.zhuyin
                && !self.direct_aux_active()
                && self.composition.scope() == focus.scope
                && self.composition.rest().is_empty()
        })
    }

    pub fn phrase_aux_focus(&self) -> Option<usize> {
        self.active_phrase_aux().map(|focus| focus.index)
    }

    pub fn clear_phrase_aux_focus(&mut self) {
        if self.phrase_aux.take().is_some() {
            self.aux_code = None;
            self.cancel_rescoring();
        }
    }

    pub fn move_phrase_aux_focus(&mut self, candidate: &Candidate, delta: i8) -> bool {
        if !self.phrase_aux_enabled
            || !self.aux_enabled
            || self.aux_codes.is_empty()
            || self.english_mode
            || !self.phonetic
            || self.zhuyin
            || self.direct_aux_active()
            || self.nine_key
            || !self.composition.rest().is_empty()
            || candidate.kind != CandidateKind::Chinese
        {
            return false;
        }
        if self.aux_filter().is_some() {
            // Never reinterpret already-typed codes at a different position.
            return self.active_phrase_aux().is_some();
        }
        let scope = self.composition.scope();
        let text: Vec<char> = candidate.text.chars().collect();
        if !(2..=24).contains(&text.len())
            || text.len() != candidate.syllables.len()
            || !text.iter().copied().all(crate::sentence::is_han)
        {
            return false;
        }
        let decoded = self.decode(scope);
        let spell = decoded.as_ref().map_or(scope, |value| value.pinyin());
        let expected = candidate.syllables.concat();
        if !spell.chars().filter(|&c| c != '\'').eq(expected.chars()) {
            return false;
        }
        let previous = self
            .active_phrase_aux()
            .filter(|focus| focus.text == text && focus.syllables == candidate.syllables)
            .map_or(text.len() - 1, |focus| focus.index);
        let index = previous
            .saturating_add_signed(isize::from(delta))
            .min(text.len() - 1);
        self.phrase_aux = Some(PhraseAux {
            scope: scope.to_owned(),
            text,
            syllables: candidate.syllables.clone(),
            index,
            original: Candidate {
                text: self
                    .traditional
                    .restore(&candidate.text)
                    .unwrap_or_else(|| candidate.text.clone()),
                ..candidate.clone()
            },
        });
        self.cancel_rescoring();
        self.cancel_composition_prediction();
        true
    }

    pub(super) fn original_phrase_aux(&self) -> Option<Candidate> {
        self.active_phrase_aux().map(|focus| {
            let mut original = focus.original.clone();
            original.aux_code = None;
            original
        })
    }

    pub(super) fn phrase_aux_match<'a, 's>(
        &'a self,
        source: &str,
        syllables: impl Iterator<Item = &'s str>,
        prefix: &str,
    ) -> Option<Cow<'a, str>> {
        let focus = self.active_phrase_aux()?;
        if !syllables.eq(focus.syllables.iter().map(String::as_str)) {
            return None;
        }
        let converted = self.traditional.convert(source);
        let mut output = converted.chars();
        for (i, expected) in focus.text.iter().enumerate() {
            let ch = output.next()?;
            if !crate::sentence::is_han(ch) || (i != focus.index && ch != *expected) {
                return None;
            }
        }
        if output.next().is_some() {
            return None;
        }
        // Prefer the dictionary spelling (usually simplified), with display glyph as a fallback.
        let raw = (source.chars().count() == focus.text.len())
            .then(|| source.chars().nth(focus.index))
            .flatten();
        let shown = converted.chars().nth(focus.index)?;
        raw.filter(|&ch| crate::sentence::is_han(ch))
            .and_then(|ch| self.matching_character_code(ch, prefix))
            .or_else(|| self.matching_character_code(shown, prefix))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use yima_dictionary::{AuxCodeTable, Dictionary};

    fn test_engine(keys: &str) -> Engine {
        let mut engine = Engine::new(
            Dictionary::parse(
                "权力\tquan li\t300\n权利\tquan li\t200\n全力\tquan li\t100\n全利\tquan li\t80\n",
            )
            .unwrap(),
        );
        engine.set_aux_codes(vec![Arc::new(
            AuxCodeTable::parse("权\tw\n全\tq\n力\tz\n利\tp\n").unwrap(),
        )]);
        engine.set_aux_enabled(true);
        engine.set_phrase_aux_enabled(true);
        keys.chars().for_each(|key| engine.push(key));
        engine
    }

    fn pick(engine: &Engine, text: &str) -> Candidate {
        engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .find(|candidate| candidate.text == text)
            .unwrap()
    }

    fn texts(engine: &Engine) -> Vec<String> {
        engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|candidate| candidate.text)
            .collect()
    }

    #[test]
    fn change_one_position_but_do_not_change_siblings_or_commit_until_selected() {
        let mut engine = test_engine("quanli");
        let base = pick(&engine, "权力");
        assert!(engine.move_phrase_aux_focus(&base, -1));
        assert_eq!(engine.phrase_aux_focus(), Some(0));
        assert_eq!(engine.composition().text(), "quanli");
        assert!(engine.aux_trigger(';'));
        engine.enter_aux();
        assert!(engine.push_aux_code('q'));
        assert_eq!(texts(&engine), ["全力"]);
        assert!(engine.move_phrase_aux_focus(&base, 1));
        assert_eq!(engine.phrase_aux_focus(), Some(0));
        assert_eq!(engine.aux_code(), "q");
        let candidate = pick(&engine, "全力");
        assert_eq!(engine.commit(&candidate), "全力");
        assert!(engine.phrase_aux_focus().is_none());
    }

    #[test]
    fn explicit_failure_keeps_the_original_and_escape_restores_regular_results() {
        let mut engine = test_engine("quanli");
        let base = pick(&engine, "权力");
        assert!(engine.move_phrase_aux_focus(&base, -1));
        engine.enter_aux();
        engine.push_aux_code('p');
        assert_eq!(texts(&engine), ["权力"]);
        engine.clear_aux();
        assert!(texts(&engine).contains(&"权利".to_owned()));
        engine.enter_aux();
        engine.push_aux_code('p');
        let words = texts(&engine);
        assert!(words.contains(&"权利".to_owned()));
        assert!(!words.contains(&"权力".to_owned()));
        assert!(engine.phrase_aux_focus().is_none());
    }

    #[test]
    fn ignores_prefix_candidate_and_clears_on_edit_config_and_session_switch() {
        let mut engine = test_engine("quanli");
        let base = pick(&engine, "权力");
        let mut prefix = base.clone();
        prefix.syllables.pop();
        assert!(!engine.move_phrase_aux_focus(&prefix, -1));
        assert!(engine.move_phrase_aux_focus(&base, -1));
        engine.move_cursor_left();
        assert!(engine.phrase_aux_focus().is_none());
        engine.move_cursor_end();
        assert!(engine.move_phrase_aux_focus(&base, -1));
        engine.set_phrase_aux_enabled(false);
        assert!(engine.phrase_aux_focus().is_none());
        assert!(!engine.move_phrase_aux_focus(&base, -1));
        engine.set_phrase_aux_enabled(true);
        assert!(engine.move_phrase_aux_focus(&base, -1));
        engine.swap_session(&mut crate::EngineSession::default());
        assert!(engine.phrase_aux_focus().is_none());
    }

    #[test]
    fn aligned_xiaohe_uses_the_same_character_filter() {
        let mut engine = test_engine("");
        engine.set_shuangpin(Some(crate::ShuangpinScheme::Xiaohe));
        "qrli".chars().for_each(|key| engine.push(key));
        let base = pick(&engine, "权力");
        assert!(engine.move_phrase_aux_focus(&base, -1));
        engine.enter_aux();
        engine.push_aux_code('q');
        assert_eq!(texts(&engine), ["全力"]);
    }
}
