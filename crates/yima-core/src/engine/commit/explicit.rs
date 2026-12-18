//! 快捷造词与逐段引导共用词条格式、落盘和学习，各自决定何时提交。

use crate::candidate::{Candidate, CandidateKind};
use crate::engine::keys::reading_key;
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
        let held_chars: usize = self
            .held
            .iter()
            .map(|segment| segment.text.chars().count())
            .sum();
        let total_chars = held_chars + candidate.text.chars().count();
        if scope.is_empty() {
            return Err(ExplicitWordError::Incomplete);
        }
        let consumed = if matches!(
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
            self.consumed_by(restored.as_ref().unwrap_or(candidate)).0
        } else {
            scope.len()
        };
        let rest_non_empty = !self.composition.rest().is_empty();
        // 已有完整 2+ 字词并覆盖前缀读音/码段时允许前缀显式造词（保留未选余串）；单字余串仍需选到末尾。
        if total_chars < 2 && (rest_non_empty || consumed < scope.len()) {
            return Err(ExplicitWordError::Incomplete);
        }
        if matches!(
            candidate.kind,
            CandidateKind::Chinese | CandidateKind::Sentence
        ) && (consumed == 0 || (rest_non_empty && consumed < scope.len()))
        {
            return Err(ExplicitWordError::Incomplete);
        }

        let prepared = self.prepare_word(candidate)?;
        self.persist_word(&prepared)?;
        self.making_word = true;
        let committed = self.commit(candidate);
        self.making_word = false;
        Ok((committed, self.learn_explicit_word(prepared)))
    }

    /// 快捷加词通道（参考小小 `Ctrl+Shift+I`）：直接以文本与可选编码加入 `user_words*.dict.yaml` 并实时生效。
    pub fn try_add_explicit_word(
        &mut self,
        text: &str,
        code: Option<&str>,
    ) -> Result<MadeWord, ExplicitWordError> {
        self.check_explicit_word()?;
        let trimmed = text.trim();
        let restored = self.traditional.restore(trimmed);
        let word = restored.as_deref().unwrap_or(trimmed);
        if !is_makeable_word_text(word) {
            return Err(ExplicitWordError::MissingReadings);
        }
        if self.mentions_contact(word) || (restored.is_some() && self.mentions_contact(trimmed)) {
            return Err(ExplicitWordError::ProtectedWord);
        }
        if !self.phonetic {
            let scheme = self.code.as_ref().ok_or(ExplicitWordError::UnsupportedInput)?;
            let derived = code
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 10 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
                .map(|s| s.to_ascii_lowercase())
                .or_else(|| scheme.derive_explicit_phrase_code(word))
                .ok_or(ExplicitWordError::MissingReadings)?;
            let prepared = PreparedWord {
                receipt: MadeWord {
                    text: word.to_owned(),
                    code: derived,
                },
                syllables: Vec::new(),
            };
            self.persist_word(&prepared)?;
            return Ok(self.learn_explicit_word(prepared));
        }

        let mut syllables = Vec::new();
        if let Some(raw_code) = code.map(str::trim).filter(|s| !s.is_empty()) {
            for part in raw_code.split_whitespace() {
                let head = part
                    .split_once(|c: char| !c.is_ascii_alphanumeric())
                    .map_or(part, |(h, _)| h)
                    .to_ascii_lowercase();
                if head.is_empty() || !head.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    return Err(ExplicitWordError::MissingReadings);
                }
                syllables.push(head);
            }
        } else {
            for ch in word.chars() {
                if ch.is_ascii_alphanumeric() {
                    syllables.push(ch.to_ascii_lowercase().to_string());
                } else if let Some(syl) = self.first_char_syllable(ch) {
                    syllables.push(syl);
                } else {
                    return Err(ExplicitWordError::MissingReadings);
                }
            }
        }
        let aligned = align_mixed_syllables(word, syllables)
            .ok_or(ExplicitWordError::MissingReadings)?;
        let hints = vec![None; word.chars().count()];
        let formatted = format_user_word_code(
            word,
            &aligned,
            &hints,
            |ch| self.lookup_char_aux(ch),
            self.aux_code_key,
            self.user_word_code_rule,
        );
        let prepared = PreparedWord {
            receipt: MadeWord {
                text: word.to_owned(),
                code: formatted,
            },
            syllables: aligned,
        };
        self.persist_word(&prepared)?;
        Ok(self.learn_explicit_word(prepared))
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
        if self.privacy == crate::InputPrivacy::Password {
            return Err(ExplicitWordError::Private);
        }
        if self.auto_word_mode == AutoWordMode::Off || self.learner.learning_disabled() {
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
        kind_ok && candidate.text.chars().all(is_makeable_char) && candidate.text.chars().any(crate::sentence::is_han)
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
                || !text.chars().all(is_makeable_char)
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
        if !is_makeable_word_text(text) {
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

        let all_syllables =
            align_mixed_syllables(text, all_syllables).ok_or(ExplicitWordError::MissingReadings)?;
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

    pub(in crate::engine) fn persist_auto_word(&self, text: &str, syllables: &[String]) {
        let Some(path) = self.user_words_yaml.as_ref() else {
            return;
        };
        if self.privacy.mutes_background() || self.learner.muted() {
            return;
        }
        let hints = vec![None; text.chars().count()];
        let code = format_user_word_code(
            text,
            syllables,
            &hints,
            |ch| self.lookup_char_aux(ch),
            self.aux_code_key,
            self.user_word_code_rule,
        );
        if let Err(err) = append_user_word_yaml(path, text, &code) {
            tracing::warn!(%err, "自动造词同步写入 user_words.dict.yaml 失败");
        }
    }

    fn first_char_syllable(&self, ch: char) -> Option<String> {
        let mut buf = [0u8; 4];
        let target = ch.encode_utf8(&mut buf);
        let mut best: Option<(u32, String)> = None;
        for dict in self.all_dictionaries() {
            for hit in dict.entries() {
                if hit.text == target
                    && !hit.pinyin.contains(' ')
                    && hit.pinyin.bytes().all(|b| b.is_ascii_lowercase())
                    && best.as_ref().is_none_or(|(freq, _)| hit.frequency > *freq)
                {
                    best = Some((hit.frequency, hit.pinyin.to_owned()));
                }
            }
        }
        best.map(|(_, syl)| syl)
    }

    fn learn_explicit_word(&mut self, prepared: PreparedWord) -> MadeWord {
        let PreparedWord { receipt, syllables } = prepared;
        let text = &receipt.text;
        if !self.phonetic {
            if let Some(scheme_key) = self.code.as_ref().map(|s| s.key.clone()) {
                let learner = self.learner.inner_mut();
                learner.learn_code_word(&scheme_key, text, &receipt.code);
                learner.record(&Candidate {
                    text: text.clone(),
                    kind: CandidateKind::Code,
                    syllables: Vec::new(),
                    reading: None,
                    translation: None,
                    aux_code: Some(receipt.code.clone()),
                });
                learner.record_choice(&receipt.code, "", text);
                learner.flush();
            } else {
                self.learner.inner_mut().flush();
            }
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
        let reading = reading_key(syllables.iter().map(String::as_str));
        let raw_key = syllables.concat();
        let abbr = self.abbreviation_key(&syllables, &raw_key);
        let learner = self.learner.inner_mut();
        learner.learn_word(text, &syllables);
        learner.record(&made_candidate);
        learner.record_choice(&raw_key, &reading, text);
        if !abbr.is_empty() {
            learner.record_choice(&abbr, "", text);
        }
        learner.flush();
        self.forget_span_cache();
        receipt
    }
}

fn is_makeable_char(c: char) -> bool {
    crate::sentence::is_han(c) || c.is_ascii_alphanumeric()
}

fn is_makeable_word_text(text: &str) -> bool {
    let count = text.chars().count();
    (2..=BUFFER_PHRASE_MAX_CHARS).contains(&count)
        && text.chars().any(crate::sentence::is_han)
        && text.chars().all(is_makeable_char)
}

/// 将读取到的音节与文本字符对齐：纯汉字按 1:1 校验，中英数混词允许音节只覆盖汉字或逐字符对齐。
fn align_mixed_syllables(text: &str, syllables: Vec<String>) -> Option<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty()
        || syllables
            .iter()
            .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return None;
    }
    if syllables.len() == chars.len() {
        return Some(syllables);
    }
    let han_count = chars.iter().filter(|&&c| crate::sentence::is_han(c)).count();
    if syllables.len() == han_count && han_count < chars.len() {
        let mut iter = syllables.into_iter();
        let mut aligned = Vec::with_capacity(chars.len());
        for ch in chars {
            if crate::sentence::is_han(ch) {
                aligned.push(iter.next()?);
            } else if ch.is_ascii_alphanumeric() {
                aligned.push(ch.to_ascii_lowercase().to_string());
            } else {
                return None;
            }
        }
        return Some(aligned);
    }
    None
}
