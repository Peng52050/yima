//! 快捷造词与逐段引导共用词条格式、落盘和学习，各自决定何时提交。

use crate::candidate::{Candidate, CandidateKind};
use crate::engine::keys::reading_key;
use crate::engine::learning::Learner;
use crate::engine::user_words_yaml::{MadeWord, append_user_word_yaml, format_user_word_code};
use crate::engine::{AutoWordMode, BUFFER_PHRASE_MAX_CHARS, Engine};

/// 主动造词未收录的原因；不包含输入文字或词库路径。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExplicitWordError {
    Private,
    Disabled,
    UnsupportedInput,
    ProtectedWord,
    NoCandidate,
    Incomplete,
    MissingReadings,
    Storage,
}

struct PreparedWord {
    receipt: MadeWord,
    syllables: Vec<String>,
}

impl Engine {
    /// 旧平台的引导键入口。
    pub fn start_making_word(&mut self) -> bool {
        self.try_start_making_word().is_ok()
    }

    /// 引导起始只置一次性标记，逐段选完后才保存。
    pub fn try_start_making_word(&mut self) -> Result<(), ExplicitWordError> {
        self.check_explicit_word()?;
        self.making_word = true;
        Ok(())
    }

    /// 快捷键只提交能完整收录的候选。拒绝后不改变已选词、拼音、光标、引导状态或学习记录。
    pub fn try_commit_explicit_word(
        &mut self,
        candidate: Option<&Candidate>,
    ) -> Result<(String, MadeWord), ExplicitWordError> {
        self.check_explicit_word()?;
        let candidate = candidate.ok_or(ExplicitWordError::NoCandidate)?;
        if !self.word_candidate_allowed(candidate) {
            return Err(ExplicitWordError::UnsupportedInput);
        }
        let scope = self.composition.scope();
        if scope.is_empty() || !self.composition.rest().is_empty() {
            return Err(ExplicitWordError::Incomplete);
        }
        if matches!(
            candidate.kind,
            CandidateKind::Chinese | CandidateKind::Sentence
        ) {
            let restored = self
                .traditional
                .restore(&candidate.text)
                .map(|text| Candidate {
                    text,
                    ..candidate.clone()
                });
            if self.consumed_by(restored.as_ref().unwrap_or(candidate)).0 < scope.len() {
                return Err(ExplicitWordError::Incomplete);
            }
        }

        let prepared = self.prepare_word(candidate)?;
        self.persist_word(&prepared)?;
        self.making_word = true;
        let committed = self.commit(candidate);
        self.making_word = false;
        Ok((committed, self.learn_explicit_word(prepared)))
    }

    /// 引导造词沿用正常选词流程：未选完时留住前段，选完才尝试保存。
    /// 引导中的不合格词照常上屏，但不返回造词回执。
    pub fn commit_make_word(&mut self, candidate: &Candidate) -> (String, Option<MadeWord>) {
        if self.check_explicit_word().is_err() {
            self.cancel_making_word();
            return (self.commit(candidate), None);
        }
        if !self.word_candidate_allowed(candidate) {
            let committed = self.commit(candidate);
            self.cancel_making_word();
            return (committed, None);
        }

        let guided = self.making_word;
        let hold = self.hold_selections;
        let prepared = self.prepare_word(candidate);
        // 引导模式即使关闭了普通选词暂存，也要留下已选段。
        self.hold_selections |= guided;
        self.making_word = true;
        let committed = self.commit(candidate);
        self.hold_selections = hold;
        let partial = !self.composition.is_empty();
        self.making_word = guided && partial;
        if partial {
            return (committed, None);
        }
        let made = prepared.ok().and_then(|word| {
            self.persist_word(&word).ok()?;
            Some(self.learn_explicit_word(word))
        });
        (committed, made)
    }

    fn check_explicit_word(&self) -> Result<(), ExplicitWordError> {
        if self.private {
            return Err(ExplicitWordError::Private);
        }
        if self.auto_word_mode == AutoWordMode::Off || self.learner.muted() {
            return Err(ExplicitWordError::Disabled);
        }
        if self.english_mode || (!self.phonetic && self.code.is_none()) {
            return Err(ExplicitWordError::UnsupportedInput);
        }
        if self.user_words_yaml.is_none() {
            return Err(ExplicitWordError::Storage);
        }
        Ok(())
    }

    fn word_candidate_allowed(&self, candidate: &Candidate) -> bool {
        let kind_ok = if !self.phonetic && self.code.is_some() {
            matches!(candidate.kind, CandidateKind::Code)
        } else {
            matches!(
                candidate.kind,
                CandidateKind::Chinese
                    | CandidateKind::Cloud
                    | CandidateKind::Sentence
                    | CandidateKind::Generated
            )
        };
        kind_ok && candidate.text.chars().all(crate::sentence::is_han)
    }

    fn prepare_word(&self, candidate: &Candidate) -> Result<PreparedWord, ExplicitWordError> {
        let mut raw_text = String::new();
        let mut all_syllables = Vec::new();
        let mut all_aux_hints = Vec::new();
        let is_shape = !self.phonetic;
        for segment in &self.held {
            let text = segment.text.trim();
            let count = text.chars().count();
            if (!is_shape && segment.syllables.len() != count)
                || !text.chars().all(crate::sentence::is_han)
            {
                return Err(ExplicitWordError::MissingReadings);
            }
            raw_text.push_str(text);
            if !is_shape {
                all_syllables.extend(segment.syllables.iter().cloned());
                if segment.aux_codes.len() == count {
                    all_aux_hints.extend(segment.aux_codes.iter().cloned());
                } else {
                    all_aux_hints.extend(std::iter::repeat_n(None, count));
                }
            }
        }
        raw_text.push_str(&candidate.text);
        let restored = self.traditional.restore(&raw_text);
        let text = restored.as_ref().unwrap_or(&raw_text);
        let count = text.chars().count();
        if !(2..=BUFFER_PHRASE_MAX_CHARS).contains(&count) {
            return Err(ExplicitWordError::MissingReadings);
        }
        if self.mentions_contact(text) || (restored.is_some() && self.mentions_contact(&raw_text)) {
            return Err(ExplicitWordError::ProtectedWord);
        }
        if is_shape {
            if !text.chars().all(crate::sentence::is_han) {
                return Err(ExplicitWordError::MissingReadings);
            }
            let scheme = self.code.as_ref().ok_or(ExplicitWordError::UnsupportedInput)?;
            let code = scheme
                .derive_explicit_phrase_code(text)
                .or_else(|| self.fallback_shape_phrase_code(count))
                .ok_or(ExplicitWordError::MissingReadings)?;
            return Ok(PreparedWord {
                receipt: MadeWord {
                    text: restored.unwrap_or(raw_text),
                    code,
                },
                syllables: Vec::new(),
            });
        }
        if !candidate.syllables.is_empty() {
            all_syllables.extend(candidate.syllables.iter().cloned());
        } else if matches!(
            candidate.kind,
            CandidateKind::Sentence | CandidateKind::Generated
        ) && let Some(words) = self.sentence_words(candidate)
        {
            all_syllables.extend(words.into_iter().flat_map(|word| word.syllables));
        }
        all_aux_hints.extend(self.resolve_candidate_aux_hints(candidate));

        if count != all_syllables.len()
            || all_syllables
                .iter()
                .any(|s| s.is_empty() || !s.bytes().all(|c| c.is_ascii_lowercase()))
        {
            return Err(ExplicitWordError::MissingReadings);
        }
        let code = format_user_word_code(
            text,
            &all_syllables,
            &all_aux_hints,
            |ch| self.lookup_char_aux(ch),
            self.aux_code_key,
            self.user_word_code_rule,
        );
        Ok(PreparedWord {
            receipt: MadeWord {
                text: restored.unwrap_or(raw_text),
                code,
            },
            syllables: all_syllables,
        })
    }

    fn fallback_shape_phrase_code(&self, char_count: usize) -> Option<String> {
        let tail = self.composition.scope();
        if self.held.is_empty()
            && !tail.is_empty()
            && tail.len() <= 10
            && tail.bytes().all(|b| b.is_ascii_lowercase())
        {
            return Some(tail.to_owned());
        }
        let segs: Vec<&str> = self
            .held
            .iter()
            .map(|h| h.keys.text())
            .chain(std::iter::once(tail))
            .collect();
        if segs.len() == char_count
            && segs
                .iter()
                .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase()))
        {
            return crate::CodeScheme::compose_shape_phrase_code(&segs);
        }
        None
    }

    fn persist_word(&self, prepared: &PreparedWord) -> Result<(), ExplicitWordError> {
        let path = self
            .user_words_yaml
            .as_ref()
            .ok_or(ExplicitWordError::Storage)?;
        let MadeWord { text, code } = &prepared.receipt;
        append_user_word_yaml(path, text, code).map_err(|err| {
            tracing::warn!(%err, "写入 user_words.dict.yaml 失败");
            ExplicitWordError::Storage
        })
    }

    fn learn_explicit_word(&mut self, prepared: PreparedWord) -> MadeWord {
        let PreparedWord { receipt, syllables } = prepared;
        let text = &receipt.text;
        if !self.phonetic {
            if let Some(scheme) = &self.code {
                let scheme_key = scheme.key.clone();
                self.learner
                    .learn_code_word(&scheme_key, text, &receipt.code);
                self.learner.record(&Candidate {
                    text: text.clone(),
                    kind: CandidateKind::Code,
                    syllables: Vec::new(),
                    reading: None,
                    translation: None,
                    aux_code: Some(receipt.code.clone()),
                });
                self.learner.record_choice(&receipt.code, "", text);
            }
            self.learner.flush();
            self.forget_span_cache();
            return receipt;
        }
        let made_candidate = Candidate {
            text: text.clone(),
            kind: CandidateKind::Chinese,
            syllables: syllables.clone(),
            reading: None,
            translation: None,
            aux_code: None,
        };
        self.learner.learn_word(text, &syllables);
        self.learner.record(&made_candidate);
        let reading = reading_key(syllables.iter().map(String::as_str));
        let raw_key = syllables.concat();
        self.learner.record_choice(&raw_key, &reading, text);
        let abbr = self.abbreviation_key(&syllables, &raw_key);
        if !abbr.is_empty() {
            self.learner.record_choice(&abbr, "", text);
        }
        self.learner.flush();
        self.forget_span_cache();
        receipt
    }
}
