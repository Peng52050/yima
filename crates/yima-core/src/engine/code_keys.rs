//! 形码的按键规则：纯形码与混输分别启用自动上屏和顶字，标点与空码只用于纯形码。
//!
//! 判断在 Core，动作分两种：顶字上屏的是壳里的高亮候选（用户可能挪过高亮），所以只告诉壳该不该顶；
//! 自动上屏发生在刚敲完一键、还没有可挪的高亮时，Core 直接按首选上屏。

use super::Engine;
use crate::candidate::CandidateKind;
use crate::code_scheme::{CodeInputMode, CodeScheme, EmptyCodeAction};

impl Engine {
    /// 在当前形码方案的「42顶（AUBB）」与「3定（fixed_3）」之间即时热切换；
    /// 仅在已挂载形码方案时生效，返回切换后的 `(mode_key, 提示文案)`。
    pub fn toggle_ding_42_fixed3(&mut self) -> Option<(&'static str, &'static str)> {
        let scheme = self.code.as_mut()?;
        if scheme.input_mode == CodeInputMode::Fixed3 {
            scheme.input_mode = CodeInputMode::DingSet;
            if scheme.ding_rule.pattern.is_empty() || scheme.ding_rule.major_keys.is_empty() {
                scheme.ding_rule = crate::BUILTIN_DING_PRESETS[1].to_rule();
            } else {
                scheme.ding_rule.category = crate::DingCategory::Hybrid;
                scheme.ding_rule.pattern = "AUBB".to_owned();
                scheme.ding_rule.unique_auto_commit_len = 3;
            }
            Some(("ding_set", "已切换：42顶（AUBB）"))
        } else {
            scheme.input_mode = CodeInputMode::Fixed3;
            Some(("fixed_3", "已切换：3定（三码定长）"))
        }
    }

    /// 当前形码方案是否把非字母符号键 `c`（如 `` ` ``、`;`、`/`、`\`）当作编码键使用。
    pub fn code_accepts_extra_key(&self, c: char) -> bool {
        !self.english_mode
            && self.aux_code.is_none()
            && !self.expression_mode()
            && !self.question_mode()
            && !self.raw_mode()
            && self
                .code
                .as_ref()
                .is_some_and(|scheme| scheme.table.has_extra_key(c))
    }

    /// 敲 `c` 之前要不要先顶字：方案开着顶字、编码已满码长且有候选、`c` 是合法编码键。
    /// 是的话壳先把高亮候选上屏，再把 `c` 收进缓冲区，它就是下一段编码的第一个键。
    pub fn code_tops(&self, c: char) -> bool {
        let Some(scheme) = self.code_input() else {
            return false;
        };
        if !scheme.table.accepts_key(c) {
            return false;
        }
        let scope = self.composition.scope();
        if self.code_hits(scope, 1).is_empty() {
            return false;
        }
        if self.phonetic {
            return scheme.mixed_top && scope.len() >= scheme.effective_code_length();
        }
        let by_mode = match scheme.input_mode {
            CodeInputMode::Fixed3 | CodeInputMode::Fixed4 => {
                scope.len() >= scheme.effective_code_length()
            }
            CodeInputMode::DingSet => {
                if scheme.ding_rule.category == crate::DingCategory::PrefixCode {
                    self.code_hits(&format!("{scope}{c}"), 1).is_empty()
                } else {
                    !scheme.ding_rule.allows(scope.chars().count(), c)
                }
            }
            CodeInputMode::DingSparse => self.code_hits(&format!("{scope}{c}"), 1).is_empty(),
            CodeInputMode::Auto => scheme.top && scope.len() >= scheme.code_length,
        };
        if by_mode {
            return true;
        }
        if scheme.ding_rule.no_conflict_top {
            let hits = self.code_hits(scope, 2);
            if matches!(hits.as_slice(), [only] if only.exact)
                && self.code_hits(&format!("{scope}{c}"), 1).is_empty()
            {
                return true;
            }
        }
        scheme.empty_action == EmptyCodeAction::CommitPrev
            && self.code_hits(&format!("{scope}{c}"), 1).is_empty()
    }

    /// 方案开着自动上屏、编码刚好满码长且这个全码只有一个词时把它上屏，返回上屏的文本（与 [`Self::commit`] 一样）。
    /// 壳在每次把字母收进缓冲区之后调。同码的自定义短语排在它前面时不自动上屏，留给用户选。
    pub fn commit_unique_code(&mut self) -> Option<String> {
        let scheme = self.code.as_ref()?;
        let scope = self.composition.scope();
        let enabled = if self.phonetic {
            scheme.mixed_auto_commit
        } else {
            scheme.auto_commit
                || matches!(
                    scheme.input_mode,
                    CodeInputMode::Fixed3 | CodeInputMode::Fixed4
                )
        };
        let target_len = if !self.phonetic && scheme.ding_rule.unique_auto_commit_len > 0 {
            scheme.ding_rule.unique_auto_commit_len
        } else {
            scheme.effective_code_length()
        };
        if !enabled || scope.len() != target_len {
            return None;
        }
        self.code_input()?;
        let hits = self.code_hits(scope, 2);
        if !matches!(hits.as_slice(), [only] if only.exact) {
            return None;
        }
        // 走一遍完整查询：上屏要的是出 Core 的那份候选（繁体输出开着时是繁体）
        let first = self
            .query()
            .ok()?
            .candidates
            .items
            .into_iter()
            .next()
            .filter(|candidate| candidate.kind == CandidateKind::Code)?;
        Some(self.commit(&first))
    }

    /// 满码空码（敲错全码、码表无候选）后再敲字母：纯形码且开启 `clear_on_empty` 时先清空错码再收进这个字母重起，
    /// 不必连按退格（#1001）。混输与 `z` 临时拼音不触发。
    pub fn code_clears_empty(&self, c: char) -> bool {
        let Some(scheme) = self.code_input() else {
            return false;
        };
        if self.phonetic || !scheme.table.accepts_key(c) {
            return false;
        }
        let scope = self.composition.scope();
        if scheme.empty_action == EmptyCodeAction::Clear {
            return !scope.is_empty() && self.code_hits(scope, 1).is_empty();
        }
        scheme.clear_on_empty
            && scope.len() >= scheme.effective_code_length()
            && self.code_hits(scope, 1).is_empty()
    }

    /// 纯形码且 `empty_action = Block` 时，若敲下 `c` 会导致当前缓冲无候选，拦截该按键。
    pub fn code_blocks_empty(&self, c: char) -> bool {
        let Some(scheme) = self.code.as_ref() else {
            return false;
        };
        if self.phonetic
            || self.english_mode
            || self.aux_code.is_some()
            || self.expression_mode()
            || self.question_mode()
            || self.raw_mode()
            || scheme.empty_action != EmptyCodeAction::Block
            || !scheme.table.accepts_key(c)
        {
            return false;
        }
        let next = format!("{}{c}", self.composition.scope());
        self.wubi_temp_pinyin(&next).is_none() && self.code_hits(&next, 1).is_empty()
    }

    /// 纯形码下以 `[reverse_lookup] pinyin_prefix`（缺省 `z`）引出的临时拼音反查：
    /// 对 `wubi_phrases` 方案或码表中不以该前缀起码的任意形码方案均生效（`zhao` → 查拼音 `hao` 并回显编码，#355）。
    pub(in crate::engine) fn wubi_temp_pinyin<'a>(&self, keys: &'a str) -> Option<&'a str> {
        if !self.reverse_cfg.enabled || self.phonetic || self.english_mode || self.aux_code.is_some()
        {
            return None;
        }
        let scheme = self.code.as_ref()?;
        let pfx = self.reverse_cfg.pinyin_prefix.as_str();
        if pfx.is_empty() {
            return None;
        }
        let body = keys.strip_prefix(pfx)?;
        let allowed_prefix = scheme.wubi_phrases
            || ((pfx != "z" || !self.reverse_tables.is_empty())
                && scheme.table.lookup(pfx, 1).is_empty());
        (allowed_prefix
            && !body.is_empty()
            && body.bytes().all(|b| b.is_ascii_lowercase() || b == b'\''))
        .then_some(body)
    }

    /// 只用形码、缓冲区里是一段编码。壳据此按五笔的习惯处理两件事：
    /// 会转全角的标点总是先把高亮候选上屏再补标点（不看 `[general] punct_commits`），
    /// 编码查不到词（空码）时空格与标点把编码清掉，不把字母原样打进正文。
    pub fn composing_code(&self) -> bool {
        !self.phonetic && self.code_input().is_some()
    }

    /// 这些规则生效的前提：不在英文 / 辅码态、非 `z` 临时拼音、
    /// 光标在末尾、缓冲区全是字母（问字的 `?`、直输段的 `-` 都不算编码）。
    fn code_input(&self) -> Option<&CodeScheme> {
        let scheme = self.code.as_ref()?;
        let text = self.composition.text();
        let plain = !self.english_mode
            && self.aux_code.is_none()
            && self.composition.cursor() == text.len()
            && !text.is_empty()
            && text.chars().all(|c| scheme.table.accepts_key(c))
            && self.wubi_temp_pinyin(text).is_none();
        plain.then_some(scheme)
    }
}
