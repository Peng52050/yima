//! 选词模型重排（试验）：候选窗前几条里盖住整段输入的，交给选词模型（知意）比一次，挑中的挪到它们的第一位。
//!
//! 规则照知意输入法引擎的 laya 重排：只看前 18 条，可比的至少两条才比；分是模型 log softmax、二元 LM 的 ln P
//! 与位置先验之和。和整句重打分走同一套停顿后请求的流程（[`Engine::request_rescoring`] / [`Engine::poll_rescoring`]）：
//! 查询时没分就记下这页，壳停顿后送去后台，分回来再查一次就排好了。

mod char_table;
mod compose;
mod context;
mod finished;
mod job;
mod model;
mod profile;
mod ranker;
mod recent;
mod request;
mod score;
mod tier;
mod worker;

use std::sync::Arc;

use super::input_log::ChoiceNote;
use super::{Engine, Learner};
use crate::sentence::{LanguageModel, segment_text};
use crate::{Candidate, CandidateKind};

use crate::engine::keys::take_last_chars;
pub use char_table::CharTable;
pub(crate) use compose::ComposeRequest;
use finished::Finished;
use job::Job;
pub use model::ChoiceModel;
pub use profile::ChoiceProfile;
pub(crate) use ranker::{ChoiceRanker, PreRerankSnapshot, SnapshotGuard};
pub(in crate::engine) use recent::RecentPicks;
pub(crate) use request::{ChoiceRequest, MarksRequest};
pub use score::ChoiceScore;
pub use tier::ChoiceTier;

/// 最多看前这么多条候选（知意 `laya` 的 2 × 每页 9 条），各档在这以内取。
const WINDOW: usize = 18;

/// 选词模型重排里，用户选过的词库词至少这么多字才无条件压过模型（[`Engine::chosen_long_word`]）；
/// 两字词库词在有上下文时仍交给选词模型裁决（`shiyong` 选过 使用，这次要 是用）。
/// 本地整句插入（`Engine::chosen_word_beats_sentence`）也以此为单次即可优先的长词门槛。
pub(in crate::engine) const CHOSEN_WORD_MIN_CHARS: usize = 3;

/// 至少这么多条可比的才重排。
const MIN_CANDIDATES: usize = 2;

/// 中文候选里要的词在第几位的 ln P：冻结日志（2026-09-12）1.26 万次词与整句上屏选中位置的分布，加一平滑。
/// 我们的顺序里带着个人学习，模型看不到，靠它把原来的名次带进来。
const CHINESE_RANK_LOG_PROB: [f64; WINDOW] = [
    -0.071, -3.443, -4.197, -4.944, -5.683, -6.077, -6.554, -6.611, -6.736, -6.736, -7.652, -7.498,
    -7.365, -7.835, -8.346, -7.835, -8.346, -8.346,
];

/// 英文候选同上：冻结日志 269 次英文上屏。
const ENGLISH_RANK_LOG_PROB: [f64; 5] = [-0.171, -3.02, -3.02, -4.561, -5.659];

/// 语言模型不认识的字（同文本切词）。
const UNKNOWN_LOG_PROB: f64 = -18.5;

impl Engine {
    /// 接上或卸掉选词模型（后台线程随之起停）。
    pub fn set_choice_model(&mut self, model: Option<Arc<dyn ChoiceModel>>) {
        let wake = self.wake.clone();
        self.choice = model.map(|model| ChoiceRanker::new(model, wake));
    }

    /// 接上或卸掉短语级语言模型：选词重排里整段候选的语言模型分改由它给（按 `PHRASE_WEIGHT` 加权）。
    pub fn set_phrase_model(&mut self, model: Option<Arc<dyn crate::sentence::PhraseModel>>) {
        self.phrase_model = model;
        self.invalidate_choice_snapshot();
    }

    /// 换档，下一次查询就按新档比。
    pub fn set_choice_tier(&mut self, tier: ChoiceTier) {
        if self.choice_tier != tier {
            self.choice_tier = tier;
            self.invalidate_choice_snapshot();
        }
    }

    /// 设置每页上下文智能标点预测上限（`[model] next_marks_per_page`，`0` 为关闭）。
    pub fn set_next_marks_per_page(&mut self, count: usize) {
        self.next_marks_per_page = count;
    }

    /// 当前每页上下文标点预测上限。
    pub fn next_marks_per_page(&self) -> usize {
        self.next_marks_per_page
    }

    /// 设置 L1 置信度短路门控阈值（`<= 0.0` 关闭，推荐 `3.5`）。
    pub fn set_choice_confidence_gate(&mut self, gate: f64) {
        self.choice_confidence_gate = if gate.is_finite() && gate > 0.0 {
            gate
        } else {
            0.0
        };
    }

    /// 当前 L1 置信度短路门控阈值。
    pub fn choice_confidence_gate(&self) -> f64 {
        self.choice_confidence_gate
    }

    /// 最近一次查询中被本地神经模型重排置顶的候选文本。
    pub fn last_reranked(&self) -> Vec<String> {
        self.last_reranked.borrow().clone()
    }

    /// 清除 Round-2 重排前 `Query` 快照（任何可能改变词图或候选列表的写操作调用）。
    pub(in crate::engine) fn invalidate_choice_snapshot(&self) {
        if let Some(choice) = &self.choice {
            choice.cancel();
        }
    }

    fn choice_snapshot_guard(&self) -> Option<SnapshotGuard> {
        if !self.allows_neural_reranking() {
            return None;
        }
        let choice = self.choice.as_ref()?;
        let profile = choice.model.profile();
        let limit = self
            .choice_tier
            .context_chars_capped(self.english_mode, profile.max_context_chars);
        let context = match &self.rescoring_before {
            Some(before) => take_last_chars(before, limit),
            None => self.history.recent(limit).to_owned(),
        };
        Some(SnapshotGuard {
            typed: self.composition.typed_text(),
            cursor: self.composition.cursor(),
            single_chars: self.composition.single_chars(),
            english_mode: self.english_mode,
            held: self.held_text(),
            aux_active: self.aux_segment().is_some(),
            choice_tier: self.choice_tier,
            context,
            blocked_len: self.blocked.len(),
            custom_phrases_len: self.custom_phrases.len(),
        })
    }

    /// Round 2 命中：如果后台选词打分已到且期间状态未变，直接取回 Round 1 重排前快照，跳过整套词图重算。
    pub(super) fn take_choice_snapshot(&self) -> Option<(crate::Query, Vec<String>, Vec<String>)> {
        let guard = self.choice_snapshot_guard()?;
        self.choice.as_ref()?.take_ready_snapshot(&guard)
    }

    /// Round 1 未命中打分缓存且无待出字请求时，留存一份重排前 `Query` 供 Round 2 复用。
    pub(super) fn save_choice_snapshot(&self, request: ChoiceRequest, query: &crate::Query) {
        let Some(choice) = &self.choice else {
            return;
        };
        if !choice.compose_wanted.borrow().is_empty() {
            return;
        }
        let Some(guard) = self.choice_snapshot_guard() else {
            return;
        };
        choice.save_snapshot(PreRerankSnapshot {
            guard,
            request,
            query: query.clone(),
            corrected_alternates: self.corrected_alternates.borrow().clone(),
            reranked_texts: self.last_reranked.borrow().clone(),
        });
    }

    /// 最近一次查询里选词模型给这页各候选的分（没排过为空）：评测归因用。
    pub fn last_choice_scores(&self) -> Vec<ChoiceScore> {
        self.last_choice_scores.borrow().clone()
    }

    pub fn has_choice_model(&self) -> bool {
        self.choice.is_some()
    }

    /// 查询的最后一步：这页有分就按模型重排，没分记下等壳来取（返回刚记下的待打分请求，供上层按需留存快照）。
    pub(super) fn rerank_choices(&self, items: &mut [Candidate]) -> Option<ChoiceRequest> {
        if !self.allows_neural_reranking() {
            return None;
        }
        let choice = self.choice.as_ref()?;
        let english = self.english_mode;
        let scope = self.composition.scope();
        let keys = self.choice_alignment_keys(scope, items, english, &*choice.model)?;
        // 英文模式只比英文补全，和敲的一样的那个词留在原位；中文模式只比中文，夹在里面的英文词、emoji 不动
        let mut whole: Vec<(usize, Vec<u32>)> = Vec::new();
        // 敲错边读出的备选不比：知意把 `suran` 的 虽然 当成 `su` 是 `sui` 的简拼对齐上，重排里的语言模型分与位置先验
        // 只看词常不常用，会把它顶到用户敲对的 肃然 前面（上屏 → 商品、这俩 → 这里 都是这么丢的）。
        // 用户在这串键下手动降权的候选也不参与重排，避免选词模型把刚降权的词又拉回首位。
        let corrected = self.corrected_alternates.borrow();
        for (index, candidate) in items.iter().enumerate().take(self.choice_tier.window()) {
            if corrected.contains(&candidate.text)
                || self.learner.demotion(scope, &candidate.text) > 0
                || self.recent_picks.count(&keys, &candidate.text) != 0
                || self.shortcodes.contains(scope, &candidate.text)
                || whole.iter().any(|(i, _)| items[*i].text == candidate.text)
            {
                continue;
            }
            let units = match candidate.kind {
                CandidateKind::English
                    if english && !candidate.text.eq_ignore_ascii_case(&keys) =>
                {
                    Some(choice.model.letter_units(&keys))
                }
                CandidateKind::Chinese | CandidateKind::Sentence if !english => {
                    choice.model.align(&keys, &candidate.syllables)
                }
                _ => None,
            };
            if let Some(units) = units {
                whole.push((index, units));
            }
        }
        if whole.len() < MIN_CANDIDATES {
            return None;
        }
        let profile = choice.model.profile();
        let limit = self
            .choice_tier
            .context_chars_capped(english, profile.max_context_chars);
        let context = match &self.rescoring_before {
            Some(before) => take_last_chars(before, limit),
            None => self.history.recent(limit).to_owned(),
        };
        if !english && self.choice_confidence_gate > 0.0 && whole.len() >= 2 {
            let top1_text = items[whole[0].0].text.as_str();
            let top2_text = items[whole[1].0].text.as_str();
            let margin = if let Some(phrase) = &self.phrase_model {
                let s = phrase.score(&context, &[top1_text, top2_text]);
                if s.len() == 2 { s[0] - s[1] } else { 0.0 }
            } else {
                let model = self.language_model();
                let prev = last_word(&context, model);
                text_log_prob(prev.as_deref(), top1_text, model)
                    - text_log_prob(prev.as_deref(), top2_text, model)
            };
            if margin >= self.choice_confidence_gate {
                return None;
            }
        }
        let request = ChoiceRequest {
            context,
            from_app: self.rescoring_before.is_some(),
            typed: whole[0].1.clone(),
            texts: whole.iter().map(|(i, _)| items[*i].text.clone()).collect(),
        };
        let Some((logits, ms)) = choice.cached(&request) else {
            *choice.wanted.borrow_mut() = Some(request.clone());
            return Some(request);
        };
        if logits.len() != whole.len() {
            return None;
        }
        let log_probs = log_softmax(&logits);
        let model = self.language_model();
        let phrase = (!english)
            .then_some(self.phrase_model.as_ref())
            .flatten()
            .map(|phrase| {
                let texts: Vec<&str> = request.texts.iter().map(String::as_str).collect();
                phrase.score(&request.context, &texts)
            })
            .filter(|scores| scores.len() == request.texts.len());
        let previous = (!english)
            .then(|| last_word(&request.context, model))
            .flatten();
        let scores: Vec<ChoiceScore> = (0..whole.len())
            .map(|k| {
                let rank = whole[k].0;
                let (language_model, prior) = if english {
                    (
                        0.0,
                        profile.english_rank_weight * ENGLISH_RANK_LOG_PROB[rank.min(4)],
                    )
                } else {
                    let lm = match &phrase {
                        Some(scores) => profile.phrase_weight * scores[k],
                        None => {
                            profile.lm_weight
                                * text_log_prob(previous.as_deref(), &request.texts[k], model)
                        }
                    };
                    let scale = if items[rank].kind == CandidateKind::Sentence {
                        profile.sentence_terms_scale
                    } else {
                        1.0
                    };
                    (
                        scale * lm,
                        scale * profile.rank_weight * CHINESE_RANK_LOG_PROB[rank.min(WINDOW - 1)],
                    )
                };
                ChoiceScore {
                    text: request.texts[k].clone(),
                    rank,
                    model: profile.model_scale * log_probs[k],
                    language_model,
                    prior,
                }
            })
            .collect();
        let total = |s: &ChoiceScore| s.model + s.language_model + s.prior;
        let mut best = (0..scores.len())
            .max_by(|&a, &b| total(&scores[a]).total_cmp(&total(&scores[b])))
            .unwrap_or(0);
        let mut model_promoted = best != 0;
        if let Some(chosen) = self.chosen_long_word(items, &whole, &keys, best) {
            best = chosen;
            model_promoted = false;
        }
        *self.last_choice_scores.borrow_mut() = scores;
        self.last_rescored.set(true);
        self.last_choice.set(Some(ChoiceNote {
            from: whole[best].0 - whole[0].0,
            ctx: request.context.chars().count(),
            app: request.from_app,
            ms,
        }));
        if best != 0 {
            if model_promoted {
                self.last_reranked
                    .borrow_mut()
                    .push(items[whole[best].0].text.clone());
            }
            // 只挪参与比较的槽位，夹在其中的形码与人工项保留数字位置。
            for slots in whole[..=best].windows(2).rev() {
                items.swap(slots[0].0, slots[1].0);
            }
        }
        None
    }

    /// 给选词模型对齐（`ChoiceModel::align`）与长期选词保护用的全拼键串：
    /// - 英文模式或全拼直接去掉 `'`；
    /// - 双拼直接辅码命中整段时，用首条全覆盖候选的音节串；
    /// - 双拼 / 注音用整段解干净后的全拼串（混输多读法时取能与主候选对齐的那条）；
    /// - 解不完（含未解尾巴或英文尾段）返回 `None`，不拿半截读法错比。
    fn choice_alignment_keys(
        &self,
        scope: &str,
        items: &[Candidate],
        english: bool,
        model: &dyn ChoiceModel,
    ) -> Option<String> {
        let literal = || scope.chars().filter(|c| *c != '\'').collect();
        if english || self.composing_code() || (self.shuangpin.is_none() && !self.zhuyin) {
            return Some(literal());
        }
        if self.direct_aux_active() {
            let snapshot = self.direct_aux_consumptions.borrow();
            if snapshot.scope == scope && !snapshot.consumptions.is_empty() {
                return items.iter().find_map(|candidate| {
                    if !matches!(
                        candidate.kind,
                        CandidateKind::Chinese | CandidateKind::Sentence
                    ) || candidate.syllables.is_empty()
                    {
                        return None;
                    }
                    let covers_all = snapshot.consumptions.iter().any(|(t, k, s, consumed)| {
                        *consumed == scope.len()
                            && t == &candidate.text
                            && *k == candidate.kind
                            && s == &candidate.syllables
                    });
                    covers_all.then(|| candidate.syllables.concat())
                });
            }
        }
        let complete: Vec<String> = self
            .decode_readings(scope)
            .into_iter()
            .filter(|decoded| decoded.tail().is_empty() && !decoded.pinyin().is_empty())
            .map(|decoded| {
                decoded
                    .pinyin()
                    .chars()
                    .filter(|c| *c != '\'')
                    .collect::<String>()
            })
            .collect();
        match complete.as_slice() {
            [] => None,
            [only] => Some(only.clone()),
            many => {
                // 混输多读法：优先用能对齐到首个中文/整句候选的那条全拼读法
                let lead = items.iter().find(|c| {
                    matches!(c.kind, CandidateKind::Chinese | CandidateKind::Sentence)
                        && !c.syllables.is_empty()
                });
                if let Some(lead) = lead
                    && let Some(matched) = many
                        .iter()
                        .find(|pinyin| model.align(pinyin, &lead.syllables).is_some())
                {
                    return Some(matched.clone());
                }
                Some(many[0].clone())
            }
        }
    }

    /// 用户在这串键下选得比模型挑的 `best` 多的三字及以上词或整句、或用户自造词（在 `whole` 里的序号）：
    /// 模型看不到个人学习，语言模型又不认识 左上角、多孩家庭、未侵权 或自造短词（清简、奶龙），按分数它们每次都输给
    /// 模型偏爱的候选。普通两字词库词不这样，同一串键这次要词还是要整句由上下文定（`shiyong` 选过 使用，这次要 是用）。
    fn chosen_long_word(
        &self,
        items: &[Candidate],
        whole: &[(usize, Vec<u32>)],
        keys: &str,
        best: usize,
    ) -> Option<usize> {
        let weight = |k: usize| self.learner.choice_weight(keys, &items[whole[k].0].text);
        (0..whole.len())
            .filter(|&k| {
                let candidate = &items[whole[k].0];
                match candidate.kind {
                    CandidateKind::Chinese => {
                        candidate.text.chars().count() >= CHOSEN_WORD_MIN_CHARS
                            || self.is_user_word(candidate)
                    }
                    CandidateKind::Sentence => {
                        candidate.text.chars().count() >= CHOSEN_WORD_MIN_CHARS
                    }
                    _ => false,
                }
            })
            .max_by_key(|&k| weight(k))
            .filter(|&k| weight(k) > weight(best))
    }

    /// 这段音节的字分布（选词模型按音节出的），整句词图给路径上的字打分用。算好了就给；没算过就记下来，
    /// 等壳停顿后和选词打分一起送去后台（[`Self::request_choice`]），这次先不用。
    pub(in crate::engine) fn char_table(
        &self,
        patterns: &[yima_dictionary::SyllablePattern<'_>],
    ) -> Option<Arc<CharTable>> {
        if !self.allows_neural_reranking() {
            return None;
        }
        let choice = self.choice.as_ref()?;
        let profile = choice.model.profile();
        let limit = self
            .choice_tier
            .context_chars_capped(false, profile.max_context_chars);
        let context = match &self.rescoring_before {
            Some(before) => take_last_chars(before, limit),
            None => self.history.recent(limit).to_owned(),
        };
        let key = compose_key(&context, patterns);
        if let Some(table) = choice.table(&key) {
            return table;
        }
        let mut wanted = choice.compose_wanted.borrow_mut();
        if !wanted.iter().any(|request| request.key == key) {
            wanted.push(ComposeRequest {
                key,
                context,
                syllables: patterns
                    .iter()
                    .map(|p| (p.text.to_owned(), p.complete))
                    .collect(),
            });
        }
        None
    }

    /// 查询开头：上一次查询记下、还没送出的出字与标点请求作废，只留这次要的。逐键打字时每个前缀都会记一条，
    /// 不清的话停键后几十个过时前缀排队先算，整句那张表要等好几百毫秒（空格早就上屏了）。
    pub(super) fn forget_stale_compose(&self) {
        if let Some(choice) = &self.choice {
            choice.compose_wanted.borrow_mut().clear();
            choice.wanted.borrow_mut().take();
            choice.marks_wanted.borrow_mut().take();
        }
    }

    /// 有一页等着选词模型打分、有输入等着出字、或有上下文标点等着预测。
    pub(super) fn choice_pending(&self) -> bool {
        self.choice.as_ref().is_some_and(|choice| {
            choice.wanted.borrow().is_some()
                || !choice.compose_wanted.borrow().is_empty()
                || choice.marks_wanted.borrow().is_some()
        })
    }

    /// 把等着出字的输入、等着的那页或标点预测送去后台；都没有返回 `false`。有字要出时只送出字：它回来后词图会变、
    /// 这一页也跟着变，先给旧页打分是白算，还让出字晚几十毫秒；壳重查后新的一页再来一轮。
    pub(super) fn request_choice(&self) -> bool {
        let Some(choice) = &self.choice else {
            return false;
        };
        let compose: Vec<ComposeRequest> = choice.compose_wanted.borrow_mut().drain(..).collect();
        if !compose.is_empty() {
            choice.wanted.borrow_mut().take();
            choice.marks_wanted.borrow_mut().take();
            choice.worker.submit(Job::Compose(compose));
            return true;
        }
        if let Some(request) = choice.wanted.borrow_mut().take() {
            choice.worker.submit(Job::Score(request));
            return true;
        }
        if let Some(request) = choice.marks_wanted.borrow_mut().take() {
            choice.worker.submit(Job::Marks(request));
            return true;
        }
        false
    }

    /// 收后台打好的分、字分布与上下文标点；最近一次请求的到了返回 `true`。
    pub(super) fn poll_choice(&self) -> bool {
        let Some(choice) = &self.choice else {
            return false;
        };
        let latest = choice.worker.latest();
        let mut updated = false;
        while let Some((serial, finished)) = choice.worker.poll() {
            if serial != latest {
                continue;
            }
            match finished {
                Finished::Scored {
                    request,
                    logits,
                    ms,
                } => {
                    if logits.len() != request.texts.len() {
                        continue;
                    }
                    *choice.scored.borrow_mut() = Some((request, logits, ms));
                }
                Finished::Composed(tables) => {
                    choice.clear_snapshot();
                    for (key, table) in tables {
                        choice.insert_table(key, table);
                    }
                }
                Finished::Marks { request, marks } => {
                    *choice.marks_scored.borrow_mut() = Some((request, marks));
                }
            }
            updated |= serial == latest;
        }
        updated
    }

    /// 按 `[model] next_marks_per_page` 为首选候选补充上下文标点预测候选项（`0` 关闭）。
    /// 中文模式补全角标点，英文模式补半角标点；若后台尚未缓存本次上下文的预测，则记下等停顿后请求。
    pub(super) fn insert_next_marks(&self, items: &mut Vec<Candidate>) {
        if self.next_marks_per_page == 0
            || !self.allows_neural_reranking()
            || items.is_empty()
            || items
                .iter()
                .any(|item| matches!(item.kind, CandidateKind::Code | CandidateKind::Custom(_)))
        {
            return;
        }
        let Some(choice) = &self.choice else {
            return;
        };
        if !choice.model.supports_next_marks()
            || self.aux_filter().is_some()
            || self.single_char_lock
            || self.composition.single_chars()
            || !self.composition.rest().is_empty()
        {
            return;
        }
        let (lead_text, lead_syllables) = {
            let lead = &items[0];
            if lead.text.is_empty()
                || lead.kind.follows_word()
                || matches!(
                    lead.kind,
                    CandidateKind::Shortcut | CandidateKind::Custom(_)
                )
                || ends_with_punctuation(&lead.text)
            {
                return;
            }
            (lead.text.clone(), lead.syllables.clone())
        };
        let profile = choice.model.profile();
        let limit = self
            .choice_tier
            .context_chars_capped(self.english_mode, profile.max_context_chars);
        let before = match &self.rescoring_before {
            Some(before) => take_last_chars(before, limit),
            None => self.history.recent(limit).to_owned(),
        };
        let context = if before.is_empty() {
            lead_text.clone()
        } else {
            let combined = format!("{before}{lead_text}");
            take_last_chars(&combined, limit.max(lead_text.chars().count()))
        };
        let request = MarksRequest {
            context,
            english: self.english_mode,
            limit: self.next_marks_per_page,
        };
        let Some(marks) = choice.marks_cached(&request) else {
            *choice.marks_wanted.borrow_mut() = Some(request);
            return;
        };
        let english = self.english_mode;
        let mut insert_at = 1usize;
        let mut inserted = 0usize;
        for mark in marks {
            if inserted >= self.next_marks_per_page {
                break;
            }
            let mark = mark.trim();
            if mark.is_empty() || (english && !mark.is_ascii()) || (!english && mark.is_ascii()) {
                continue;
            }
            let text = format!("{lead_text}{mark}");
            if items.iter().any(|c| c.text == text) {
                continue;
            }
            items.insert(
                insert_at.min(items.len()),
                Candidate {
                    text,
                    kind: CandidateKind::Symbol,
                    syllables: lead_syllables.clone(),
                    reading: None,
                    translation: None,
                    aux_code: None,
                },
            );
            insert_at += 1;
            inserted += 1;
        }
    }
}

fn ends_with_punctuation(text: &str) -> bool {
    text.chars().last().is_some_and(|ch| {
        matches!(
            ch,
            '，' | '。'
                | '？'
                | '！'
                | '、'
                | '：'
                | '；'
                | '》'
                | '）'
                | '」'
                | '”'
                | '’'
                | ','
                | '.'
                | '?'
                | '!'
                | ':'
                | ';'
                | ')'
                | '"'
                | '\''
        )
    })
}

/// 词 `text`（从第 `start` 个音节起，读音 `syllables`）在字分布里的得分，乘这张表的 [`CharTable::weight`]：
/// 读音与敲的一致的字按「比这个位置最好的字差多少」算（下限 [`EMISSION_FLOOR`]）；敲错边、模糊音改过读音的字
/// 字分布是按敲的音节出的、说明不了它，固定扣 [`ALTERED_EMISSION`]，取舍交给原来的纠错代价。
pub(in crate::engine) fn char_emission(
    table: &CharTable,
    patterns: &[yima_dictionary::SyllablePattern<'_>],
    start: usize,
    text: &str,
    syllables: &[String],
) -> f64 {
    let floor = table.floor();
    let altered = table.altered();
    text.chars()
        .enumerate()
        .map(|(offset, ch)| {
            let slot = start + offset;
            let as_typed = match (patterns.get(slot), syllables.get(offset)) {
                (Some(typed), Some(reading)) => {
                    if typed.complete {
                        reading == typed.text
                    } else {
                        reading.starts_with(typed.text)
                    }
                }
                _ => false,
            };
            if !as_typed {
                return altered;
            }
            table.relative(slot, ch).map_or(floor, f64::from).max(floor)
        })
        .sum::<f64>()
        * table.weight()
}

/// 字分布的缓存键：前文与音节串（敲全的音节后跟 `|`，没敲全的跟 `~`）。
fn compose_key(context: &str, patterns: &[yima_dictionary::SyllablePattern<'_>]) -> String {
    let mut key = String::with_capacity(context.len() + 8 * patterns.len());
    key.push_str(context);
    key.push('\x01');
    for pattern in patterns {
        key.push_str(pattern.text);
        key.push(if pattern.complete { '|' } else { '~' });
    }
    key
}

fn log_softmax(logits: &[f32]) -> Vec<f64> {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max) as f64;
    let sum: f64 = logits.iter().map(|&l| (l as f64 - max).exp()).sum();
    logits.iter().map(|&l| l as f64 - max - sum.ln()).collect()
}

/// 上文最后一个词（按语言模型切词）；上文不是以汉字结尾就当句首。
fn last_word(context: &str, model: &dyn LanguageModel) -> Option<String> {
    let last = context.chars().last()?;
    if !('\u{4e00}'..='\u{9fff}').contains(&last) {
        return None;
    }
    segment_text(context, model)?.pop()?.pop()
}

/// ln P(文本 | 上一个词)：按语言模型切词后逐词累加，不认识的按罕见单字算。
fn text_log_prob(previous: Option<&str>, text: &str, model: &dyn LanguageModel) -> f64 {
    let Some(clauses) = segment_text(text, model) else {
        return UNKNOWN_LOG_PROB * text.chars().count() as f64;
    };
    let mut previous = previous.map(str::to_owned);
    let mut total = 0.0;
    for words in clauses {
        for word in words {
            total += model
                .log_prob(previous.as_deref(), &word)
                .unwrap_or(UNKNOWN_LOG_PROB);
            previous = Some(word);
        }
    }
    total
}

#[cfg(test)]
mod tests;
