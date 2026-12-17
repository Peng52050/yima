//! 辅码态与直接辅码：触发键与聚拢键的判定、码段的增删、码表查询。
//! 引导键模式下码段独立于拼音缓冲区（见 [`Engine`] 的 `aux_code` 字段）；
//! 直接辅码模式下辅码与聚拢键留在拼音缓冲区内，由词图统一切分。

use std::borrow::Cow;

use super::{AuxSegment, Engine};
use crate::fuzzy::FuzzyRules;
use crate::shuangpin::Layout;

/// 连续输入间隔符后候选单字优先策略（配置项 `[general] delimiter_single_char_first`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DelimiterSingleCharMode {
    /// 关闭。
    Off,

    /// 仅在辅码触发符 / 临时单字间隔符后，或编码以 `'` 结尾时单字优先（不误伤 `xi'an` 中间消歧）。
    #[default]
    AuxAndTrailing,

    /// 只要处于辅码或包含任意分隔符，一律单字优先。
    Always,
}

/// 辅码输入模式（配置项 `[general] aux_code_mode`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AuxCodeMode {
    /// 引导键模式（缺省）：按触发键（如 `;`）进入辅码态后输入辅码。
    #[default]
    Trigger,

    /// 万象式直接辅码：双拼下免引导键，第 3 码直接作 1 位辅码参与单字与整句切分，
    /// 4 码后按聚拢键（如 `/`）将前 4 码锁定为「2 码双拼 + 2 码辅码」单字；
    /// 切到全拼时自动回退为引导键模式。
    Direct,
}

/// 触发键 / 聚拢键校验：单字符、ASCII 可打印、不是字母数字、不是 `'`（拼音隔音符）、不是当前翻页键。
/// 翻页键按当前配置动态排除（`[ ]`、`,.` 只有真配成 `[general] page_keys` 才拒）。设置页与配置加载共用。
pub fn is_valid_aux_code_key(key: char, page_keys: (char, char)) -> bool {
    key.is_ascii_graphic()
        && !key.is_ascii_alphanumeric()
        && key != '\''
        && key != page_keys.0
        && key != page_keys.1
}

/// 判定在 `prefix`（聚拢键之前的全部字符）末尾紧跟聚拢键时，前 4 个键是否构成合法的
/// 「2 码双拼 + 2 码辅码」锁字单元（且前面不会留下落单的 1 个孤立键，避免误伤 `src/`、`a/b` 等短路径）。
pub(in crate::engine) fn can_lock_gather_prefix(
    prefix: &str,
    layout: &Layout,
    fuzzy: &FuzzyRules,
    gather_key: char,
) -> bool {
    // 取最后一个 `'` 或聚拢键之后的当前连续按键段
    let chunk = prefix.rsplit(['\'', gather_key]).next().unwrap_or("");
    let chars: Vec<char> = chunk.chars().collect();
    if chars.len() < 4 || chars.len() == 5 {
        return false;
    }
    let tail = &chars[chars.len() - 4..];
    layout.pair(tail[0], tail[1], fuzzy).is_some()
        && tail[2].is_ascii_lowercase()
        && tail[3].is_ascii_lowercase()
}

impl Engine {
    /// 双拼直接辅码当前是否生效：辅码开着、模式为直接辅码、有可用码表、当前在双拼方案下，
    /// 且不在英文 / 九宫格 / 注音模式。切到全拼时自动回退为 `false`（走引导键模式）。
    pub fn direct_aux_active(&self) -> bool {
        self.aux_enabled
            && self.aux_mode == AuxCodeMode::Direct
            && !self.aux_codes.is_empty()
            && self.shuangpin.is_some()
            && !self.english_mode
            && !self.nine_key
            && !self.zhuyin
    }

    /// 双拼直接辅码下，敲下 `key` 是否作为聚拢键收进缓冲区（将前 4 码锁定为「2 码双拼 + 2 码辅码」单字）。
    /// 壳在标点分流之前调这里（与 [`Self::takes_semicolon`] 同路），命中时把 `key` 交给 [`Self::push`]。
    pub fn takes_aux_gather(&self, key: char) -> bool {
        let Some(gather_key) = self.aux_gather_key else {
            return false;
        };
        if !self.direct_aux_active()
            || key != gather_key
            || self.composition.is_empty()
            || self.expression_mode()
            || self.question_mode()
            || self.raw_mode()
            || (key == ';' && self.takes_semicolon())
        {
            return false;
        }
        let Some(layout) = self.shuangpin.as_deref() else {
            return false;
        };
        let scope = self.composition.scope();
        if !can_lock_gather_prefix(scope, layout, &self.fuzzy, gather_key) {
            return false;
        }
        let Some(tail) = scope.get(scope.len().saturating_sub(4)..) else {
            return false;
        };
        let mut keys = tail.chars();
        let Some(pinyin) = keys
            .next()
            .zip(keys.next())
            .and_then(|(a, b)| layout.pair(a, b, &self.fuzzy))
        else {
            return false;
        };
        let pattern = [yima_dictionary::SyllablePattern::complete(&pinyin)];
        let expanded = self.fuzzy.expand(&pattern);
        let mut target = None;
        for hit in self.lookup_exact_all(&expanded.positions()) {
            if hit.text.chars().count() != 1
                || self
                    .blocked
                    .iter()
                    .any(|word| hit.text.contains(word.as_str()))
                || self.matching_code(hit.text, keys.as_str()).is_none()
            {
                continue;
            }
            if target.is_some_and(|previous| previous != hit.text) {
                return false;
            }
            target = Some(hit.text);
        }
        target.is_some()
    }

    /// 敲下 `key` 是不是要进引导键辅码态。六条边界：
    ///
    /// - 辅码开着且有可用码表（`[aux_code] enabled` 缺省关；没装表或表全被关掉都不触发，`;` 保持原生行为）；
    /// - 不在双拼直接辅码生效态（直接辅码下由第 3 码与聚拢键接管，`;` 恢复原生标点 / 微软 `ing`；全拼下自动回退可触发）；
    /// - 配的触发键，且当前不在辅码态（已经在里面时再敲是幂等的，不算触发）；
    /// - 这个键没被键盘方案吃掉：微软 / 搜狗双拼里能当韵母的 `;` 优先当韵母（`x;` = xing）；
    /// - 光标在拼音段末尾（光标停在中间时只按光标前那段算候选，不是完整的输入）；
    /// - 作用域能按当前方案解码或切分成音节（含简拼与未打完音节；英文直输段、表达式 / 问字模式都不触发）。
    pub fn aux_trigger(&self, key: char) -> bool {
        self.aux_enabled
            && !self.direct_aux_active()
            && !self.aux_codes.is_empty()
            && key == self.aux_code_key
            && self.aux_code.is_none()
            && !self.english_mode
            && !(key == ';' && self.takes_semicolon())
            && self.composition.cursor() >= self.composition.text().len()
            && self.aux_scope_ready()
    }

    /// 进辅码态：码段清空（候选先不过滤），preedit 多出触发键那一段。
    /// 触发键不进缓冲区，壳在 `;` 特判旁调这里。
    pub fn enter_aux(&mut self) {
        if self.aux_code.is_none() {
            self.cancel_rescoring();
            self.aux_code = Some(String::new());
        }
    }

    /// 码段当前内容；不在辅码态时是空串。
    pub fn aux_code(&self) -> &str {
        self.aux_code.as_deref().unwrap_or_default()
    }

    /// 是否在辅码态。码段为空也算：刚敲下触发键、候选还没开始筛，或删空码段停在辅码态（开关开着）。
    pub fn in_aux(&self) -> bool {
        self.aux_code.is_some()
    }

    /// 当前的触发键。
    pub fn aux_code_key(&self) -> char {
        self.aux_code_key
    }

    /// 设置自定义辅码有效键集（如 `"aeiuvo"`；空串表示不限制，允许码表全部字符）。
    pub fn set_aux_alphabet(&mut self, alphabet: &str) {
        let mut clean = String::new();
        for c in alphabet.trim().chars() {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_graphic() && !c.is_ascii_digit() && !clean.contains(c) {
                clean.push(c);
            }
        }
        if self.aux_alphabet != clean {
            self.aux_alphabet = clean;
            self.aux_code = None;
            self.cancel_rescoring();
            self.forget_span_cache();
        }
    }

    /// 当前已加载的辅码码表（或自定义键集）是否允许非字母扩展键 `c`（且不与触发键冲突）。
    pub fn aux_accepts_extra_key(&self, c: char) -> bool {
        if c == self.aux_code_key {
            return false;
        }
        if !self.aux_alphabet.is_empty() {
            return !c.is_ascii_alphabetic() && self.aux_alphabet.contains(c);
        }
        self.aux_codes.iter().any(|table| table.has_extra_key(c))
    }

    /// 3 键直接辅码或辅码态下，字符 `c` 是否被当前 `[aux_code] alphabet` 白名单接受（未配白名单时允许所有小写字母）。
    pub(in crate::engine) fn aux_accepts_key(&self, c: char) -> bool {
        if !self.aux_alphabet.is_empty() {
            c != self.aux_code_key && self.aux_alphabet.contains(c)
        } else {
            c.is_ascii_lowercase() || self.aux_accepts_extra_key(c)
        }
    }

    /// 码段追加一个辅码键（受 `[aux_code] alphabet` 白名单约束；未配置时允许 `a-z` 及码表扩展符号键）。
    pub fn push_aux_code(&mut self, c: char) -> bool {
        if !self.aux_alphabet.is_empty() {
            if c == self.aux_code_key || !self.aux_alphabet.contains(c) {
                return false;
            }
        } else if !c.is_ascii_lowercase() && !self.aux_accepts_extra_key(c) {
            return false;
        }
        let Some(code) = self.aux_code.as_mut() else {
            return false;
        };
        code.push(c);
        self.cancel_rescoring();
        true
    }

    /// Esc：清码段回拼音态，拼音与候选保持。
    pub fn clear_aux(&mut self) {
        self.phrase_aux = None;
        if self.aux_code.take().is_some() {
            self.cancel_rescoring();
        }
    }

    /// 正在筛的码段：辅码态且码段非空时才有。码段空（刚触发或删空停住）不过滤，候选不变。
    pub(super) fn aux_filter(&self) -> Option<&str> {
        self.aux_code.as_deref().filter(|code| !code.is_empty())
    }

    /// 单字查自身，词组查未确认候选的最后一个汉字。空格、标点与变体选择符不参与。
    /// 不使用旧码表中整词的派生码（那和末字不一定一致）。
    pub(super) fn matching_code<'a>(&'a self, word: &str, prefix: &str) -> Option<Cow<'a, str>> {
        let ch = word.chars().rev().find(|&c| crate::sentence::is_han(c))?;
        self.matching_character_code(ch, prefix)
    }

    pub(super) fn matching_character_code<'a>(
        &'a self,
        ch: char,
        prefix: &str,
    ) -> Option<Cow<'a, str>> {
        let mut encoded = [0; 4];
        let key = ch.encode_utf8(&mut encoded);
        self.aux_codes
            .iter()
            .find_map(|table| table.code_with_prefix(key, prefix))
    }

    /// preedit 里的辅码两段；不在辅码态（且未处于间隔符单字优先态）时为 `None`。
    pub(super) fn aux_segment(&self) -> Option<AuxSegment> {
        self.aux_code
            .as_ref()
            .map(|code| AuxSegment::new(self.aux_code_key, code.clone()))
            .or_else(|| {
                self.delimiter_single_first
                    .then(|| AuxSegment::new(self.aux_code_key, String::new()))
            })
    }

    /// 设置间隔符后单字优先策略。
    pub fn set_delimiter_single_char_first(&mut self, mode: DelimiterSingleCharMode) {
        self.delimiter_single_char_first = mode;
        if mode == DelimiterSingleCharMode::Off {
            self.delimiter_single_first = false;
        }
    }

    /// 进入间隔符（如 `;`）触发的临时单字优先态。
    pub fn enter_delimiter_single_first(&mut self) {
        if !self.composition.is_empty() {
            self.delimiter_single_first = true;
        }
    }

    /// 退出临时单字优先态。
    pub fn exit_delimiter_single_first(&mut self) {
        self.delimiter_single_first = false;
    }

    /// 当前是否处于临时单字优先态。
    pub fn in_delimiter_single_first(&self) -> bool {
        self.delimiter_single_first
    }

    /// 本次查询是否应把单字候选稳定前置。
    pub(crate) fn should_prioritize_single_chars(&self) -> bool {
        match self.delimiter_single_char_first {
            DelimiterSingleCharMode::Off => false,
            DelimiterSingleCharMode::AuxAndTrailing => {
                self.aux_code.is_some()
                    || self.delimiter_single_first
                    || self.composition.scope().ends_with('\'')
            }
            DelimiterSingleCharMode::Always => {
                self.aux_code.is_some()
                    || self.delimiter_single_first
                    || self.composition.scope().contains('\'')
            }
        }
    }

    /// 按当前激活辅码表查单个汉字的首条辅码（造词编码编组用）。
    pub(crate) fn lookup_char_aux(&self, ch: char) -> Option<String> {
        let mut buf = [0u8; 4];
        let s = ch.encode_utf8(&mut buf);
        self.aux_codes
            .iter()
            .find_map(|table| table.code_with_prefix(s, "").map(|c| c.into_owned()))
    }

    /// 作用域能不能按原样拆开：能解码（双拼 / 注音）或能切成音节就算，允许声母、前缀这类不完整的 ——
    /// 码段只加权、不筛候选（见 `query/phonetic.rs`），简拼进不去比进去更糟。
    /// 表达式、问字、英文直输段里拆开也没有「字」可言，一律不触发。
    fn aux_scope_ready(&self) -> bool {
        let scope = self.composition.scope();
        !scope.is_empty()
            && !self.expression_mode()
            && !self.question_mode()
            && !self.raw_mode()
            && (self.decode(scope).is_some() || self.segment(scope).is_ok())
    }
}
