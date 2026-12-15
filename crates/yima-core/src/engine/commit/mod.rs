//! 上屏：按候选消耗缓冲区、对齐音节、学习与撤销、自动造词；各步拆在同目录的子模块里。

use std::path::Path;

use super::input_log::InputSource;
use super::learning::Learner;
use super::user_words_yaml::{
    MadeWord, USER_WORDS_YAML_FILE, UserWordCodeRule, append_user_word_yaml, format_user_word_code,
    load_user_words_yaml,
};
use super::{BUFFER_PHRASE_MAX_CHARS, EXPLICIT_TRANSITION_WEIGHT, Engine, SENTENCE_WORD_MAX_CHARS};
use crate::candidate::{Candidate, CandidateKind, Language};
use crate::engine::keys::reading_key;
use crate::sentence;

mod align;
mod auto_phrase;
mod buffer;
mod chain;
mod consumed;
mod last;
mod record;
mod retraction;
mod sentence_words;
mod transition;

#[cfg(test)]
mod guided_tests;

pub(super) use chain::CommitChain;
pub use last::LastCommit;
pub(super) use last::{BufferPhrase, Choice};
pub use record::AutoWordMode;
pub use transition::Transition;

impl Engine {
    /// 上屏：记入学习，从缓冲区消耗掉该候选对应的拼音，返回要提交给应用的文本。
    ///
    /// 上屏候选的译文而不是候选本身（壳里修饰键 + 数字）：学习、拼音消耗都和选了这个候选一样，
    /// 返回第 `sense` 条释义的译文（0 是第一条，日文不带注音）。候选没有那么多条释义时不动，返回 `None`。
    /// 译词接在西文词后面时前面补一个空格（`word_space_before`），不看自动空格开没开。
    pub fn commit_translation(&mut self, candidate: &Candidate, sense: usize) -> Option<String> {
        let text = candidate
            .translation
            .as_ref()
            .and_then(|t| t.senses().get(sense))
            .map(|s| s.text.clone())?;
        self.cancel_making_word();
        let lead = self.word_space_before(&text) || self.auto_space_before(&text);
        self.commit_with(candidate, InputSource::Translation, Some(sense));
        // 应用里收到的是译文：退格计数与自动空格的上文都按译文算；补的空格已单独记成一次直通，这里不再算进去
        if let Some(last) = self.recent_commits.last_mut() {
            last.chars = text.chars().count();
            last.tail = text.chars().last();
            last.english_tail = crate::spacing::trailing_spaced_word(&text).map(str::to_owned);
        }
        let text = if lead { format!(" {text}") } else { text };
        Some(self.take_held() + &text)
    }

    /// 候选比输入短时（`kaifazhe` 选了 开发），剩余拼音留在缓冲区，壳应接着 [`Self::query`]；
    /// 这时选的词先留在组句里、返回空串，整段选完时连同前面留着的一起返回（见 [`Self::take_held`]）。
    /// 候选的最后一个音节比输入长时（`kaif` 选了 开发），把输入吃完。
    /// 开了自动空格（[`Self::set_auto_space`]）时与上文、候选内部的中西文交界都补好空格。
    /// 面板开着时上屏的是面板里的条目：记一次使用（私密输入不记），下次打开排进「常用」。
    pub fn commit(&mut self, candidate: &Candidate) -> String {
        self.ding_42_selection = None;
        self.invalidate_choice_snapshot();
        if self.take_panel().is_some() && !self.private && !self.is_contact(&candidate.text) {
            self.panel_history.record(&candidate.text);
        }
        let lead = (candidate.kind == CandidateKind::English
            && self.english_space_before(&candidate.text))
            || self.auto_space_before(&candidate.text);
        let before = self.hold_selections.then(|| self.composition.clone());
        let aux_hints = self.resolve_candidate_aux_hints(candidate);
        let syllables = candidate.syllables.clone();
        let previous_log_id = self.recent_commits.last().map(|commit| commit.log_id);
        let text = self.commit_with(candidate, InputSource::from(candidate.kind), None);
        let learned = self.recent_commits.last().map(|commit| commit.log_id) != previous_log_id;
        let text = if lead { format!(" {text}") } else { text };
        self.hold_or_release(before, text, learned, syllables, aux_hints)
    }

    /// 设置造词策略（`explicit_only` / `auto` / `off`）。
    pub fn set_auto_word_mode(&mut self, mode: AutoWordMode) {
        self.auto_word_mode = mode;
        if mode == AutoWordMode::Off {
            self.cancel_making_word();
        }
    }

    /// 设置显式造词存码规则（逐字 `que;xx gao;yy` / 2 码 / 4 码 / 纯拼音）。
    pub fn set_user_word_code_rule(&mut self, rule: UserWordCodeRule) {
        self.user_word_code_rule = rule;
    }

    /// 设置个人词（用户造词、个人词典）是否稳定优先排在系统词前。
    pub fn set_user_word_priority_top(&mut self, top: bool) {
        self.user_word_priority_top = top;
    }

    /// 绑定 `user/learning/user_words.dict.yaml` 持久化路径，并在启动时加载其中尚未入库的词条。
    pub fn with_user_words_yaml(&mut self, learning_dir: impl AsRef<Path>) {
        let path = learning_dir.as_ref().join(USER_WORDS_YAML_FILE);
        for (text, syllables) in load_user_words_yaml(&path) {
            if text.chars().count() < 2 || syllables.len() != text.chars().count() {
                continue;
            }
            if !self.is_user_word_text(&text, &syllables) {
                self.learner.learn_word(&text, &syllables);
            }
        }
        self.user_words_yaml = Some(path);
        self.forget_span_cache();
    }

    /// 提取选字时单个汉字实际命中的辅码提示，保留一字多码歧义下的真实编码。
    fn resolve_candidate_aux_hints(&self, candidate: &Candidate) -> Vec<Option<String>> {
        let count = candidate.text.chars().count();
        if count == 0 {
            return Vec::new();
        }
        if count == 1 {
            let restored = self.traditional.restore(&candidate.text);
            let lookup_text = restored.as_deref().unwrap_or(&candidate.text);
            let hint = candidate
                .aux_code
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| {
                    self.aux_filter().and_then(|prefix| {
                        self.matching_code(lookup_text, prefix)
                            .map(|c| c.into_owned())
                    })
                });
            return vec![hint];
        }
        vec![None; count]
    }

    /// 显式 `Shift + Space` 上屏并造词：把暂存区前面选好的词与当前候选拼合成新词写入用户词库与 `user_words.dict.yaml`。
    /// 即使处于 `explicit_only` 模式也会立即收录；返回 `(应提交给应用的文本, 成功造词的编码回执)`。
    pub fn commit_make_word(&mut self, candidate: &Candidate) -> (String, Option<MadeWord>) {
        if self.private || self.auto_word_mode == AutoWordMode::Off {
            self.cancel_making_word();
            return (self.commit(candidate), None);
        }
        let held_snapshot: Vec<(String, Vec<String>, Vec<Option<String>>)> = self
            .held
            .iter()
            .map(|h| {
                let text = h.text.trim().to_owned();
                (text, h.syllables.clone(), h.aux_codes.clone())
            })
            .collect();
        let final_aux_hints = self.resolve_candidate_aux_hints(candidate);
        let final_syllables = if !candidate.syllables.is_empty() {
            candidate.syllables.clone()
        } else if matches!(
            candidate.kind,
            CandidateKind::Sentence | CandidateKind::Generated
        ) {
            self.sentence_words(candidate)
                .map(|words| words.into_iter().flat_map(|w| w.syllables).collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let final_text = candidate.text.clone();
        let can_make_kind = matches!(
            candidate.kind,
            CandidateKind::Chinese
                | CandidateKind::Cloud
                | CandidateKind::Sentence
                | CandidateKind::Generated
        ) && !self.is_contact(&candidate.text);

        let guided = self.making_word;
        let hold = self.hold_selections;
        // 引导造词须保留选好的每一段，直到同一串拼音选完才保存。
        self.hold_selections |= guided && can_make_kind;
        self.making_word = true;
        let committed = self.commit(candidate);
        self.hold_selections = hold;
        let partial = !self.composition.is_empty();
        self.making_word = guided && can_make_kind && partial;

        if !can_make_kind || partial {
            return (committed, None);
        }

        let mut raw_text = String::new();
        let mut all_syllables = Vec::new();
        let mut all_aux_hints = Vec::new();
        for (text, syls, hints) in &held_snapshot {
            if syls.len() != text.chars().count() {
                return (committed, None);
            }
            raw_text.push_str(text);
            all_syllables.extend(syls.iter().cloned());
            if hints.len() == text.chars().count() {
                all_aux_hints.extend(hints.iter().cloned());
            } else {
                all_aux_hints.extend(std::iter::repeat_n(None, text.chars().count()));
            }
        }
        raw_text.push_str(&final_text);
        all_syllables.extend(final_syllables);
        all_aux_hints.extend(final_aux_hints);

        let word_text = self.traditional.restore(&raw_text).unwrap_or(raw_text);
        let char_count = word_text.chars().count();
        if !(2..=BUFFER_PHRASE_MAX_CHARS).contains(&char_count) || char_count != all_syllables.len()
        {
            return (committed, None);
        }

        let code = format_user_word_code(
            &word_text,
            &all_syllables,
            &all_aux_hints,
            |ch| self.lookup_char_aux(ch),
            self.aux_code_key,
            self.user_word_code_rule,
        );
        if let Some(path) = &self.user_words_yaml
            && let Err(err) = append_user_word_yaml(path, &word_text, &code)
        {
            tracing::warn!(%err, path = %path.display(), "写入 user_words.dict.yaml 失败");
            return (committed, None);
        }
        let made_candidate = Candidate {
            text: word_text.clone(),
            kind: CandidateKind::Chinese,
            syllables: all_syllables.clone(),
            reading: None,
            translation: None,
            aux_code: None,
        };
        self.learner.learn_word(&word_text, &all_syllables);
        self.learner.record(&made_candidate);
        let reading = reading_key(all_syllables.iter().map(String::as_str));
        let raw_key = all_syllables.concat();
        self.learner.record_choice(&raw_key, &reading, &word_text);
        let abbr = self.abbreviation_key(&all_syllables, &raw_key);
        if !abbr.is_empty() {
            self.learner.record_choice(&abbr, "", &word_text);
        }
        self.learner.flush();
        self.forget_span_cache();
        (
            committed,
            Some(MadeWord {
                text: word_text,
                code,
            }),
        )
    }

    /// [`Self::commit`] 的内部形式：`source` 写进输入日志（上屏译词时不是候选本身），
    /// `used_sense` 是直接打出去的那条译词的序号（词汇记录里算「用过」）。
    pub(super) fn commit_with(
        &mut self,
        candidate: &Candidate,
        source: InputSource,
        used_sense: Option<usize>,
    ) -> String {
        // 上屏了：「上一记退格把组句删空」属于上一段组句，到此作废（issue #932）。
        // 不清的话，删空 → 上屏 → 按住退格，自动重复全被当成「删空后的重复」吞掉，
        // 按住只删得掉一个字（Windows 与安卓上第一下不经过 Core，这个状态更清不掉）。
        self.backspace_emptied = false;
        // 通讯录里的名字只在本机用：上屏照常吃拼音，学习与输入日志这一次都不记
        let mute = !self.private && self.is_contact(&candidate.text);
        if mute {
            self.learner.set_private(true);
            self.logger.set_muted(true);
        }
        let text = self.commit_recorded(candidate, source, used_sense);
        if mute {
            self.learner.set_private(false);
            self.logger.set_muted(false);
        }
        text
    }

    fn commit_recorded(
        &mut self,
        candidate: &Candidate,
        source: InputSource,
        used_sense: Option<usize>,
    ) -> String {
        // 引导键辅码态里候选始终按整段拼音套末尾码段生成；即使光标停在拼音中间，
        // 上屏时也先对齐到末尾再消费，避免只吃前半截把后半段留在缓冲区。
        if self.aux_code.is_some() {
            self.composition.move_end();
        }
        // 「只上屏某个字」挑出来的这一次（见 `Engine::pick_char`）：取走就清，
        // 免得下一次普通上屏也按挑字处理
        let picked_char = std::mem::take(&mut self.picked_char);
        let picked_syllable = std::mem::take(&mut self.picked_syllable);
        // 繁体输出开着时，壳送回来的是繁体候选：先换回简体，下面的学习、历史、日志一律看简体；
        // 交给应用的仍是 `output` 那份繁体
        let output = candidate.text.clone();
        let restored = self
            .traditional
            .restore(&candidate.text)
            .map(|text| Candidate {
                text,
                ..candidate.clone()
            });
        let candidate = restored.as_ref().unwrap_or(candidate);
        // 整句与纯汉字生成整句不记词频；按路径或模型切词逐条记转移（喂个人 n-gram），路径要在拼音消耗前重算
        let sentence_words = matches!(
            candidate.kind,
            CandidateKind::Sentence | CandidateKind::Generated
        )
        .then(|| self.sentence_words(candidate))
        .flatten();
        // 用户是否显式挑了备选整句（对照最近一次查询里排在最前的整句，排在它前面的词不算）：用于按自选权重记转移
        let picked_non_lead = self.last_query.borrow().as_ref().is_some_and(|snapshot| {
            snapshot.scope == self.composition.scope()
                && snapshot
                    .lead_sentence
                    .as_ref()
                    .is_some_and(|lead| lead != &candidate.text)
        });
        // 下面每条路都可能改学习数据，格子候选的排序跟着变
        self.forget_span_cache();
        // 一段拼音里的第一个词：记下整段的学习键，整段分几次选完时合起来看（见 [`Self::finish_buffer`]）；
        // `split` 表示这次上屏接在同一段拼音里前一次上屏之后
        let split = self.chain.same_buffer();
        if !split {
            let (_, key) = self.whole_scope();
            self.chain.begin_buffer(key);
        }
        let mut typos = Vec::new();
        // 候选的读音键：按输入串记选择时与字面键各记一份（[`Learner::record_choice`]）。
        // 形码 / 英文 / emoji 候选没有音节，自然得到空串；纯汉字生成整句从切词结果取读音键。
        // 挑字挑出来的按**它自己的读音**记（取「交易中心」的「易」记成 `yi`），不吃整段前缀；
        // 吃掉多少拼音仍旧按 `syllables`（`pick_char` 里带的是前缀），两件事分开。
        let reading = match &picked_syllable {
            Some(syllable) => reading_key(std::iter::once(syllable.as_str())),
            None if !candidate.syllables.is_empty() => {
                reading_key(candidate.syllables.iter().map(String::as_str))
            }
            None => sentence_words.as_deref().map_or_else(String::new, |words| {
                reading_key(
                    words
                        .iter()
                        .flat_map(|w| w.syllables.iter().map(String::as_str)),
                )
            }),
        };
        let mut abbreviation = String::new();
        let (consumed, input) = match candidate.kind {
            CandidateKind::Chinese => {
                self.learner.record(candidate);
                let (consumed, input) = self.consumed_by(candidate);
                let input = picked_syllable.unwrap_or(input);
                self.learner
                    .record_choice(&input, &reading, &candidate.text);
                // 收下首选也记的话，刚打过的同音字会挡住下一次要的字
                let corrected_lead = self.last_query.borrow().as_ref().is_some_and(|snapshot| {
                    snapshot.scope == self.composition.scope()
                        && snapshot
                            .candidates
                            .first()
                            .is_some_and(|lead| lead != &candidate.text)
                });
                if corrected_lead
                    && candidate.syllables.len() == 1
                    && candidate.text.chars().count() == 1
                    && !self.learner.muted()
                {
                    self.recent_picks.note(&input, &candidate.text);
                }
                abbreviation = self.abbreviation_key(&candidate.syllables, &input);
                if !abbreviation.is_empty() {
                    self.learner
                        .record_choice(&abbreviation, "", &candidate.text);
                }
                typos = self.accepted_typos(candidate);
                (consumed, input)
            }
            // 形码的候选没有音节，对不上拼音；编码是整段一起敲的，上屏吃掉整个作用域
            CandidateKind::Code => {
                self.learner.record(candidate);
                let (consumed, input) = self.whole_scope();
                self.learner
                    .record_choice(&input, &reading, &candidate.text);
                (consumed, input)
            }
            // 英文词带出的 emoji、颜文字、符号没有音节，和英文词一样对应整段作用域
            kind if kind.follows_word() && candidate.syllables.is_empty() => self.whole_scope(),
            CandidateKind::Sentence => {
                typos = self.accepted_typos(candidate);
                self.consumed_by(candidate)
            }
            // emoji、颜文字、符号按它对应词的音节消耗拼音，不记学习
            CandidateKind::Emoji | CandidateKind::Kaomoji | CandidateKind::Symbol => {
                self.consumed_by(candidate)
            }
            // 云端词是针对整段作用域要的（拼音可能有错，按音节对不上），上屏吃掉整段；词库里没有的记成用户词
            CandidateKind::Cloud => {
                if let Some(syllables) = self.learned_syllables(candidate) {
                    let learned = Candidate {
                        syllables,
                        ..candidate.clone()
                    };
                    if !self.knows_word(&learned) {
                        self.learner.learn_word(&learned.text, &learned.syllables);
                    }
                }
                self.learner.record(candidate);
                let (consumed, input) = self.whole_scope();
                self.learner
                    .record_choice(&input, &reading, &candidate.text);
                (consumed, input)
            }
            // 模型直接生成的整句可能夹杂英文（`yongdockerbushuhenfangbian`），按整个作用域消耗；
            // 纯汉字且音节对齐的切词与短句选择记忆在下方统一写入
            CandidateKind::Generated => self.whole_scope(),
            // 英文词与快捷候选对应整段作用域；选中的英文词记次数并进个人英文词表，下次同样的前缀它靠前。
            // 若命中「英文头 + 拼音尾」且用户只选了英文头本身（`firefoxliulanqi` 选 Firefox），只吃英文头、留尾段拼音继续选
            CandidateKind::English | CandidateKind::Shortcut | CandidateKind::Custom(_) => {
                if candidate.kind == CandidateKind::English {
                    self.learner.record(candidate);
                    self.learner.learn_english(&candidate.text);
                    let scope = self.composition.scope();
                    if let Some(head) = self.split_english_head(scope)
                        && candidate.text.eq_ignore_ascii_case(&scope[..head.head_len])
                    {
                        (head.head_len, scope[..head.head_len].to_owned())
                    } else {
                        self.whole_scope()
                    }
                } else {
                    self.whole_scope()
                }
            }
        };
        self.apply_retraction(&input, &reading, &candidate.text);
        self.recording.clear();
        for (typed, intended) in &typos {
            tracing::debug!(typed, intended, "记录敲错");
            self.learner.record_typo(typed, intended);
        }
        let mut keys =
            self.composition.scope()[..consumed.min(self.composition.scope().len())].to_owned();
        // 输入日志按实际敲键原样记：辅码态把触发键与码段接在拼音后面（"kaifa;kf"），
        // replay 逐键重喂时不需要任何特殊逻辑
        if let Some(code) = &self.aux_code {
            keys.push(self.aux_code_key);
            keys.push_str(code);
        }
        let log_id = self.log_commit(&keys, &candidate.text, source);
        self.meter_commit(&candidate.text, source, false);
        // 上屏带译词的中文候选：那一刻用户看着这条译词，记进词汇（英文候选的中文释义不是学习语言，不记；
        // 自定义短语不标译文）。壳按布局下标上屏时，候选可能是从 `query()` 直接拿的、没经过 `annotate`：
        // 这时照候选窗的查法补一份（[`Self::displayed_translation`]）。`candidate` 在开头已换回简体，
        // 繁体输出开着时也是按简体查释义表，与 `annotate` 一致。
        let can_record_vocab = !self.private
            && !matches!(
                candidate.kind,
                CandidateKind::English | CandidateKind::Custom(_)
            );
        let fallback = (can_record_vocab && candidate.translation.is_none())
            .then(|| self.displayed_translation(candidate.kind, &candidate.text))
            .flatten();
        let translation = can_record_vocab
            .then(|| candidate.translation.as_ref().or(fallback.as_ref()))
            .flatten();
        if let Some(translation) = translation {
            for (index, sense) in translation.senses().iter().enumerate() {
                self.vocabulary.record_commit(
                    translation.language,
                    &sense.text,
                    used_sense == Some(index),
                );
                self.examples
                    .note_word(translation.language, &sense.text, &candidate.text);
            }
            self.record_encounter(&candidate.text, translation, used_sense.unwrap_or(0));
        } else if matches!(
            candidate.kind,
            CandidateKind::Sentence | CandidateKind::Generated
        ) {
            self.translate_for_encounter(&candidate.text);
        }
        // 词库里有、释义表里没有的词：交给释义兜底在后台问云端，写进个人释义表，下次就有译词；私密输入中不问
        if matches!(
            candidate.kind,
            CandidateKind::Chinese | CandidateKind::Cloud | CandidateKind::Code
        ) && self.gloss_filler.is_enabled()
            && !self.private
            && self.translator.language() != Language::Chinese
            && self.translator.translate(&candidate.text).is_none()
        {
            self.gloss_filler
                .request(self.translator.language(), &candidate.text);
        }
        let keep_wubi_temp_z = self.wubi_temp_pinyin(self.composition.scope()).is_some()
            && consumed < self.composition.scope().len();
        self.composition.drain_prefix(consumed);
        if keep_wubi_temp_z && !self.composition.scope().is_empty() {
            let cursor = self.composition.cursor() + 1;
            self.composition.move_to(0);
            self.composition.push('z');
            self.composition.move_to(cursor);
        }
        // 上屏即收尾：码段与临时间隔符单字优先态清空、回初始态（数字键与「标点先上屏」都走这里）
        self.aux_code = None;
        self.phrase_aux = None;
        self.delimiter_single_first = false;
        let buffer_left = !self.composition.is_empty();
        if candidate.kind != CandidateKind::Code {
            self.chain.clear_code_words();
        }
        match candidate.kind {
            CandidateKind::Code => {
                self.record_word(
                    &candidate.text,
                    &[],
                    EXPLICIT_TRANSITION_WEIGHT,
                    false,
                    buffer_left,
                );
                if source == InputSource::Translation {
                    self.chain.clear_code_words();
                } else {
                    self.learn_code_phrase(&candidate.text);
                }
            }
            CandidateKind::Chinese | CandidateKind::Cloud => {
                let explicit = self.learner.weight(&candidate.text) > 0;
                self.record_word(
                    &candidate.text,
                    &candidate.syllables,
                    EXPLICIT_TRANSITION_WEIGHT,
                    true,
                    buffer_left,
                );
                // 挑字挑出来的字：用户亲手点的，即使只有一个音节也当「选过一次」记进词频，
                // 下次打这个音节它排前面。整段拼音选完时的合成词由 `finish_buffer` 照常记。
                if picked_char && !explicit {
                    self.learner.record(candidate);
                }
            }
            CandidateKind::Sentence | CandidateKind::Generated => match sentence_words {
                Some(words) => {
                    // 句末的英文词（我想学好rust 的 rust）记进个人英文词表，和英文候选上屏一样
                    if let Some(word) = words.last().filter(|w| is_english_word(w)) {
                        self.learner.learn_english(&word.text);
                    }
                    // 紧接着同一段拼音里自选的词（`jidiaole` 选了 挤，剩下的 掉了 走整句）或用户显式挑出
                    // 非首选的整句 / 生成整句：按自选权重记转移，让个人 n-gram 与显式选词同速学会
                    let junction = self.chain.same_buffer() && self.chain.previous().is_some();
                    let last = words.len() - 1;
                    for (index, word) in words.iter().enumerate() {
                        let times = if picked_non_lead || (index == 0 && junction) {
                            EXPLICIT_TRANSITION_WEIGHT
                        } else {
                            1
                        };
                        self.record_word(
                            &word.text,
                            &word.syllables,
                            times,
                            false,
                            buffer_left || index < last,
                        );
                    }
                }
                None => self.chain.reset(),
            },
            CandidateKind::English
            | CandidateKind::Shortcut
            | CandidateKind::Custom(_)
            | CandidateKind::Emoji
            | CandidateKind::Kaomoji
            | CandidateKind::Symbol => self.chain.reset(),
        }
        // 这段拼音上屏完了：分几次选完的合起来看；一次选中的整句或生成整句只把由多个多字词拼成的短句
        // （陌生词 交易中心 = 交易 + 中心）合成用户词，带单字的（想开发、未侵权）不进用户词表，避免词表膨胀
        let can_finish_buffer = !self.making_word && self.auto_word_mode == AutoWordMode::Auto;
        let phrase = if buffer_left || !can_finish_buffer {
            None
        } else if split {
            self.finish_buffer(BUFFER_PHRASE_MAX_CHARS)
        } else if matches!(
            candidate.kind,
            CandidateKind::Sentence | CandidateKind::Generated
        ) && self
            .chain
            .buffer_words()
            .iter()
            .all(|(text, _)| text.chars().count() > 1)
        {
            self.finish_buffer(SENTENCE_WORD_MAX_CHARS)
        } else {
            None
        };
        // 用户显式挑出非首选的短整句或生成整句（不超过 SENTENCE_WORD_MAX_CHARS 字）且未由 `finish_buffer` 记过选择时，
        // 统一记入 `user-choices`（同键串下记住纠偏选择，退格撤销时一并撤回）；默认上屏的首选整句不写 `user-choices`，
        // 避免误按空格发出的错整句（如 版本好 / 开发这）反过来挡住用户后续手选的正确整词或备选整句
        let mut recorded_choice = matches!(
            candidate.kind,
            CandidateKind::Chinese | CandidateKind::Code | CandidateKind::Cloud
        );
        if !recorded_choice
            && picked_non_lead
            && !buffer_left
            && phrase.is_none()
            && matches!(
                candidate.kind,
                CandidateKind::Sentence | CandidateKind::Generated
            )
            && !input.is_empty()
            && candidate.text.chars().count() <= SENTENCE_WORD_MAX_CHARS
        {
            self.learner
                .record_choice(&input, &reading, &candidate.text);
            recorded_choice = true;
        }
        self.punctuation.note_committed(&candidate.text);
        self.note_text(&candidate.text);
        let learned = matches!(
            candidate.kind,
            CandidateKind::Chinese
                | CandidateKind::Code
                | CandidateKind::Cloud
                | CandidateKind::Sentence
                | CandidateKind::Generated
        );
        // 自动空格补在上屏文本里，退格撤销按补过空格的字数数；自定义短语与快捷候选是用户 / 规则给定的原文，不改
        let verbatim = matches!(
            candidate.kind,
            CandidateKind::Custom(_) | CandidateKind::Shortcut
        );
        let text = if self.auto_space && !verbatim {
            crate::spacing::space_inner(&output)
        } else {
            output
        };
        let commit = if learned {
            LastCommit {
                // 文本是学习键，记简体；字符数按真正上屏的那份算，退格撤销数的是屏幕上的字
                text: candidate.text.clone(),
                chars: text.chars().count(),
                tail: text.chars().last(),
                english_tail: crate::spacing::trailing_spaced_word(&text).map(str::to_owned),
                input,
                chosen: matches!(
                    candidate.kind,
                    CandidateKind::Chinese | CandidateKind::Code | CandidateKind::Cloud
                )
                .then(|| candidate.text.clone()),
                choice: recorded_choice.then(|| Choice {
                    reading: reading.clone(),
                    text: candidate.text.clone(),
                    abbreviation,
                }),
                transitions: std::mem::take(&mut self.recording),
                typos,
                erased: 0,
                log_id,
                phrase,
            }
        } else {
            let mut plain = LastCommit::plain(&candidate.text);
            plain.chars = text.chars().count();
            plain.tail = text.chars().last();
            plain.english_tail = (candidate.kind == CandidateKind::English)
                .then(|| crate::spacing::trailing_spaced_word(&text).map(str::to_owned))
                .flatten();
            plain
        };
        self.remember_commit(commit);
        text
    }
}

/// 整句路径上的词是英文词（`woxiangxuehaorust` 的 rust）：不是占位音节、全是字母。
fn is_english_word(word: &sentence::SentenceWord) -> bool {
    !word.placeholder && !word.text.is_empty() && word.text.bytes().all(|b| b.is_ascii_alphabetic())
}
