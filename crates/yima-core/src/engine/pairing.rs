//! 成对符号（#928）的引擎入口：壳在一个符号要上屏前问 [`Engine::pair_punctuation`]，没在组句时按退格问 [`Engine::pair_backspace`]。
//! 规则在 [`crate::punctuation::Pairs`]。

use super::Engine;
use crate::punctuation::{PairEdit, RimePunctuation, RimePunctuationRule};

impl Engine {
    /// 成对符号开关：`chinese` 是总开关（管中文与日文模式），`english` 管英文模式且只在总开关打开时生效。
    pub fn set_pair_punctuation(&mut self, chinese: bool, english: bool) {
        self.pair_punctuation = (chinese, chinese && english);
    }

    /// 配置被单独关闭的预设左符号，以及额外启用的自定义配对（如 `**` ↔ `**`、`$` ↔ `$`）。
    pub fn set_pair_rules(&mut self, disabled: Vec<char>, custom: Vec<(String, String)>) {
        self.punctuation.pairs().configure(disabled, custom);
    }

    /// 符号 `text` 要上屏了（中文模式是转好的全角标点，英文模式是原字符）；`english` 是当前在英文模式。
    /// 返回 `None` 照常上屏，否则按 [`PairEdit`] 改文档。补上的右半边不管开关，敲到时都跳过。
    pub fn pair_punctuation(&mut self, text: &str, english: bool) -> Option<PairEdit> {
        let enabled = if english {
            self.pair_punctuation.1
        } else {
            self.pair_punctuation.0
        };
        self.punctuation.pair(text, enabled)
    }

    /// 安装设置页已校验的 Rime 全／半角自定义标点；空串恢复原行为。
    pub fn set_rime_punctuation(&mut self, source: &str) {
        let parsed = RimePunctuation::parse(source).unwrap_or_default();
        if self.rime_punctuation != parsed {
            self.rime_punctuation = parsed;
            self.reset_rime_punctuation_state();
        }
    }

    /// 安装后台已验证的文件覆盖层；空表回退到设置里的规则。
    pub fn apply_rime_punctuation_file(&mut self, next: RimePunctuation) {
        if self.rime_punctuation_file != next {
            self.rime_punctuation_file = next;
            self.reset_rime_punctuation_state();
        }
    }

    fn reset_rime_punctuation_state(&mut self) {
        if self.active_rime_choices.take().is_some() {
            self.composition.clear();
        }
        self.punctuation.pairs().clear();
    }

    fn rime_rule(&self, ch: char, full: bool) -> Option<&RimePunctuationRule> {
        self.rime_punctuation_file
            .get(ch, full)
            .or_else(|| self.rime_punctuation.get(ch, full))
    }

    pub fn has_rime_punctuation(&self, c: char, full: bool) -> bool {
        let full = full && !self.half_width_symbols.contains(&c);
        self.rime_rule(c, full).is_some()
    }

    /// 一个带多个可选值的标点键进入既有候选选择界面。
    pub fn begin_rime_choices(&mut self, key: char, full: bool, english: bool) -> bool {
        if english && !full {
            return false;
        }
        let full = full && !self.half_width_symbols.contains(&key);
        if !self.composition.is_empty()
            || !matches!(
                self.rime_rule(key, full),
                Some(RimePunctuationRule::Choices(_))
            )
        {
            return false;
        }
        self.push(key);
        self.active_rime_choices = Some((key, full, english));
        true
    }

    pub(crate) fn rime_choices(&self) -> Option<&[String]> {
        let (key, full, _) = self.active_rime_choices?;
        let mut current = self.composition.scope().chars();
        if current.next() != Some(key) || current.next().is_some() {
            return None;
        }
        let RimePunctuationRule::Choices(choices) = self.rime_rule(key, full)? else {
            return None;
        };
        Some(choices)
    }

    pub fn in_rime_choices(&self) -> bool {
        self.rime_choices().is_some()
    }

    pub fn rime_choices_english(&self) -> bool {
        self.in_rime_choices()
            && self
                .active_rime_choices
                .is_some_and(|(_, _, english)| english)
    }

    /// 返回配置项对应的文字及光标操作；壳不可移动光标时只上屏左符号。
    pub fn rime_punctuation(
        &mut self,
        c: char,
        full: bool,
        english: bool,
        can_pair: bool,
    ) -> Option<PairEdit> {
        if english && !full {
            return None;
        }
        let full = full && !self.half_width_symbols.contains(&c);
        if c == '.' && self.punctuation.after_ascii_digit() {
            return None;
        }
        let rule = self.rime_rule(c, full)?.clone();
        let enabled = if english {
            self.pair_punctuation.1
        } else {
            self.pair_punctuation.0
        };
        let edit = match rule {
            RimePunctuationRule::Choices(_) => return None,
            RimePunctuationRule::Commit(text) => {
                self.punctuation.note_committed(&text);
                if can_pair && let Some(edit) = self.pair_punctuation(&text, english) {
                    edit
                } else {
                    PairEdit::Insert { text, back: 0 }
                }
            }
            RimePunctuationRule::Pair(left, right) => {
                self.punctuation.note_committed(&left.to_string());
                if can_pair {
                    self.punctuation.explicit_pair(left, right, enabled)
                } else {
                    PairEdit::Insert {
                        text: left.to_string(),
                        back: 0,
                    }
                }
            }
        };
        self.chain.reset();
        Some(edit)
    }

    /// 从符号引导确认后识别单个开符号，或已经由码表给出的完整已知括号对。
    pub fn committed_symbol_pair(&mut self, text: &str, english: bool) -> Option<PairEdit> {
        let mut chars = text.chars();
        let first = chars.next()?;
        if let Some(second) = chars.next() {
            let enabled = if english {
                self.pair_punctuation.1
            } else {
                self.pair_punctuation.0
            };
            if chars.next().is_none() && enabled && self.punctuation.committed_pair(first, second) {
                return Some(PairEdit::Insert {
                    text: text.to_owned(),
                    back: 1,
                });
            }
            return None;
        }
        self.pair_punctuation(text, english)
    }

    /// 没在组句时按了退格：刚补完一对、中间什么都没打时返回这一对，壳核对光标前后正是它们就一起删，
    /// 对不上就照常退格。
    pub fn pair_backspace(&mut self) -> Option<(char, char)> {
        self.punctuation.pairs().backspace()
    }
}

#[cfg(test)]
mod wh3_english_punctuation_tests {
    use crate::{Engine, PairEdit};
    use yima_dictionary::Dictionary;

    #[test]
    fn english_half_width_skips_rime_half_shape_punctuation() {
        let mut engine = Engine::new(Dictionary::default());
        engine.set_rime_punctuation("half_shape:\n  ',': { commit: '，' }\n  '/': [ '、', '／' ]\n");
        assert_eq!(
            engine.rime_punctuation(',', false, false, false),
            Some(PairEdit::Insert {
                text: "，".to_owned(),
                back: 0
            })
        );
        assert_eq!(engine.rime_punctuation(',', false, true, false), None);
        assert!(!engine.begin_rime_choices('/', false, true));
    }
}
