//! 形码查询：编码按前缀查码表，没有切分、没有整句，快捷写法与 emoji 照配；以及与拼音的混输。

use std::collections::HashSet;
use std::time::Instant;

use crate::engine::keys::choice_key;
use crate::engine::{Learner, MAX_CANDIDATES};
use crate::ranking::Scored;
use crate::{
    Candidate, CandidateKind, CandidateList, CodeScheme, Engine, ParseError, Query, Timings,
    ranking, sentence, shortcut,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::engine) struct NoPatternSeg {
    pub end: usize,
    pub text: String,
    pub code: String,
    pub exact: bool,
}

#[derive(Debug, Clone)]
pub(in crate::engine) struct NoPatternPath {
    pub segments: Vec<NoPatternSeg>,
    pub score: f64,
}

impl Engine {
    pub(in crate::engine) fn code_hits(
        &self,
        keys: &str,
        limit: usize,
    ) -> Vec<yima_dictionary::Match<'_>> {
        let Some(scheme) = &self.code else {
            return Vec::new();
        };
        let mut hits = scheme.table.lookup(keys, limit);
        if let Some(words) = self.learner.user_code_words(&scheme.key) {
            hits.extend(words.lookup(keys, limit));
        }
        let mut seen = HashSet::new();
        hits.retain(|hit| seen.insert((hit.text, hit.pinyin)));
        hits
    }

    /// 纯形码候选：编码打全的词排在同前缀的更长编码词前面，组内保持码表顺序。
    ///
    /// 拼音那一套在这里都不成立：编码不需要切分，没有简拼与模糊音，一处编辑的拼写纠错更不适用，
    /// 整句转换、中英混输与神经重排也没有可以展开的东西。反过来，译词标注、生词记录、输入日志、
    /// 用户选择学习与个人 n-gram 都按上屏的词工作，与拼音方案共用同一条路。
    ///
    /// 快捷写法（`rq` / `sj` / `xq`）排在编码打全的字词后面：这几个也是常用字的编码前缀（`rq` 是 的 的 `rqyy`），
    /// 不抢首选；emoji 与「日期 / 时间 / 星期」的快捷写法按上屏的字词配，与拼音一样。
    pub(super) fn query_code(&self, keys: &str, rest: String, start: Instant) -> Query {
        // 纯 86 五笔下 `z` 开头进入临时拼音反查：走拼音查询并给中文候选附带五笔编码（#355）。
        if let Some(pinyin) = self.wubi_temp_pinyin(keys) {
            return self.query_wubi_temp_pinyin(pinyin, keys, rest, start);
        }
        let (mut query, exact) = self.query_code_counted(keys, rest, start);
        let items = &mut query.candidates.items;
        let shortcuts = shortcut::candidates_with_modes_and_clipboard(
            keys,
            '\0',
            &jiff::ZonedDateTime::now(),
            true,
            None,
        );
        let position = exact.min(items.len());
        items.splice(position..position, shortcuts);
        self.insert_emoji(items);
        self.insert_keyword_shortcuts(items);
        query
    }

    /// 纯五笔/形码 `z` 临时拼音反查：去掉前导前缀走拼音查询，并给候选标出当前形码全码与带调拼音。
    fn query_wubi_temp_pinyin(
        &self,
        pinyin: &str,
        keys: &str,
        rest: String,
        start: Instant,
    ) -> Query {
        let scheme = self.code.as_ref().expect("只在形码方案下调用");
        let Ok(mut query) = self.query_phonetic(pinyin, rest.clone(), start) else {
            return self.query_raw(keys, rest, start);
        };
        if self.reverse_cfg.show_main_code {
            annotate_code_hints(scheme, &mut query.candidates.items);
        }
        if self.reverse_cfg.show_toned_pinyin {
            for cand in &mut query.candidates.items {
                if cand.reading.is_none()
                    && cand.kind == CandidateKind::Chinese
                    && cand.text.chars().count() == 1
                    && let Some(ch) = cand.text.chars().next()
                {
                    cand.reading = crate::chaizi::reading_of(ch);
                }
            }
        }
        let pfx = if self.reverse_cfg.pinyin_prefix.is_empty() {
            "z"
        } else {
            self.reverse_cfg.pinyin_prefix.as_str()
        };
        let body = match &query.correction {
            Some(correction) => correction.segmentation.joined("'"),
            None => super::join_marked(&query.segmentations, &query.tail),
        };
        query.typed_display = Some(if body.is_empty() {
            keys.to_owned()
        } else {
            format!("{pfx}'{body}")
        });
        query
    }

    /// 同 [`Self::query_code`]，另带回排在最前面的「编码打全」的候选有几条（混输按它分两段）。
    fn query_code_counted(&self, keys: &str, rest: String, start: Instant) -> (Query, usize) {
        let table = &self.code.as_ref().expect("只在形码方案下调用").table;
        // 编码以外的字符（非 `a-z` 且非码表声明的扩展符号键）交给原样上屏那条路
        if !keys.chars().all(|c| table.accepts_key(c)) {
            return (self.query_raw(keys, rest, start), 0);
        }
        let parse = start.elapsed();

        let start = Instant::now();
        let log_total = (table.total_frequency() as f64).max(1.0).ln();
        let mut hits = self.code_hits(keys, MAX_CANDIDATES);
        let mut coverage = keys.len();
        if hits.is_empty() && self.making_word && keys.len() > 1 {
            for len in (1..keys.len()).rev() {
                if !keys.is_char_boundary(len) {
                    continue;
                }
                let prefix_hits = self.code_hits(&keys[..len], MAX_CANDIDATES);
                if !prefix_hits.is_empty() {
                    hits = prefix_hits;
                    coverage = len;
                    break;
                }
            }
        }
        let is_no_pattern = !self.phonetic
            && self
                .code
                .as_ref()
                .is_some_and(CodeScheme::no_pattern_active);
        let dp_paths = if is_no_pattern {
            self.code
                .as_ref()
                .map(|scheme| self.no_pattern_dp(keys, scheme))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let fixed_order = self.uses_shape_only() && !is_no_pattern;
        let single_letter_order = (!fixed_order && keys.len() == 1).then(|| {
            hits.iter()
                .filter(|hit| hit.exact)
                .map(|hit| hit.text.to_owned())
                .collect::<Vec<_>>()
        });
        if fixed_order {
            // 基表先于个人表。同组保持各表查找顺序，不让学习或语言模型改动按键上屏。
            hits.sort_by_key(|hit| !hit.exact);
            hits.truncate(MAX_CANDIDATES);
        }
        let mut scored: Vec<Scored<'_>> = hits
            .into_iter()
            .map(|hit| Scored {
                hit,
                // 编码是前缀匹配：没有「最后一个音节打完了」这回事，也不吃简拼、模糊音与敲错
                full_last: true,
                coverage,
                abbreviated: 0,
                weight: if fixed_order {
                    0
                } else {
                    self.learner.weight(hit.text)
                },
                penalty: 0.0,
                tone_cost: 0,
                split: false,
            })
            .collect();
        let lookup = start.elapsed();

        // 同一段编码下选过的词优先，再按上下文得分（上一个上屏的词）；词频只在模型不认识时兜底
        let start = Instant::now();
        if !fixed_order {
            let letters = choice_key(keys, keys.len());
            ranking::rank(&mut scored, MAX_CANDIDATES, |item| {
                let choice = letters
                    .get(..item.coverage)
                    .map_or(0, |input| self.learner.choice_weight(input, item.hit.text));
                let log_prob = sentence::transition_log_prob(
                    &*self.language_model,
                    self.personal(),
                    self.chain.context(),
                    item.hit.text,
                    sentence::fallback_log_prob(
                        item.hit.text,
                        item.hit.frequency,
                        item.hit.secondary,
                        log_total,
                    ),
                );
                (choice, log_prob)
            });
        }
        // 一级简码的码表顺序优先于个人选择与上下文排序。
        if let Some(order) = single_letter_order {
            let mut first_level = Vec::with_capacity(order.len());
            for text in order {
                if let Some(position) = scored
                    .iter()
                    .position(|item| item.hit.text == text && item.hit.exact)
                {
                    first_level.push(scored.remove(position));
                }
            }
            first_level.append(&mut scored);
            scored = first_level;
        }
        let rank = start.elapsed();
        let exact_count_direct = scored.iter().take_while(|s| s.hit.exact).count();
        let show_code =
            self.making_word || self.code.as_ref().is_some_and(|scheme| scheme.show_code);
        let mut items: Vec<Candidate> = scored
            .into_iter()
            .map(|s| Candidate {
                text: s.hit.text.to_owned(),
                kind: CandidateKind::Code,
                // 编码不是拼音音节：候选窗按音节高亮的部分对形码没有意义，留空
                syllables: Vec::new(),
                reading: None,
                translation: None,
                aux_code: show_code.then(|| s.hit.pinyin.to_owned()),
            })
            .collect();
        let mut exact = exact_count_direct;
        let mut typed_display = None;

        if is_no_pattern && let Some(first_path) = dp_paths.first() {
            let mut sentence_items = Vec::new();
            let mut seen_text = HashSet::new();
            for path in &dp_paths {
                if path.segments.len() < 2 {
                    continue;
                }
                let text: String = path.segments.iter().map(|s| s.text.as_str()).collect();
                if seen_text.insert(text.clone()) {
                    let joined_codes: String = path
                        .segments
                        .iter()
                        .map(|s| s.code.as_str())
                        .collect::<Vec<_>>()
                        .join("'");
                    sentence_items.push(Candidate {
                        text,
                        kind: CandidateKind::Code,
                        syllables: Vec::new(),
                        reading: None,
                        translation: None,
                        aux_code: show_code.then_some(joined_codes),
                    });
                }
            }
            if !sentence_items.is_empty() {
                if first_path.segments.len() >= 2 {
                    typed_display = Some(
                        first_path
                            .segments
                            .iter()
                            .map(|s| s.code.as_str())
                            .collect::<Vec<_>>()
                            .join("'"),
                    );
                }
                let prefer_sentence =
                    exact_count_direct == 0 || first_path.segments.len() >= 2;
                let mut lead_words = Vec::new();
                if let Some(seg0) = first_path.segments.first()
                    && seg0.end < keys.len()
                {
                    for hit in self.code_hits(&keys[..seg0.end], 6) {
                        if hit.exact {
                            lead_words.push(Candidate {
                                text: self.traditional.convert(hit.text),
                                kind: CandidateKind::Code,
                                syllables: Vec::new(),
                                reading: None,
                                translation: None,
                                aux_code: show_code.then(|| hit.pinyin.to_owned()),
                            });
                        }
                    }
                }
                let mut combined = Vec::new();
                let mut dup = HashSet::new();
                if prefer_sentence {
                    for c in sentence_items
                        .into_iter()
                        .chain(lead_words)
                        .chain(items)
                    {
                        if dup.insert(c.text.clone()) {
                            combined.push(c);
                        }
                    }
                } else {
                    let head = items.split_off(exact_count_direct);
                    for c in items
                        .into_iter()
                        .chain(sentence_items)
                        .chain(lead_words)
                        .chain(head)
                    {
                        if dup.insert(c.text.clone()) {
                            combined.push(c);
                        }
                    }
                }
                combined.truncate(MAX_CANDIDATES);
                items = combined;
                exact = items.len().min(exact.max(1));
            }
        }
        let query = Query {
            // 形码没有切分：preedit 的显示串靠 `tail` 原样带出去（见 `Query::marked_text`）
            segmentations: Vec::new(),
            spelled: 0,
            candidates: CandidateList { items },
            tail: keys.to_owned(),
            text: self.composition.text().to_owned(),
            cursor: self.composition.cursor(),
            rest,
            decoded_keys: false,
            shuangpin_raw_preedit: false,
            shuangpin_raw_window: false,
            typed_display,
            typed_case: None,
            pinyin_choices: Vec::new(),
            correction: None,
            aux: None,
            syllable_aux: Vec::new(),
            held: String::new(),
            reranked: Vec::new(),
            timings: Timings {
                parse,
                lookup,
                rank,
            },
        };
        (query, exact)
    }

    /// 无格式顶功 DP 整句切分（在允许任意编码长度共存的码表上寻找最优路径）。
    pub(in crate::engine) fn no_pattern_dp(
        &self,
        keys: &str,
        scheme: &CodeScheme,
    ) -> Vec<NoPatternPath> {
        if keys.is_empty() || !keys.chars().all(|c| scheme.table.accepts_key(c)) {
            return Vec::new();
        }
        let len = keys.len();
        let max_seg = scheme.effective_code_length().clamp(4, 8);
        let log_total = (scheme.table.total_frequency() as f64).max(1.0).ln();
        let chain_ctx = self.chain.context();
        let mut beam: Vec<Vec<NoPatternPath>> = vec![Vec::new(); len + 1];
        beam[0].push(NoPatternPath {
            segments: Vec::new(),
            score: 0.0,
        });

        for i in 0..len {
            if beam[i].is_empty() || !keys.is_char_boundary(i) {
                continue;
            }
            let parents = beam[i].clone();
            for end in (i + 1)..=(i + max_seg).min(len) {
                if !keys.is_char_boundary(end) {
                    continue;
                }
                let sub = &keys[i..end];
                let all_hits = self.code_hits(sub, 6);
                let exact_hits: Vec<_> = all_hits.iter().filter(|h| h.exact).take(3).collect();
                let cand_hits: Vec<_> = if !exact_hits.is_empty() {
                    exact_hits
                } else if end == len {
                    all_hits.iter().take(2).collect()
                } else {
                    continue;
                };
                for parent in &parents {
                    let prev_count = parent.segments.len();
                    let ctx = match prev_count {
                        0 => chain_ctx,
                        1 => match chain_ctx.previous {
                            Some(prev_commit) => {
                                sentence::Context::after_two(prev_commit, &parent.segments[0].text)
                            }
                            None => sentence::Context::after(&parent.segments[0].text),
                        },
                        n => sentence::Context::after_two(
                            &parent.segments[n - 2].text,
                            &parent.segments[n - 1].text,
                        ),
                    };
                    for (idx, hit) in cand_hits.iter().enumerate() {
                        let fallback = sentence::fallback_log_prob(
                            hit.text,
                            hit.frequency,
                            hit.secondary,
                            log_total,
                        );
                        let lm = sentence::transition_log_prob(
                            &*self.language_model,
                            self.personal(),
                            ctx,
                            hit.text,
                            fallback,
                        );
                        let choice = (self.learner.choice_weight(sub, hit.text) as f64) * 1.5;
                        let split_cost = if i == 0 { 0.0 } else { -0.35 };
                        let len_bonus = if hit.exact {
                            (sub.len().saturating_sub(1) as f64) * 0.25
                        } else {
                            -4.5
                        };
                        let step = lm + choice + split_cost + len_bonus - (idx as f64) * 0.02;
                        let mut segments = parent.segments.clone();
                        segments.push(NoPatternSeg {
                            end,
                            text: hit.text.to_owned(),
                            code: sub.to_owned(),
                            exact: hit.exact,
                        });
                        beam[end].push(NoPatternPath {
                            segments,
                            score: parent.score + step,
                        });
                    }
                }
                if beam[end].len() > 1 {
                    beam[end].sort_by(|a, b| {
                        b.score
                            .partial_cmp(&a.score)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    });
                    let mut seen = HashSet::new();
                    beam[end].retain(|path| {
                        let key: String = path.segments.iter().map(|s| s.text.as_str()).collect();
                        seen.insert(key)
                    });
                    beam[end].truncate(4);
                }
            }
        }
        std::mem::take(&mut beam[len])
    }

    /// 混输：形码与拼音两边都出候选。缺省编码打全的形码词在最前，其次拼音，只命中前缀的形码词垫后。
    ///
    /// 打全的编码是精确的（`ga` 就是 开）；只敲了前缀的形码词一律放前面的话，`kai` 的首选会变成
    /// 编码 `kaik` 的 中共党员，拼音就没法用了。拼音那条路给不出解析时（`ggll` 切不成音节）不算失败，
    /// 整个查询按形码的结果走；五笔码最长 4 位，第 5 个字母起形码查不到东西，自然只剩拼音。
    /// 显式开启 `mixed_top` 时，前缀形码也优先，满码续输由壳在下一字母进缓冲区前顶字。
    pub(super) fn query_mixed(
        &self,
        keys: &str,
        rest: String,
        start: Instant,
    ) -> Result<Query, ParseError> {
        let (code, exact) = self.query_code_counted(keys, rest.clone(), start);
        let mut query = match self.query_phonetic(keys, rest, start) {
            Ok(query) => query,
            Err(error) => {
                // 拼音读不出来，但形码有东西：把形码那条留着，出错只在两边都空时才算
                if code.candidates.items.is_empty() {
                    return Err(error);
                }
                return Ok(code);
            }
        };
        let mut prefixed = code.candidates.items;
        let priority = if self.code.as_ref().is_some_and(|scheme| scheme.mixed_top) {
            prefixed.len()
        } else {
            exact.min(prefixed.len())
        };
        let tail = prefixed.split_off(priority);
        // 同一个词可能两边都命中，按文本去重，靠前的那条留着
        let mut seen: HashSet<String> = HashSet::new();
        let mut combined: Vec<Candidate> = prefixed
            .into_iter()
            .chain(std::mem::take(&mut query.candidates.items))
            .chain(tail)
            .filter(|candidate| seen.insert(candidate.text.clone()))
            .take(MAX_CANDIDATES)
            .collect();
        if let Some(scheme) = self.code.as_ref().filter(|scheme| scheme.show_code) {
            annotate_code_hints(scheme, &mut combined);
        }
        query.candidates.items = combined;
        Ok(query)
    }
}

/// 给中文候选（字词、整句、生成）标上形码编码，已带码段的不动。
fn annotate_code_hints(scheme: &CodeScheme, items: &mut [Candidate]) {
    for candidate in items {
        if matches!(
            candidate.kind,
            CandidateKind::Chinese | CandidateKind::Sentence | CandidateKind::Generated
        ) && candidate.aux_code.is_none()
        {
            candidate.aux_code = scheme.hint_code(&candidate.text);
        }
    }
}
