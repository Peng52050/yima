//! 形码的按键规则：纯形码与混输分别启用自动上屏和顶字，标点与空码只用于纯形码。
//!
//! 判断在 Core，动作分两种：顶字上屏的是壳里的高亮候选（用户可能挪过高亮），所以只告诉壳该不该顶；
//! 自动上屏发生在刚敲完一键、还没有可挪的高亮时，Core 直接按首选上屏。

use super::Engine;
use super::ding_42_selection::Ding42Selection;
use crate::candidate::{Candidate, CandidateKind};
use crate::code_scheme::{CodeInputMode, CodeScheme, EmptyCodeAction};

impl Engine {
    /// 当前纯形码方案是否显式支持顶功切换。
    pub fn supports_ding_toggle(&self) -> bool {
        !self.phonetic
            && self.code.as_ref().is_some_and(|scheme| {
                scheme.toggle_ding_mode
                    && scheme.key == "yima_yi"
                    && scheme.ding_42
                    && scheme.ding_rule.pattern == "AUBB"
                    && !scheme.wubi_phrases
                    && matches!(
                        scheme.input_mode,
                        CodeInputMode::DingSet | CodeInputMode::Fixed3
                    )
                    && scheme.ding_rule.category == crate::DingCategory::Hybrid
                    && scheme.ding_rule.validate().is_ok()
            })
    }

    /// 配对规则是否处于临时切换后的模式（未写入任何配置）。
    pub fn ding_toggle_overridden(&self) -> bool {
        self.code
            .as_ref()
            .is_some_and(|scheme| scheme.ding_previous_mode.is_some())
    }

    /// 会话内切换，不改写方案或用户配置；再次切换时恢复原来的模式与规则。
    pub fn toggle_ding_42_fixed3(&mut self) -> Option<(&'static str, &'static str)> {
        if self.english_mode || !self.composition.is_empty() || !self.supports_ding_toggle() {
            return None;
        }
        let scheme = self.code.as_mut()?;
        if let Some(previous) = scheme.ding_previous_mode.take() {
            scheme.set_input_mode(previous);
        } else {
            scheme.ding_previous_mode = Some(scheme.input_mode);
            scheme.set_input_mode(if scheme.input_mode == CodeInputMode::Fixed3 {
                CodeInputMode::DingSet
            } else {
                CodeInputMode::Fixed3
            });
        }
        if scheme.input_mode == CodeInputMode::Fixed3 {
            Some(("fixed_3", "奕码 · 三定（最长 3 码）"))
        } else {
            Some(("ding_set", "奕码 · 四二顶（四键顶前二）"))
        }
    }

    /// 当前形码方案是否把非字母符号键 `c`（如 `` ` ``、`;`、`/`、`\`）当作编码键使用。
    pub fn code_accepts_extra_key(&self, c: char) -> bool {
        !self.english_mode
            && self.aux_code.is_none()
            && !self.expression_mode()
            && !self.question_mode()
            && !self.raw_mode()
            && self.code.as_ref().is_some_and(|scheme| {
                // 易码分号词组必须由独立、已核验的词组表启用，切换或覆盖规则也不能开放通道。
                !(c == ';' && matches!(scheme.key.as_str(), "yima_easy" | "yima_easy_fixed3"))
                    && scheme.table.has_extra_key(c)
            })
    }

    /// 标准逸码不占用无映射键，且可禁止空缓冲的小码起头。
    pub fn standard_yima_passes_key(&self, c: char) -> bool {
        let Some(scheme) = self.code.as_ref().filter(|scheme| scheme.standard_yima()) else {
            return false;
        };
        if self.phonetic
            || self.english_mode
            || self.aux_code.is_some()
            || self.raw_mode()
            || self.expression_mode()
            || self.question_mode()
        {
            return false;
        }
        let c = c.to_ascii_lowercase();
        let rule = &scheme.ding_rule;
        let minor = rule.minor_keys.contains(c);
        // 不接管标点等其他命令键；码表已声明的扩展键属于形码路径。
        (c.is_ascii_lowercase() || scheme.table.has_extra_key(c))
            && ((!rule.major_keys.contains(c) && !minor)
                || (minor && rule.forbid_minor_start && self.composition.is_empty()))
    }

    /// 标准逸码顶出只允许提交当前完整高亮词，不能取尚未打完的前缀候选。
    pub fn code_accepts_highlighted_top(&self, candidate: &Candidate) -> bool {
        !self.requires_exact_ding_top()
            || (candidate.kind == CandidateKind::Code
                && candidate
                    .aux_code
                    .as_deref()
                    .is_none_or(|code| code == self.composition.scope())
                && self
                    .code_hits(self.composition.scope(), super::MAX_CANDIDATES)
                    .iter()
                    .any(|hit| hit.exact && self.traditional.convert(hit.text) == candidate.text))
    }

    pub fn requires_exact_ding_top(&self) -> bool {
        !self.phonetic
            && self.code_input().is_some_and(|scheme| {
                scheme.standard_yima()
                    || (scheme.key == "yima_yi"
                        && scheme.ding_42
                        && scheme.input_mode == CodeInputMode::Fixed3)
            })
    }

    /// 第三个字母进缓冲前，记录壳确认是手动导航的二码选择。
    /// 用户导航到的前缀或其他来源不会降级为默认自动选字。
    pub fn protect_ding_42_selection(
        &mut self,
        third: char,
        navigated: bool,
        selected: Option<&Candidate>,
    ) {
        let Some(scheme) = self.code_input() else {
            return;
        };
        let scope = self.composition.scope();
        if self.phonetic
            || !scheme.ding_42_active()
            || scope.len() != 2
            || !scope.bytes().all(|b| b.is_ascii_lowercase())
            || !third.is_ascii_lowercase()
        {
            return;
        }
        self.ding_42_selection = navigated.then(|| {
            let word = selected.and_then(|candidate| {
                if candidate.kind != CandidateKind::Code
                    || candidate
                        .aux_code
                        .as_deref()
                        .is_some_and(|code| code != scope)
                {
                    return None;
                }
                let hits = self.code_hits(scope, super::MAX_CANDIDATES);
                let mut matching = hits.iter().filter(|hit| {
                    hit.exact && self.traditional.convert(hit.text) == candidate.text
                });
                let exact = matching.next()?;
                // 简繁转换可能把两条不同词变成同一个显示文本，不能因此选错。
                matching.next().is_none().then(|| exact.text.to_owned())
            });
            Ding42Selection {
                scheme: scheme.key.clone(),
                after_third: format!("{scope}{third}"),
                word,
            }
        });
    }

    /// 基础 42 顶：第四个连续字母抵达时，提交前二并保留后二。
    /// 用户明确导航至二码项时优先复核其身份，否则只接受精确唯一项。
    /// 返回 Some 时已消费新键，壳不得再次 push。
    pub fn commit_ding_42(&mut self, c: char) -> Option<String> {
        self.commit_protected_ding_42(c, false)
    }

    pub fn commit_protected_ding_42(
        &mut self,
        c: char,
        navigated_after_third: bool,
    ) -> Option<String> {
        let scheme = self.code_input()?;
        let scope = self.composition.scope();
        if self.phonetic
            || !scheme.ding_42_active()
            || !scheme.top
            || scope.len() != 3
            || !scope.bytes().all(|b| b.is_ascii_lowercase())
            || !c.is_ascii_lowercase()
        {
            return None;
        }
        let prefix = &scope[..2];
        if navigated_after_third {
            return None;
        }
        let hits = self.code_hits(prefix, super::MAX_CANDIDATES);
        let text = if let Some(saved) = &self.ding_42_selection {
            if saved.scheme != scheme.key || saved.after_third != scope {
                return None;
            }
            let word = saved.word.as_deref()?;
            hits.iter().find(|hit| hit.exact && hit.text == word)?.text
        } else {
            if !self.shortcodes.lookup(prefix).is_empty() || self.has_custom_phrase_code(prefix) {
                return None;
            }
            let mut exact = hits.iter().filter(|hit| hit.exact);
            let first = exact.next()?;
            if exact.next().is_some() {
                return None;
            }
            first.text
        };
        let candidate = Candidate {
            text: self.traditional.convert_remember(text),
            kind: CandidateKind::Code,
            syllables: Vec::new(),
            reading: None,
            translation: None,
            aux_code: scheme.show_code.then(|| prefix.to_owned()),
        };
        let third = scope.as_bytes()[2] as char;
        self.ding_42_selection = None;
        self.composition.backspace();
        let committed = self.commit(&candidate);
        self.push(third);
        self.push(c);
        Some(committed)
    }

    fn commit_top_candidate(&mut self, candidate: &Candidate) -> String {
        self.ding_42_selection = None;
        self.invalidate_choice_snapshot();
        let text = self.commit_with(
            candidate,
            super::input_log::InputSource::from(candidate.kind),
            None,
        );
        self.take_held() + &text
    }

    /// 无格式顶功（二三四混顶 / 小锋顶）：在允许同前缀多码长共存下，按 DP 最优切分结合前瞻窗口
    /// 或无后续合法切分路径，自动把已定界的最左段顶上屏并保留余串继续组句（回溯顶屏）。
    /// 返回 `Some` 时仅消费已定界前缀，`c` 仍需调用方照常 `push(c)`。
    pub fn try_no_pattern_top(&mut self, c: char) -> Option<String> {
        if self.phonetic
            || self.english_mode
            || self.aux_code.is_some()
            || self.making_word
            || self.raw_mode()
            || self.expression_mode()
            || self.question_mode()
        {
            return None;
        }
        let scheme = self.code.as_ref()?.clone();
        if !scheme.no_pattern_active() || !scheme.table.accepts_key(c) {
            return None;
        }
        let scope = self.composition.scope().to_owned();
        if scope.is_empty() {
            return None;
        }
        let next_keys = format!("{scope}{c}");
        let next_paths = self.no_pattern_dp(&next_keys, &scheme);
        if next_paths.is_empty() {
            let cur_paths = self.no_pattern_dp(&scope, &scheme);
            let best = cur_paths.first()?;
            let word: String = best.segments.iter().map(|s| s.text.as_str()).collect();
            if word.is_empty() {
                return None;
            }
            let codes: String = best
                .segments
                .iter()
                .map(|s| s.code.as_str())
                .collect::<Vec<_>>()
                .join("'");
            let candidate = Candidate {
                text: self.traditional.convert_remember(&word),
                kind: CandidateKind::Code,
                syllables: Vec::new(),
                reading: None,
                translation: None,
                aux_code: scheme.show_code.then_some(codes),
            };
            let committed = self.commit_top_candidate(&candidate);
            return Some(committed);
        }
        let best = &next_paths[0];
        if best.segments.len() < 2 {
            return None;
        }
        let seg0 = &best.segments[0];
        if !seg0.exact || seg0.end == 0 || seg0.end > scope.len() {
            return None;
        }
        let window_limit = scheme.effective_code_length().saturating_mul(2).max(6);
        let unambiguous_head = next_paths
            .iter()
            .all(|p| p.segments.first().is_some_and(|s| s.end == seg0.end))
            && next_keys
                .get(..seg0.end + 1)
                .is_some_and(|ext| self.code_hits(ext, 1).is_empty());
        if next_keys.len() < window_limit && !unambiguous_head {
            return None;
        }
        let candidate = Candidate {
            text: self.traditional.convert_remember(&seg0.text),
            kind: CandidateKind::Code,
            syllables: Vec::new(),
            reading: None,
            translation: None,
            aux_code: Some(seg0.code.clone()),
        };
        let committed = self.commit_top_candidate(&candidate);
        Some(committed)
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
        if !self.phonetic && scheme.no_pattern_active() {
            return false;
        }
        if !self.phonetic && scheme.standard_yima() {
            let c = c.to_ascii_lowercase();
            return scheme.top
                && scheme.standard_yima_end(scope)
                && scheme.ding_rule.allows(0, c)
                && !scheme.ding_rule.allows(scope.len(), c)
                && self.code_hits(scope, 1).iter().any(|hit| hit.exact);
        }
        if !self.phonetic
            && scheme.key == "yima_yi"
            && scheme.ding_42
            && scheme.input_mode == CodeInputMode::Fixed3
        {
            return scope.len() == 3 && self.code_hits(scope, 1).iter().any(|hit| hit.exact);
        }
        if !self.phonetic && scheme.ding_42_active() {
            return false; // 已由 commit_ding_42 按前二分段，禁止用传统顶字逻辑提交整段。
        }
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
            CodeInputMode::DingNoPattern => false,
            CodeInputMode::Auto => scheme.top && scope.len() >= scheme.code_length,
        };
        if by_mode {
            return true;
        }
        let transient_fixed3 =
            scheme.input_mode == CodeInputMode::Fixed3 && scheme.ding_previous_mode.is_some();
        if scheme.ding_rule.no_conflict_top && !transient_fixed3 {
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
        if !self.phonetic && scheme.ding_42_active() {
            return None;
        }
        let scope = self.composition.scope();
        if !self.phonetic && scheme.no_pattern_active() {
            let paths = self.no_pattern_dp(scope, scheme);
            if paths.iter().any(|p| p.segments.len() >= 2) {
                return None;
            }
        }
        let enabled = if self.phonetic {
            scheme.mixed_auto_commit
        } else {
            if scheme.key == "yima_yi" && scheme.ding_42 {
                scheme.auto_commit && scheme.input_mode == CodeInputMode::Fixed3
            } else {
                scheme.auto_commit
                    || matches!(
                        scheme.input_mode,
                        CodeInputMode::Fixed3 | CodeInputMode::Fixed4
                    )
            }
        };
        let target_len = if !self.phonetic
            && scheme.input_mode.fixed_len().is_none()
            && scheme.ding_rule.unique_auto_commit_len > 0
        {
            scheme.ding_rule.unique_auto_commit_len
        } else {
            scheme.effective_code_length()
        };
        let standard = !self.phonetic && scheme.standard_yima();
        if !enabled
            || (standard && !scheme.standard_yima_end(scope))
            || (!standard && scope.len() != target_len)
        {
            return None;
        }
        self.code_input()?;
        let hits = self.code_hits(scope, 2);
        if !matches!(hits.as_slice(), [only] if only.exact) {
            return None;
        }
        // 走一遍完整查询：上屏要的是出 Core 的那份候选（繁体输出开着时是繁体）
        let candidates = self.query().ok()?.candidates.items;
        if standard && candidates.len() != 1 {
            return None;
        }
        let first = candidates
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
        if !self.reverse_cfg.enabled
            || self.phonetic
            || self.english_mode
            || self.aux_code.is_some()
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

#[cfg(test)]
mod no_pattern_tests {
    use super::*;
    use crate::code_scheme::DingCategory;
    use yima_dictionary::CodeTable;

    fn no_pattern_engine(tsv: &str) -> Engine {
        let table = CodeTable::parse(tsv).unwrap();
        let mut scheme = CodeScheme::new("xiaofeng_test", table);
        scheme.input_mode = CodeInputMode::DingNoPattern;
        scheme.ding_rule.category = DingCategory::NoPattern;
        scheme.ding_rule.major_keys = "abcdefghijklmnopqrstuvwxyz".into();
        scheme.ding_rule.minor_keys.clear();
        scheme.top = true;
        let dict = yima_dictionary::Dictionary::parse("你\tni\t1000\n").unwrap();
        let mut engine = Engine::new(dict);
        engine.set_code_scheme(Some(scheme));
        engine.set_phonetic(false);
        engine
    }

    #[test]
    fn no_pattern_settled_prefix_tops_without_ab_split() {
        // 全字母可用、无 A/B 分区：`abc` 后敲 `d`，若 `abcd` 无任何前缀则立刻顶出 `他`
        let mut eng = no_pattern_engine("他\tabc\t500\n的\tdefg\t500\n");
        for ch in ['a', 'b', 'c'] {
            assert!(eng.try_no_pattern_top(ch).is_none());
            eng.push(ch);
        }
        assert_eq!(eng.try_no_pattern_top('d').as_deref(), Some("他"));
        eng.push('d');
        assert_eq!(eng.composition().scope(), "d");
    }

    #[test]
    fn no_pattern_backtrack_window_disambiguates_3_plus_4_and_tops_first_segment() {
        // 核心场景：`abc+defg` (3+4) 与 `abcd+efg` (4+3) 共存时，先保留在 7 键窗口内整句 DP 择优，第 8 键到达时顶出首段
        let mut eng = no_pattern_engine(
            "中\tabc\t5000\n国\tdefg\t5000\n甲\tabcd\t10\n乙\tefg\t10\n人\th\t5000\n",
        );
        for ch in ['a', 'b', 'c', 'd', 'e', 'f', 'g'] {
            assert_eq!(
                eng.try_no_pattern_top(ch),
                None,
                "key {ch} should stay in 7-key DP window"
            );
            eng.push(ch);
        }
        let q = eng.query().unwrap();
        assert_eq!(q.candidates.items[0].text, "中国");
        assert_eq!(q.typed_display.as_deref(), Some("abc'defg"));

        // 第 8 键到达（窗口达 8 码）：自动顶出首段 `中`，缓冲精确保留 `defg` + `h`
        assert_eq!(eng.try_no_pattern_top('h').as_deref(), Some("中"));
        eng.push('h');
        assert_eq!(eng.composition().scope(), "defgh");
        let q2 = eng.query().unwrap();
        assert_eq!(q2.candidates.items[0].text, "国人");
    }
}
