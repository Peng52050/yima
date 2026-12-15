//! 字面纠错只在普通全拼里提示全覆盖的候选，不改变原缓冲区或触发上屏。

use std::collections::HashSet;
use std::time::Instant;

use super::Query;
use crate::correction::{self, Edit};
use crate::engine::Learner;
use crate::{
    Candidate, CandidateKind, Correction, Engine, Segmentation, Timings, parser, sentence,
};

const MAX_CANDIDATES: usize = 9;

impl Engine {
    /// 当前候选来自用户自定义纠错，只允许主动选词，不让普通标点的自动上屏选中。
    pub fn offers_custom_spelling(&self) -> bool {
        let scope = self.composition.scope();
        self.spelling_correction
            && !self.private
            && !self.english_mode
            && self.aux_code.is_none()
            && self.composition.text() == scope
            && self.spelling_rules.contains_key(scope)
            && self.last_query.borrow().as_ref().is_some_and(|query| {
                query.custom_spelling && query.scope == scope && !query.candidates.is_empty()
            })
    }

    pub(super) fn query_custom_spelling(&self, keys: &str, start: Instant) -> Option<Query> {
        if !self.spelling_correction
            || !self.phonetic
            || self.code.is_some()
            || self.shuangpin.is_some()
            || self.nine_key
            || self.zhuyin
            || self.english_mode
            || self.private
            || self.aux_code.is_some()
            || self.composition.text() != keys
            || self.has_custom_phrase()
            || !self.shortcodes.lookup(keys).is_empty()
        {
            return None;
        }
        let target = self.spelling_rules.get(keys)?;
        // 完整拼音、正常待补的尾音、词库能覆盖全段的简拼，以及已知英文词，按原样查。
        if self.is_fully_segmentable(keys)
            || parser::is_syllable_prefix(keys)
            || correction::loose_segmentation(keys).is_some()
            || self
                .english
                .as_ref()
                .is_some_and(|words| words.get(keys).is_some())
            || self
                .learner
                .user_english()
                .is_some_and(|words| words.get(keys).is_some())
            || self.segment(keys).is_ok_and(|splits| {
                splits.iter().any(|seg| {
                    let expanded = self.fuzzy.expand(&seg.patterns());
                    !self.lookup_exact_all(&expanded.positions()).is_empty()
                })
            })
        {
            return None;
        }

        let splits = parser::segment(target).ok()?;
        let mut candidates = Vec::new();
        let mut seen = HashSet::new();
        let mut used = None;
        for seg in splits.iter().filter(|seg| seg.incomplete_count() == 0) {
            let positions = seg
                .patterns()
                .into_iter()
                .map(|p| vec![p])
                .collect::<Vec<_>>();
            let mut words = self.lookup_exact_all(&positions);
            words.sort_by_key(|hit| std::cmp::Reverse(hit.frequency));
            for word in words {
                if self
                    .blocked
                    .iter()
                    .any(|term| word.text.contains(term.as_str()))
                    || !seen.insert(word.text)
                {
                    continue;
                }
                used.get_or_insert(seg);
                candidates.push(rule_candidate(
                    word.text.to_owned(),
                    word.syllables().map(str::to_owned).collect(),
                ));
                if candidates.len() == MAX_CANDIDATES {
                    break;
                }
            }
            if candidates.len() == MAX_CANDIDATES {
                break;
            }
        }
        if candidates.is_empty() {
            // 目标没有整词时按完整音节拼句，不接入神经、纠错、模糊音或占位字。
            let dictionaries = self.all_dictionaries();
            let input = sentence::SearchInput::new(
                &dictionaries,
                &*self.language_model,
                self.personal(),
                |text| self.learner.weight(text),
                |_, _| 0.0,
            )
            .with_limits(self.search_limits);
            for seg in splits.iter().filter(|seg| seg.incomplete_count() == 0) {
                let positions = seg
                    .patterns()
                    .into_iter()
                    .map(|p| vec![p])
                    .collect::<Vec<_>>();
                if let Some(result) = sentence::convert_paths(
                    &input,
                    &positions,
                    true,
                    1,
                    &mut self.span_cache.borrow_mut(),
                )
                .into_iter()
                .find(|path| {
                    !path.has_placeholder()
                        && path.syllables.len() == positions.len()
                        && !self
                            .blocked
                            .iter()
                            .any(|term| path.text.contains(term.as_str()))
                }) {
                    used = Some(seg);
                    candidates.push(rule_candidate(result.text, result.syllables));
                    break;
                }
            }
        }

        let segmentation: Segmentation = used?.clone();
        let mut query =
            Query::custom_only(keys, keys.len(), false, false, false, "", String::new());
        query.segmentations.push(segmentation.clone());
        query.correction = Some(Correction {
            original: keys.to_owned(),
            corrected: target.to_owned(),
            edit: Edit::WholeRule {
                original_len: keys.len(),
                corrected_len: target.len(),
            },
            segmentation,
        });
        query.candidates.items = candidates;
        query.timings = Timings {
            parse: start.elapsed(),
            ..Timings::default()
        };
        Some(query)
    }
}

fn rule_candidate(text: String, syllables: Vec<String>) -> Candidate {
    Candidate {
        text,
        // 同固定简码一样，用户选中后吃完整段键串，不把多次编辑记入普通敲错学习。
        kind: CandidateKind::Custom(0),
        syllables,
        reading: None,
        translation: None,
        aux_code: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SpellingRule;

    fn rule(from: &str, to: &str) -> SpellingRule {
        SpellingRule {
            from: from.to_owned(),
            to: to.to_owned(),
        }
    }

    fn engine(data: &str) -> Engine {
        Engine::new(yima_dictionary::Dictionary::parse(data).unwrap())
    }

    fn exposed(engine: &Engine) -> bool {
        engine
            .query()
            .ok()
            .and_then(|query| query.correction)
            .is_some_and(|correction| matches!(correction.edit, Edit::WholeRule { .. }))
    }

    #[test]
    fn whole_rule_suggests_without_changing_raw_input_and_commits_on_selection() {
        let mut engine = engine("你\tni\t80\n好\thao\t50\n你好\tni hao\t300\n");
        let rules = vec![rule("qqqxx", "nihao")];
        engine.set_spelling_rules(rules.clone()).unwrap();
        engine.set_input("qqqxx");
        let query = engine.query().unwrap();
        assert!(matches!(
            query.correction.unwrap().edit,
            Edit::WholeRule { .. }
        ));
        assert_eq!(engine.composition().text(), "qqqxx");
        assert!(engine.offers_custom_spelling());
        assert_eq!(query.candidates.items[0].text, "你好");
        assert!(
            query
                .candidates
                .items
                .iter()
                .all(|item| item.syllables.len() == 2)
        );
        assert_eq!(engine.take_raw(), "qqqxx");
        engine.set_input("qqqxx");
        let chosen = engine.query().unwrap().candidates.items.remove(0);
        assert_eq!(engine.commit(&chosen), "你好");
        assert!(engine.composition().is_empty());
        engine.set_input("qqqxx");
        assert!(
            engine
                .set_spelling_rules(vec![rules[0].clone(), rules[0].clone()])
                .is_err()
        );
        assert!(exposed(&engine));
        engine.set_spelling_rules(Vec::new()).unwrap();
        assert!(!exposed(&engine));
    }

    #[test]
    fn complete_prefix_abbreviation_and_non_full_buffer_are_not_rewritten() {
        let mut engine = engine("你\tni\t80\n好\thao\t50\n你好\tni hao\t300\n");
        engine
            .set_spelling_rules(vec![
                rule("nihao", "haoni"),
                rule("nihaow", "haoni"),
                rule("nh", "haoni"),
                rule("qqqxx", "hao"),
            ])
            .unwrap();
        for keys in ["nihao", "nihaow", "nh", "qqqxxw"] {
            engine.set_input(keys);
            assert!(!exposed(&engine), "{keys}");
        }
        engine.move_cursor_left();
        assert!(!exposed(&engine));
        engine.set_input("qqqxx");
        engine.set_private(true);
        assert!(!exposed(&engine));
        engine.set_private(false);
        engine.set_spelling_correction(false);
        assert!(!exposed(&engine));
        engine.set_spelling_correction(true);
        engine.set_english_mode(true);
        assert!(!exposed(&engine));
    }

    #[test]
    fn composes_exact_words_when_target_is_not_a_whole_dictionary_entry() {
        let mut engine = engine("你\tni\t80\n好\thao\t50\n");
        engine
            .set_spelling_rules(vec![rule("qqqxx", "nihao")])
            .unwrap();
        engine.set_input("qqqxx");
        let query = engine.query().unwrap();
        assert_eq!(query.candidates.items[0].text, "你好");
        assert!(exposed(&engine));
        engine.set_blocked_words(vec!["好".to_owned()]);
        assert!(!exposed(&engine));
    }

    #[test]
    fn validates_literals_and_conflicts_without_echoing_content() {
        for rules in [
            vec![rule("a=b", "ni")],
            vec![rule("UPPER", "ni")],
            vec![rule("qqqxx", "zzzzz")],
            vec![rule("qqqxx", "ni"), rule("ni", "hao")],
            vec![rule("qqqxx", "ni"), rule("qqqxx", "hao")],
            vec![rule(&"x".repeat(49), "ni")],
            vec![rule("ni", "ni")],
        ] {
            let err = crate::validate_spelling_rules(&rules).unwrap_err();
            assert!(!err.contains(rules[0].from.as_str()), "{err}");
        }
    }
}
