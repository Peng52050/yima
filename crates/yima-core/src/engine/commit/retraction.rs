//! 退格撤回：删掉的上屏重打成别的词时，把那次记的学习退回去。

use crate::correction::edit_distance;
use crate::engine::Engine;
use crate::engine::input_log::{InputLogEntry, InputLogger};
use crate::engine::learning::Learner;

impl Engine {
    /// 最近删掉的上屏里有一次是同一段拼音（或它的前缀，或纠错后的读音与删掉那次完全一致）、这次却选了别的词：把那次记的学习退回去。
    /// 删掉几个词再从头重打是常事（「沃德 书」删掉重打成「我的 书」），所以往前找最近一次删干净的同段拼音；
    /// 重打后选的还是同一个词就不算选错，只把那条记录丢掉。这次的拼音与删掉的哪次都对不上时，删掉的那些当作在改别处，全忘掉。
    pub(in crate::engine) fn apply_retraction(&mut self, input: &str, reading: &str, text: &str) {
        let Some(index) = self.recent_commits.iter().rposition(|c| {
            c.is_erased() && (c.same_input(input) || (!reading.is_empty() && c.input == reading))
        }) else {
            // 删掉的那次拼音与这次相近但不同（wode 删了重打 wodi）：重打了键，记进输入日志给敲错纠正当样本；学习不动
            if let Some(erased) = self
                .recent_commits
                .iter()
                .rev()
                .find(|c| c.is_erased() && is_retyped(&c.input, input))
            {
                self.logger.record(InputLogEntry::Retype {
                    before: erased.input.clone(),
                    after: input.to_owned(),
                    of: erased.log_id,
                });
            }
            self.recent_commits.retain(|c| !c.is_erased());
            return;
        };
        let last = self.recent_commits.remove(index);
        if last.text == text {
            return;
        }
        tracing::debug!(retracted = %last.text, chosen = %text, "retracting learning from previous commit");
        self.logger.record(InputLogEntry::Retract {
            of: last.log_id,
            text: last.text.clone(),
            chosen: text.to_owned(),
        });
        // 退格删掉误上屏词并在同一输入串下改选另一候选时，记录轻量个人混淆惩罚，将该误选词顺延一格
        if !self.learner.muted() && !text.is_empty() && !last.input.is_empty() {
            self.learner.demote(&last.input, &last.text);
        }
        if let Some(chosen) = &last.chosen {
            self.learner.unrecord(chosen);
        }
        if let Some(choice) = &last.choice {
            self.recent_picks.unnote(&last.input, &choice.text);
            self.learner
                .unrecord_choice(&last.input, &choice.reading, &choice.text);
            if !choice.abbreviation.is_empty() {
                self.learner
                    .unrecord_choice(&choice.abbreviation, "", &choice.text);
            }
        }
        for transition in &last.transitions {
            self.learner.unrecord_transition(
                transition.context(),
                &transition.word,
                transition.times,
            );
        }
        for (typed, intended) in &last.typos {
            self.learner.unrecord_typo(typed, intended);
        }
        if let Some(phrase) = &last.phrase {
            let choice = &phrase.choice;
            if phrase.created {
                self.learner.forget(&choice.text);
                *self.correction_cache.borrow_mut() = None;
            } else {
                self.learner
                    .unrecord_choice(&phrase.key, &choice.reading, &choice.text);
                if !choice.abbreviation.is_empty() {
                    self.learner
                        .unrecord_choice(&choice.abbreviation, "", &choice.text);
                }
            }
        }
    }
}

/// 删掉重打的键串算不算「同一段拼音打错了」：都够长、不相等、编辑距离不超过 [`RETYPE_MAX_EDITS`]。
/// 差得更多的是在改别的内容，不算。
fn is_retyped(before: &str, after: &str) -> bool {
    before.len() >= RETYPE_MIN_LETTERS
        && after.len() >= RETYPE_MIN_LETTERS
        && before != after
        && edit_distance(before, after) <= RETYPE_MAX_EDITS
}

/// 跨上屏重打的键串最少几个字母才算数。
const RETYPE_MIN_LETTERS: usize = 3;

/// 跨上屏重打最多差几处编辑。
const RETYPE_MAX_EDITS: usize = 2;

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use yima_dictionary::Dictionary;

    use crate::candidate::Candidate;
    use crate::engine::Engine;
    use crate::engine::learning::Learner;

    #[derive(Default)]
    struct DemoteTracker {
        demoted: HashMap<(String, String), u32>,
    }

    impl Learner for DemoteTracker {
        fn record(&mut self, _candidate: &Candidate) {}
        fn weight(&self, _text: &str) -> u32 {
            0
        }
        fn has_weights(&self) -> bool {
            false
        }
        fn has_choices_for(&self, _input: &str) -> bool {
            false
        }
        fn demote(&mut self, input: &str, text: &str) {
            *self
                .demoted
                .entry((input.to_owned(), text.to_owned()))
                .or_default() += 1;
        }
        fn demotion(&self, input: &str, text: &str) -> u32 {
            self.demoted
                .get(&(input.to_owned(), text.to_owned()))
                .copied()
                .unwrap_or(0)
        }
    }

    fn test_engine() -> Engine {
        let dict = Dictionary::parse("沃德\two de\t8000\n我的\two de\t5000\n").unwrap();
        Engine::new(dict).with_learner(Box::new(DemoteTracker::default()))
    }

    #[test]
    fn retracted_commit_demotes_confused_word_for_same_input() {
        let mut engine = test_engine();
        engine.set_input("wode");
        let first = engine.query().unwrap().candidates.items[0].clone();
        assert_eq!(first.text, "沃德");
        let committed = engine.commit(&first);
        assert_eq!(committed, "沃德");

        // 退格删掉误选词「沃德」并重输同一拼音改选「我的」
        engine.note_backspace();
        engine.note_backspace();
        engine.set_input("wode");
        let second = engine.query().unwrap().candidates.items[1].clone();
        assert_eq!(second.text, "我的");
        let _ = engine.commit(&second);

        engine.set_input("wode");
        let after: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(&after[..2], ["我的", "沃德"]);
    }

    #[test]
    fn retracted_commit_does_not_demote_in_private_mode() {
        let mut engine = test_engine();
        engine.set_private(true);
        engine.set_input("wode");
        let first = engine.query().unwrap().candidates.items[0].clone();
        let _ = engine.commit(&first);

        engine.note_backspace();
        engine.note_backspace();
        engine.set_input("wode");
        let second = engine.query().unwrap().candidates.items[1].clone();
        let _ = engine.commit(&second);

        engine.set_input("wode");
        let after: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(&after[..2], ["沃德", "我的"]);
    }
}
