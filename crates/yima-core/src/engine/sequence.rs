//! 手动排序（Super Sequence，对齐万象拼音规则）：
//! 在当前编码下通过 `Ctrl+J`（前移）、`Ctrl+K`（后移）、`Ctrl+L`（恢复默认）、`Ctrl+P`（置顶）
//! 实时微调候选词顺序，并按 `(编码, 词)` 持久化到 `sequence.tsv`。

use std::collections::HashMap;
use std::path::PathBuf;

use super::Engine;
use crate::candidate::Candidate;

/// 置顶基准偏移：足够小以排在所有常规前移项之前；连续置顶不同词时递减，后置顶的排最前。
const PIN_BASE: i32 = -1_000_000;

/// 手动排序动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SequenceAction {
    /// `Ctrl+J`：向前/向左移一位。
    MoveForward,
    /// `Ctrl+K`：向后/向右移一位。
    MoveBackward,
    /// `Ctrl+L`：清除该词在当前编码下的手动排序，恢复默认顺序。
    Reset,
    /// `Ctrl+P`：直接置顶为当前编码首选。
    PinTop,
}

#[derive(Debug, Default)]
pub(super) struct ManualSequence {
    entries: HashMap<(String, String), i32>,
    path: Option<PathBuf>,
}

impl ManualSequence {
    pub(super) fn open(path: PathBuf) -> Self {
        let mut entries = HashMap::new();
        if let Ok(text) = std::fs::read_to_string(&path) {
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let mut parts = line.splitn(3, '\t');
                if let (Some(code), Some(word), Some(delta)) =
                    (parts.next(), parts.next(), parts.next())
                    && !code.is_empty()
                    && !word.is_empty()
                    && let Ok(delta) = delta.parse::<i32>()
                    && delta != 0
                {
                    entries.insert((code.to_owned(), word.to_owned()), delta);
                }
            }
        }
        Self {
            entries,
            path: Some(path),
        }
    }

    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut rows: Vec<(&str, &str, i32)> = self
            .entries
            .iter()
            .map(|((c, w), &d)| (c.as_str(), w.as_str(), d))
            .collect();
        rows.sort_unstable();
        let mut out = String::from("# yima manual candidate sequence (code\\tword\\tdelta)\n");
        for (code, word, delta) in rows {
            out.push_str(code);
            out.push('\t');
            out.push_str(word);
            out.push('\t');
            out.push_str(&delta.to_string());
            out.push('\n');
        }
        let _ = crate::storage::write_atomic(path, |w| {
            std::io::Write::write_all(w, out.as_bytes())
        });
    }

    pub(super) fn adjust(&mut self, code: &str, word: &str, action: SequenceAction) -> bool {
        if code.is_empty() || word.is_empty() {
            return false;
        }
        let key = (code.to_owned(), word.to_owned());
        let changed = match action {
            SequenceAction::MoveForward => {
                let cur = self.entries.get(&key).copied().unwrap_or(0);
                if cur <= PIN_BASE {
                    return false;
                }
                let next = cur.saturating_sub(1);
                if next == 0 {
                    self.entries.remove(&key);
                } else {
                    self.entries.insert(key, next);
                }
                true
            }
            SequenceAction::MoveBackward => {
                let cur = self.entries.get(&key).copied().unwrap_or(0);
                let next = if cur <= PIN_BASE {
                    1
                } else {
                    cur.saturating_add(1)
                };
                if next == 0 {
                    self.entries.remove(&key);
                } else {
                    self.entries.insert(key, next);
                }
                true
            }
            SequenceAction::Reset => self.entries.remove(&key).is_some(),
            SequenceAction::PinTop => {
                let min_pin = self
                    .entries
                    .iter()
                    .filter(|((c, _), d)| c == code && **d <= PIN_BASE)
                    .map(|(_, &d)| d)
                    .min();
                let next = min_pin.map_or(PIN_BASE, |m| m.saturating_sub(1));
                self.entries.insert(key, next);
                true
            }
        };
        if changed {
            self.save();
        }
        changed
    }

    pub(super) fn apply(
        &self,
        code: &str,
        items: &mut Vec<Candidate>,
        key_of: impl Fn(&Candidate) -> String,
    ) {
        if self.entries.is_empty() || code.is_empty() || items.len() <= 1 {
            return;
        }
        let last = (items.len() - 1) as isize;
        let mut keyed: Vec<_> = items
            .drain(..)
            .enumerate()
            .map(|(index, candidate)| {
                let stored = key_of(&candidate);
                let delta = self
                    .entries
                    .get(&(code.to_owned(), stored))
                    .copied()
                    .unwrap_or(0);
                let key = if delta <= PIN_BASE {
                    (0u8, delta as isize, 0u8, index)
                } else {
                    let target = (index as isize + delta as isize).clamp(0, last);
                    // 前移项在目标位同分时排在未动项之前，后移项排在未动项之后
                    let tie = match delta.cmp(&0) {
                        std::cmp::Ordering::Less => 0u8,
                        std::cmp::Ordering::Equal => 1u8,
                        std::cmp::Ordering::Greater => 2u8,
                    };
                    (1u8, target, tie, index)
                };
                (key, candidate)
            })
            .collect();
        keyed.sort_by_key(|(key, _)| *key);
        items.extend(keyed.into_iter().map(|(_, candidate)| candidate));
    }
}

impl Engine {
    /// 绑定手动排序持久化文件（如 `<user>/records/sequence.tsv`）并载入已有记录。
    pub fn with_sequence_file(mut self, path: PathBuf) -> Self {
        self.sequences = ManualSequence::open(path);
        self
    }

    /// 按 Super Sequence 规则调整当前作用域下指定候选词的顺序，并落盘。
    pub fn adjust_sequence(&mut self, candidate: &Candidate, action: SequenceAction) -> bool {
        let code = self.composition.scope().to_owned();
        let word = self.stored_text(candidate);
        let changed = self.sequences.adjust(&code, &word, action);
        if changed {
            self.invalidate_choice_snapshot();
        }
        changed
    }

    pub(super) fn apply_sequences(&self, items: &mut Vec<Candidate>) {
        let code = self.composition.scope();
        self.sequences
            .apply(code, items, |candidate| self.stored_text(candidate));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yima_dictionary::Dictionary;

    #[test]
    fn super_sequence_moves_pins_resets_and_persists() {
        let dir = std::env::temp_dir().join("yima-test-super-sequence");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("sequence.tsv");
        let dict = "你\tni\t5000\n尼\tni\t4000\n拟\tni\t3000\n泥\tni\t2000\n";
        let mut engine =
            Engine::new(Dictionary::parse(dict).unwrap()).with_sequence_file(path.clone());
        engine.push('n');
        engine.push('i');

        let texts = |e: &Engine| -> Vec<String> {
            e.query()
                .unwrap()
                .candidates
                .items
                .into_iter()
                .map(|c| c.text)
                .collect()
        };
        assert_eq!(texts(&engine), vec!["你", "尼", "拟", "泥"]);

        // Ctrl+J：把第 3 个「拟」前移 1 位
        let target = engine.query().unwrap().candidates.items[2].clone();
        assert!(engine.adjust_sequence(&target, SequenceAction::MoveForward));
        assert_eq!(texts(&engine), vec!["你", "拟", "尼", "泥"]);

        // Ctrl+P：把「泥」直接置顶
        let mud = engine.query().unwrap().candidates.items[3].clone();
        assert!(engine.adjust_sequence(&mud, SequenceAction::PinTop));
        assert_eq!(texts(&engine)[0], "泥");

        // 重新加载后持久化生效
        let mut reloaded = Engine::new(Dictionary::parse(dict).unwrap()).with_sequence_file(path);
        reloaded.push('n');
        reloaded.push('i');
        assert_eq!(texts(&reloaded)[0], "泥");

        // Ctrl+L：恢复「泥」默认排序
        let mud = reloaded.query().unwrap().candidates.items[0].clone();
        assert!(reloaded.adjust_sequence(&mud, SequenceAction::Reset));
        assert_eq!(texts(&reloaded), vec!["你", "拟", "尼", "泥"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ctrl_j_overrides_pinned_shortcodes_custom_phrases_user_words_and_scheme_dicts() {
        let base = Dictionary::parse("基础\tni hao\t90000\n").unwrap();
        let scheme = Dictionary::parse("方案\tni hao\t10\n").unwrap();
        let mut engine = Engine::new(base);
        engine.set_extra_dictionaries_with_scheme_tail(vec![scheme], 1);
        engine.set_user_word_priority_top(true);
        engine
            .set_custom_phrases(vec![crate::CustomPhrase::new("nihao", "自定义")])
            .unwrap();
        engine.set_shortcodes(crate::ShortcodeTable::parse_text("nihao\t简码\n"));
        engine.set_input("nihao");

        let before: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(&before[..4], ["简码", "自定义", "方案", "基础"]);

        // 对普通候选「方案」连续 Ctrl+J 前移两次，必须越过置顶「自定义」和置顶「简码」成为首位
        let scheme_cand = engine.query().unwrap().candidates.items[2].clone();
        assert!(engine.adjust_sequence(&scheme_cand, SequenceAction::MoveForward));
        assert!(engine.adjust_sequence(&scheme_cand, SequenceAction::MoveForward));
        let after_j: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(&after_j[..3], ["方案", "简码", "自定义"]);

        // 对置顶「简码」按 Ctrl+K 后移，也能退到「自定义」后面
        let shortcode_cand = engine.query().unwrap().candidates.items[1].clone();
        assert!(engine.adjust_sequence(&shortcode_cand, SequenceAction::MoveBackward));
        let after_k: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(&after_k[..3], ["方案", "自定义", "简码"]);
    }
}
