//! 按键怎么作用到 Engine / 高亮上。分流规则与 macOS 壳的 `handle_text` / `handle_command` 对齐。

use yima_core::candidate::arrows::{Arrow, Focus};
use yima_core::{Backspace, CandidateKind, PairEdit, QUESTION_PREFIX, punctuation, zhuyin};
use yima_platform::protocol::{CaretEdit, KeyEvent, KeyModifiers};
use yima_platform::{CommitKey, CommitKeys, CommitRoute, NumpadDigit};

use super::{Effect, codes, with_prefix};
use crate::dispatch::Router;

impl Router {
    /// 功能键靠键码，其余靠字符。组句中修饰键 + 数字是快捷键；带 Ctrl / Alt / Win 而没配到快捷键的键归应用。
    /// 表达式模式里 Shift + 数字打的是 `^ * ( )`，不当快捷键。
    pub(crate) fn apply_key(&mut self, event: &KeyEvent) -> Effect {
        let highlight = self.highlight;
        let focus = self.focus;
        let effect = self.route_key(event);
        if !self.engine.in_aux()
            && (self.highlight != highlight || (focus != self.focus && self.focus == Focus::Pinyin))
        {
            self.engine.clear_phrase_aux_focus();
        }
        effect
    }

    fn route_key(&mut self, event: &KeyEvent) -> Effect {
        if let Some(effect) = self.apply_user_code_edit_key(event) {
            return effect;
        }
        if event.modifiers.vietnamese_mode {
            return self.apply_vietnamese(event);
        }
        if !self.vietnamese.is_empty() {
            let prefix = self.vietnamese.commit();
            self.composed = None;
            let effect = self.apply_key(event);
            return match event.character {
                Some(c) => with_prefix(Some(prefix), effect, c),
                None => Effect::Changed(Some(prefix)),
            };
        }
        if self
            .config
            .switch_scheme
            .is_some_and(|combo| combo.matches(event))
        {
            let label = self.cycle_scheme();
            let msg = yima_platform::scheme_switch_notice(label.as_deref());
            self.show_scheme_switch_toast(msg);
            return Effect::Changed(None);
        }
        if self
            .config
            .toggle_status_bar
            .is_some_and(|combo| combo.matches(event))
        {
            if event.repeat {
                return Effect::Navigated;
            }
            self.handle_status_event(crate::dispatch::StatusEvent::ToggleStatusBar);
            return Effect::Changed(None);
        }
        // 组句态左右 Shift 独立二三选（借鉴小小 `select=LSHIFT RSHIFT`）：VK_LSHIFT=0xA0 选第 2，VK_RSHIFT=0xA1 选第 3。
        // 仅在独立单击抬起（无 shift/ctrl/alt/win 按住、无字符且非自动重复）时触发，避免 KeyDown 抢走 Shift+Space 造词或 Shift+<key>。
        if self.composing()
            && !self.panel_open()
            && self.config.shift_quick_select
            && matches!(event.virtual_key, 0xA0 | 0xA1)
            && event.character.is_none()
            && !event.repeat
            && !event.modifiers.shift
            && !event.modifiers.has_command_key()
        {
            let slot = if event.virtual_key == 0xA0 { 2 } else { 3 };
            if let Some(index) = self.slot_index(slot) {
                return Effect::Changed(self.commit_index(index));
            }
        }
        if self
            .config
            .toggle_traditional
            .is_some_and(|combo| combo.matches(event))
        {
            self.toggle_traditional();
            return Effect::Changed(None);
        }
        if self
            .config
            .toggle_punctuation
            .is_some_and(|combo| combo.matches(event))
        {
            if event.repeat {
                return Effect::Navigated;
            }
            self.handle_status_event(crate::dispatch::StatusEvent::TogglePunctuation);
            return Effect::Changed(None);
        }
        if let Some(effect) = self.apply_panel_key(event) {
            return effect;
        }
        if self.composing()
            && self
                .config
                .single_chars
                .is_some_and(|combo| combo.matches(event))
        {
            let locked = self.engine.toggle_single_char_lock();
            self.notice = Some(if locked {
                "已切换：纯单".to_owned()
            } else {
                "已切换：字词模式".to_owned()
            });
            return Effect::Changed(None);
        }
        if self.composing()
            && self
                .config
                .charset_filter
                .is_some_and(|combo| combo.matches(event))
        {
            let filtered = self.engine.toggle_charset_filter();
            self.notice = Some(if filtered {
                "字集过滤：小字集（常用字）".to_owned()
            } else {
                "字集过滤：大字集（全字集）".to_owned()
            });
            return Effect::Changed(None);
        }
        if self.composing()
            && self
                .config
                .super_tips
                .toggle_shortcut
                .is_some_and(|combo| combo.matches(event))
        {
            let on = self.engine.toggle_tips();
            self.notice = Some(if on {
                "超级 Tips：已开启".to_owned()
            } else {
                "超级 Tips：已关闭".to_owned()
            });
            return Effect::Changed(None);
        }
        if self
            .config
            .toggle_ding_mode
            .is_some_and(|combo| combo.matches(event))
            && self.engine.supports_ding_toggle()
            && !self.is_private()
            && !event.modifiers.english_mode
            && !self.engine.english_mode()
        {
            if event.repeat {
                return Effect::Navigated;
            }
            if self.composing() {
                self.notice = Some("请先结束组字，再切换顶功".to_owned());
                return Effect::Navigated;
            }
            if let Some((_mode_key, tip)) = self.engine.toggle_ding_42_fixed3() {
                self.notice = Some(tip.to_owned());
                return Effect::Changed(None);
            }
        }
        if self.composing()
            && self
                .config
                .commit_make_word
                .is_some_and(|combo| combo.matches(event))
        {
            if event.repeat {
                return Effect::Navigated;
            }
            if event.modifiers.english_mode || event.modifiers.caps {
                self.word_feedback(word_error_notice(
                    yima_core::ExplicitWordError::UnsupportedInput,
                ));
                return Effect::Navigated;
            }
            let candidate = self.layout_candidate(self.highlight);
            return match self.engine.try_commit_explicit_word(candidate.as_ref()) {
                Ok((committed, made)) => {
                    self.word_receipt(&made);
                    Effect::Changed(Some(committed))
                }
                Err(reason) => {
                    self.word_feedback(word_error_notice(reason));
                    Effect::Navigated
                }
            };
        }
        if self.composing()
            && self
                .config
                .next_word
                .is_some_and(|combo| combo.matches(event))
        {
            // 跳不动（首选不是整句）也吃掉：组句中粘贴会粘到拼音后面
            let Some(lead) = self.layout_candidate(0) else {
                return Effect::Navigated;
            };
            return match self.engine.hold_next_word(&lead) {
                Some(text) => Effect::Changed((!text.is_empty()).then_some(text)),
                None => Effect::Navigated,
            };
        }
        // 以词定字（内置键对，与翻页键选项一致）：前键取首字，后键取尾字。
        if self.composing()
            && event.modifiers.chord() == KeyModifiers::default()
            && let Some((first, last)) = self.config.pick_char_pair
            && let Some(ch) = event.character
            && (ch == first || ch == last)
        {
            let Some(candidate) = self.layout_candidate(self.highlight) else {
                return Effect::Navigated;
            };
            let index = if ch == last {
                candidate.text.chars().count().saturating_sub(1)
            } else {
                0
            };
            let Some(single) = self.engine.pick_char(&candidate, index) else {
                return Effect::Changed(None);
            };
            return Effect::Changed(Some(self.engine.commit(&single)));
        }
        // 以词定字：组句中按快捷键取高亮候选的第一个字，带 Shift 取最后一个字。
        // 这一下把整段拼音吃掉（取字用的是这个词的读音），所以不必再问剩下的拼音怎么处理。
        if self.composing()
            && self.config.pick_char.is_some_and(|combo| {
                let plain: KeyModifiers = combo.modifiers.into();
                let shifted = KeyModifiers {
                    shift: true,
                    ..plain
                };
                event.virtual_key == combo.virtual_key()
                    && (event.modifiers.chord() == plain || event.modifiers.chord() == shifted)
            })
        {
            let Some(candidate) = self.layout_candidate(self.highlight) else {
                return Effect::Navigated;
            };
            let index = if event.modifiers.shift {
                candidate.text.chars().count().saturating_sub(1)
            } else {
                0
            };
            // 取不出字（云端词、字数与音节数对不上）就吃掉这一下，别把组合键漏给应用
            let Some(single) = self.engine.pick_char(&candidate, index) else {
                return Effect::Changed(None);
            };
            return Effect::Changed(Some(self.engine.commit(&single)));
        }
        // 手动排序（Super Sequence）：按配置 `[shortcut] sequence_*` 匹配（缺省 Ctrl+J/K/L/P）。
        if self.composing() {
            let matched = [
                (
                    self.config.sequence_forward,
                    yima_core::SequenceAction::MoveForward,
                    "已前移",
                ),
                (
                    self.config.sequence_backward,
                    yima_core::SequenceAction::MoveBackward,
                    "已后移",
                ),
                (
                    self.config.sequence_reset,
                    yima_core::SequenceAction::Reset,
                    "已恢复默认排序",
                ),
                (
                    self.config.sequence_pin,
                    yima_core::SequenceAction::PinTop,
                    "已置顶",
                ),
            ]
            .into_iter()
            .find_map(|(combo, act, verb)| combo.filter(|c| c.matches(event)).map(|_| (act, verb)));
            if let Some((seq_action, verb)) = matched {
                if let Some(candidate) = self.layout_candidate(self.highlight) {
                    let word = candidate.text.clone();
                    if self.engine.adjust_sequence(&candidate, seq_action) {
                        self.notice = Some(format!("「{word}」{verb}"));
                        self.recompose();
                        if let Some(crate::dispatch::composed::Composed::Candidates {
                            layout, ..
                        }) = self.composed.as_ref()
                            && let Some(pos) = layout.local().iter().position(|it| it.text == word)
                        {
                            self.highlight = pos;
                            self.navigated = true;
                        }
                        return Effect::Changed(None);
                    }
                }
                return Effect::Navigated;
            }
        }
        if let Some(effect) = self.apply_commit_key(event) {
            return effect;
        }
        if self.composing()
            && self.config.cloud_enabled
            && self.engine.prediction_enabled()
            && self.config.predict.matches(event)
        {
            if self.request_manual_prediction() {
                // 显式要求刷新时回到第一页，让新的 AI 首选可以置顶。
                self.highlight = 0;
                self.navigated = false;
            }
            return Effect::Navigated;
        }
        if self.composing()
            && !self.engine.expression_mode()
            && let Some(digit) = codes::digit_key(event.virtual_key)
            && let Some(effect) = self.apply_digit_shortcut(digit, event.modifiers.chord())
        {
            return effect;
        }
        // 组句中按住 Ctrl 敲辅码触发键，与直接敲它同义：有些键盘布局里 `;` 只有带着 Ctrl 才送得到，
        // 也有人本来就习惯按住。判定用 `KeyModifiers` 与别的快捷键一致，引擎那边仍只有
        // 「一个字符进辅码态」这一个入口（`enter_aux`），不再为 Ctrl 另开一条路。
        if self.composing()
            && let Some(c) = event.character
            && c == self.config.aux_code_key
            && ctrl_without_alt_win(event.modifiers)
            && (self.engine.in_aux() || self.engine.aux_trigger(c))
        {
            // 已经在辅码态时与直接敲触发键一样幂等：什么都不做，也不交给应用
            return self.enter_highlighted_aux();
        }
        // 组句中纯 Ctrl + ← / → / Backspace：按音节移光标或删前一个音节（对齐 macOS 的 ⌥← / ⌥→ / ⌥⌫）。
        if self.composing() && ctrl_only(event.modifiers) {
            match event.virtual_key {
                codes::BACK => {
                    return if self.engine.delete_syllable_backward() {
                        Effect::Changed(None)
                    } else {
                        Effect::Navigated
                    };
                }
                codes::LEFT => {
                    return if self.engine.move_cursor_syllable_left() {
                        Effect::Changed(None)
                    } else {
                        Effect::Navigated
                    };
                }
                codes::RIGHT => {
                    return if self.engine.move_cursor_syllable_right() {
                        Effect::Changed(None)
                    } else {
                        Effect::Navigated
                    };
                }
                _ => {}
            }
        }
        // 组句中按音节首字母跳光标（`[shortcut] syllable_jump`，缺省开）：排在上方显式快捷键之后；
        // 没匹配到对应音节时放行给应用。
        if self.composing()
            && self.config.syllable_jump
            && ctrl_only(event.modifiers)
            && (0x41..=0x5A).contains(&event.virtual_key)
        {
            let letter = (b'a' + (event.virtual_key - 0x41) as u8) as char;
            return if self.engine.move_cursor_to_syllable(letter) {
                Effect::Changed(None)
            } else {
                Effect::Passthrough
            };
        }
        // 大千注音下按纯 Ctrl + `, . ; / ' -` 直接输入标点（原键位被注音韵母占用，#397）。
        if self.engine.is_zhuyin_mode()
            && !event.modifiers.caps
            && !event.modifiers.english_mode
            && ctrl_only(event.modifiers)
            && let Some(key) = zhuyin_ctrl_punct_key(event)
            && let Some(mark) = zhuyin::punctuation_for(key, self.full_width_for(false))
        {
            let prefix = if self.composing() {
                self.commit_highlighted() + &self.engine.take_held()
            } else {
                String::new()
            };
            self.engine
                .note_passthrough(mark.chars().next().unwrap_or(key));
            return Effect::Changed(Some(format!("{prefix}{mark}")));
        }
        if event.modifiers.has_command_key() {
            return Effect::Passthrough;
        }
        if let Some(effect) = self.apply_phrase_aux_arrow(event) {
            return effect;
        }
        let pending_wm = self.pending_word_making.take();
        let Some(c) = event.character.filter(|c| !c.is_control()) else {
            if let Some(first) = pending_wm {
                if matches!(event.virtual_key, codes::ESCAPE | codes::BACK) {
                    return Effect::Navigated;
                }
                let flushed = match self.apply_punctuation(first, event) {
                    Effect::Changed(commit) => commit,
                    Effect::Navigated | Effect::Passthrough => Some(first.to_string()),
                };
                return match flushed {
                    Some(text) => with_prefix(Some(text), self.apply_function_key(event), first),
                    None => self.apply_function_key(event),
                };
            }
            return self.apply_function_key(event);
        };
        if let Some(first) = pending_wm {
            if !event.modifiers.caps
                && !event.modifiers.english_mode
                && !codes::is_keypad(event.virtual_key)
                && self.matches_word_making_pair(first, c)
            {
                return self.toggle_word_making(c, event);
            }
            let flushed = match self.apply_punctuation(first, event) {
                Effect::Changed(commit) => commit,
                Effect::Navigated | Effect::Passthrough => Some(first.to_string()),
            };
            return with_prefix(flushed, self.apply_key(event), c);
        }
        // Caps 亮着无论中英模式都直接出大写英文；英文候选只在持久英文模式、Caps 灭、应用允许时给。
        let caps = event.modifiers.caps;
        let english = caps || event.modifiers.english_mode;
        if english {
            self.engine.cancel_making_word();
        }
        let english_candidates = event.modifiers.english_mode
            && !caps
            && self.config.english_candidates_in(self.focused_app());
        // 缓冲区为空时敲 `?` 先进问字模式（配置 `[shortcut] question_mark`，缺省关），中英文模式都行：
        // 后面跟字母就是在问字，跟别的键就还原成问号。
        if !self.composing() && c == QUESTION_PREFIX && self.engine.takes_question_mark() {
            self.engine.set_english_mode(false);
            self.engine.push(c);
            return Effect::Changed(None);
        }
        // 双拼下 Shift+V / Shift+U 进表达式 / 问字模式（全拼下的 v / u 被音节占了）。
        if !self.composing() && !english && self.engine.takes_mode_letter(c) {
            self.engine.set_english_mode(false);
            self.engine.push(c);
            return Effect::Changed(None);
        }
        let question = self.composing() && self.engine.question_mode();
        // 英文模式下问字：Caps 让字母以大写送来，按小写收进问题。
        let c = if question && english && c.is_ascii_uppercase() {
            c.to_ascii_lowercase()
        } else {
            c
        };
        // 只有一个 `?` 时敲了字母以外的键：还原成问号上屏；空格只是「把这个 ? 上屏」，其他键按没在组句重新分派。
        if question && !c.is_ascii_lowercase() && self.engine.bare_question() {
            let mark = self.restore_bare_question(english);
            if c == ' ' {
                return Effect::Changed(Some(mark));
            }
            return with_prefix(Some(mark), self.apply_key(event), c);
        }
        // 缓冲区仅含刚敲下的符号反查前缀（如单个 `` ` ``）：
        // 1) 紧跟第二击满足双符号造词（`` `` ``）→ 切换引导造词；
        // 2) 可延展或引导反查正文（字母等）→ 留着下方继续处理；
        // 3) 空格或其他符号 → 还原标点上屏并继续分派。
        if self.composing()
            && let Some(bare) = self.engine.bare_reverse_symbol().map(str::to_owned)
        {
            if !english
                && !codes::is_keypad(event.virtual_key)
                && self.matches_word_making_str(&bare, c)
            {
                let cancelling = self.engine.is_making_word();
                self.engine.clear();
                return if cancelling {
                    self.word_feedback("已取消引导造词");
                    Effect::Navigated
                } else {
                    self.toggle_word_making(c, event)
                };
            }
            if !(!english
                && !codes::is_keypad(event.virtual_key)
                && self.engine.accepts_reverse_char(c))
            {
                let mark = self.restore_bare_reverse_symbol(english);
                if c == ' ' {
                    return Effect::Changed(Some(mark));
                }
                return with_prefix(Some(mark), self.apply_key(event), c);
            }
        }
        // 英文组词中候选被关掉（Caps 亮 / 切应用）：敲过的字母先原样上屏。
        let flushed = (self.composing()
            && !self.engine.in_rime_choices()
            && !english_candidates
            && self.engine.english_mode())
        .then(|| self.engine.take_raw());
        self.engine
            .set_english_mode(english_candidates && !question);
        let effect = if english && !question {
            self.apply_english(c, english_candidates, event)
        } else {
            self.apply_chinese(c, event)
        };
        with_prefix(flushed, effect, c)
    }

    /// 组句中换过的上屏键（`[shortcut] commit_candidate` / `commit_raw`，怎么分见 `CommitKeys::route`）；
    /// 注音下缺省键仍走既有的空格一声 / 回车选词规则，自定义换键时放行生效（#1264），但缺声调时空格仍优先补一声。
    fn apply_commit_key(&mut self, event: &KeyEvent) -> Option<Effect> {
        if !self.composing() {
            return None;
        }
        if self.engine.is_zhuyin_mode() {
            if self.engine.zhuyin_needs_tone() && CommitKey::SPACE.matches(event) {
                return None;
            }
            if self.config.commit_keys == CommitKeys::default() {
                return None;
            }
        }
        let route = self.config.commit_keys.route(event);
        if route == CommitRoute::Keep {
            return None;
        }
        // 只有一个 `?` 或仅反查前缀标点：上屏键就是把字符原样（按全半角设置）上屏，与空格、回车一样
        if route != CommitRoute::Unbound {
            let english = event.modifiers.caps || event.modifiers.english_mode;
            if self.engine.bare_question() {
                return Some(Effect::Changed(Some(self.restore_bare_question(english))));
            }
            if self.engine.bare_reverse_symbol().is_some() {
                return Some(Effect::Changed(Some(self.restore_bare_reverse_symbol(english))));
            }
        }
        Some(match route {
            CommitRoute::Candidate => Effect::Changed(Some(self.commit_highlighted())),
            CommitRoute::Raw => Effect::Changed(Some(self.engine.take_raw())),
            CommitRoute::Unbound | CommitRoute::Keep => Effect::Navigated,
        })
    }

    /// 缓冲区仅含刚敲下的反查起始标点（如单敲 `` ` ``）：清空并还原为中文/英文对应标点。
    fn restore_bare_reverse_symbol(&mut self, english: bool) -> String {
        let raw = self.engine.restore_bare_reverse_symbol(english);
        raw.unwrap_or_else(|| "`".to_owned())
    }

    fn matches_word_making_pair(&self, first: char, second: char) -> bool {
        self.config
            .word_making_prefix
            .as_deref()
            .is_some_and(|pfx| {
                let mut chars = pfx.chars();
                matches!(
                    (chars.next(), chars.next(), chars.next()),
                    (Some(a), Some(b), None) if a == first && b == second
                )
            })
    }

    fn matches_word_making_str(&self, prefix: &str, next: char) -> bool {
        let mut chars = prefix.chars();
        match (chars.next(), chars.next()) {
            (Some(first), None) => self.matches_word_making_pair(first, next),
            _ => false,
        }
    }

    fn is_single_word_making_key(&self, c: char) -> bool {
        self.config
            .word_making_prefix
            .as_deref()
            .is_some_and(|pfx| {
                let mut chars = pfx.chars();
                chars.next() == Some(c) && chars.next().is_none()
            })
    }

    fn is_two_char_word_making_start(&self, c: char) -> bool {
        self.config
            .word_making_prefix
            .as_deref()
            .is_some_and(|pfx| {
                let mut chars = pfx.chars();
                matches!((chars.next(), chars.next(), chars.next()), (Some(a), Some(_), None) if a == c)
            })
    }

    /// 缓冲区里只有一个 `?`：清掉，还原成问号（按当前模式的全角设置转）。
    fn restore_bare_question(&mut self, english: bool) -> String {
        self.engine.clear();
        if self.full_width_for(english)
            && let Some(mark) = self.engine.punctuate(QUESTION_PREFIX)
        {
            return mark.to_owned();
        }
        self.engine.note_passthrough(QUESTION_PREFIX);
        QUESTION_PREFIX.to_string()
    }

    /// 退格 / Esc / 回车 / Tab / 方向键；没在组句时都交还应用。
    fn apply_function_key(&mut self, event: &KeyEvent) -> Effect {
        // 退格先问 Core：组句刚被删空之后那一记重复要吞在输入法里（issue #932），
        // 别让它接着删掉应用里已经上屏的字；Core 说 `Released` 才真的交给应用。
        if event.virtual_key == codes::BACK {
            return match self.engine.backspace(event.repeat) {
                Backspace::Released => {
                    // 删的是应用里刚上屏的字：自动空格据此知道光标前还是不是那个字
                    self.engine.note_backspace();
                    if !event.repeat
                        && let Some((opener, closer)) = self.engine.pair_backspace()
                    {
                        self.pending_caret = Some(CaretEdit::DeletePair { opener, closer });
                    }
                    Effect::Passthrough
                }
                Backspace::Deleted | Backspace::Held => Effect::Changed(None),
            };
        }
        if !self.composing() {
            if event.virtual_key == codes::RETURN {
                // 回车交给应用：文本流里是一个段落边界（macOS 壳同样记）
                self.engine.note_passthrough('\n');
            }
            return Effect::Passthrough;
        }
        // 只有一个 `?` 时按了回车：回车就是「把这个 ? 上屏」，吞掉，否则聊天框会连消息一起发出去；
        // 退格 / Esc 照常删掉它。其他功能键 macOS 壳还原后交给应用，Windows 放行同步、上屏异步，
        // 先动光标再插问号会插错位置，所以还原后一并吞掉。
        if self.engine.bare_question() && !matches!(event.virtual_key, codes::BACK | codes::ESCAPE)
        {
            let english = event.modifiers.caps || event.modifiers.english_mode;
            return Effect::Changed(Some(self.restore_bare_question(english)));
        }
        match event.virtual_key {
            codes::ESCAPE => {
                if self.engine.phrase_aux_focus().is_some() {
                    let had_aux = self.engine.in_aux();
                    self.engine.clear_phrase_aux_focus();
                    return if had_aux {
                        Effect::Changed(None)
                    } else {
                        Effect::Navigated
                    };
                }
                // 横排矩阵展开着时第一下 Esc 只收回单行（高亮留在原处）
                if self.collapse_grid() {
                    return Effect::Navigated;
                }
                // 辅码态里 Esc 只清码段、拼音留着（与 Core 的 clear_aux 语义一致）
                if self.engine.in_aux() {
                    self.engine.clear_aux();
                } else if self.engine.in_delimiter_single_first() {
                    self.engine.exit_delimiter_single_first();
                } else {
                    self.engine.clear();
                }
                Effect::Changed(None)
            }
            codes::RETURN => {
                if self.engine.is_zhuyin_mode() {
                    if event.modifiers.shift {
                        Effect::Changed(Some(self.engine.take_raw()))
                    } else {
                        Effect::Changed(Some(self.commit_highlighted()))
                    }
                } else {
                    Effect::Changed(Some(self.engine.take_raw()))
                }
            }
            codes::TAB if event.modifiers.shift => {
                self.page(-1);
                Effect::Navigated
            }
            codes::TAB if self.engine.english_mode() => {
                Effect::Changed(Some(self.commit_highlighted()))
            }
            // 中文模式 Tab：有整句补全就接受，否则下一页。
            codes::TAB => match self.sentence.take() {
                Some(sentence) => Effect::Changed(Some(self.engine.accept_prediction(&sentence))),
                None => {
                    self.page(1);
                    Effect::Navigated
                }
            },
            codes::DOWN if self.config.two_area_arrows() => self.two_area_key(Arrow::Down),
            // 竖排在光标上方倒着排时（1 号在最底）：↓ 没处可去时拿来开符号面板，↑ 改为往序号大的方向走
            codes::DOWN if self.candidates_reversed() && self.open_panel_from_key() => {
                Effect::Navigated
            }
            codes::DOWN => {
                // 横排矩阵开着：↓ 展开成矩阵 / 往下换行；否则按 highlight_keys 移高亮
                if self.grid_keys() {
                    self.move_rows(1);
                    Effect::Navigated
                } else {
                    self.vertical_key(if self.candidates_reversed() { -1 } else { 1 })
                }
            }
            // 高亮还在第一个、没动过时 ↑ 没处可去，拿来开符号面板（矩阵开着时也一样，`↓` 照旧展开矩阵）
            // 方向键分两区时候选里的 ↑ 是回拼音行，要在拼音行里再按一次才开面板；
            // 竖排倒着排时 1 号在最底，↑ 要往上选第 2 项，不开面板。
            codes::UP
                if !self.candidates_reversed()
                    && (!self.config.two_area_arrows() || self.focus == Focus::Pinyin)
                    && self.open_panel_from_key() =>
            {
                Effect::Navigated
            }
            codes::UP if self.config.two_area_arrows() => self.two_area_key(Arrow::Up),
            codes::UP => {
                if self.grid_keys() {
                    // ↑ 顶在第一排再往上：回到第一个候选（不是毫无动作）
                    if !self.move_rows(-1) {
                        self.jump_to_first();
                    }
                    Effect::Navigated
                } else {
                    self.vertical_key(if self.candidates_reversed() { 1 } else { -1 })
                }
            }
            codes::NEXT => {
                self.page(1);
                Effect::Navigated
            }
            codes::PRIOR => {
                self.page(-1);
                Effect::Navigated
            }
            codes::LEFT if self.config.two_area_arrows() => self.two_area_key(Arrow::Left),
            codes::RIGHT if self.config.two_area_arrows() => self.two_area_key(Arrow::Right),
            codes::LEFT => self.horizontal_key(-1),
            codes::RIGHT => self.horizontal_key(1),
            codes::HOME => {
                self.engine.move_cursor_home();
                Effect::Changed(None)
            }
            codes::END => {
                self.engine.move_cursor_end();
                Effect::Changed(None)
            }
            _ => Effect::Passthrough,
        }
    }

    /// 中文模式：字母进拼音。缺省 Shift 大写是临时打英文——组句中先把拼音原样上屏、字母交给应用；
    /// 配 `[general] shift_letter = "compose"` 时大写也收进缓冲区（Core 按小写匹配、原样上屏时还原大小写）。
    /// 没在组句时的其他字符走全角标点；组句中会转全角的标点先上屏高亮候选再补标点，其余符号仍进英文直输段（见 apply_printable）。
    fn apply_chinese(&mut self, c: char, event: &KeyEvent) -> Effect {
        if let Some(effect) = self.select_rime_choice(c, event) {
            return effect;
        }
        // 注音模式下小键盘数字与运算符直接出数字 / 半角符号，不被大千键位吞掉（#397）。
        if self.engine.is_zhuyin_mode() && codes::is_keypad(event.virtual_key) {
            if !self.composing() {
                return self.apply_punctuation(c, event);
            }
            let committed = self.commit_highlighted() + &self.engine.take_held();
            let effect = self.apply_punctuation(c, event);
            return with_prefix(Some(committed), effect, c);
        }
        // 辅码态下若当前辅码码表声明了非字母扩展键（如 `` ` ``、`/`、`\`），直接进辅码段
        if self.engine.in_aux()
            && !codes::is_keypad(event.virtual_key)
            && self.engine.aux_accepts_extra_key(c)
            && self.engine.push_aux_code(c)
        {
            return Effect::Changed(None);
        }
        // 多路反查态（`` ` `` / `` `b `` / `` `x `` / `` `y ``）：直接收进反查缓冲，不被形码/顶功劫持
        if self.engine.in_custom_reverse()
            && self.engine.accepts_reverse_char(c)
            && !codes::is_keypad(event.virtual_key)
        {
            self.engine.push(c);
            return Effect::Changed(None);
        }
        // 已进入引导符号表 / 分号符号引导态时，字母与符号键直接留在符号检索内，不被形码/顶功劫持；
        // `/` 引导下如 `/1`、`/10` 在符号表中存在时，数字键同样收进缓冲区（未用方向键切到选词态前）。
        if (self.engine.in_symbol_guide() || self.engine.in_semicolon_phrase())
            && c.is_ascii_graphic()
            && (!c.is_ascii_digit()
                || (!self.navigated
                    && self.engine.in_symbol_guide()
                    && self.engine.symbol_guide_accepts_next_char(c)))
            && self.page_step(event).is_none()
            && !codes::is_keypad(event.virtual_key)
        {
            if self.engine.in_semicolon_phrase() && c == ';' {
                self.engine.push(';');
                if let Some(text) = self.engine.semicolon_exact_unique() {
                    self.engine.clear();
                    return Effect::Changed(Some(text));
                }
                return Effect::Changed(None);
            }
            self.engine.push(c);
            return Effect::Changed(None);
        }
        // 形码方案声明了超过 26 键的非字母编码符号（如 `` ` ``、`;`、`/`、`\`），优先按编码键进缓冲区
        let is_code_extra_key =
            !codes::is_keypad(event.virtual_key) && self.engine.code_accepts_extra_key(c);
        // 注音模式下主键盘数字与 `- ; , . /` 就是键盘上的音节键，跟着进缓冲区；
        // 方向键切到候选选词态（`navigated`）后，数字键让给下游选候选。
        let is_zhuyin_key = self.engine.is_zhuyin_mode()
            && ((c.is_ascii_digit() && (!self.composing() || !self.navigated))
                || matches!(c, '-' | ';' | ',' | '.' | '/'));
        if c.is_ascii_lowercase()
            || is_code_extra_key
            || is_zhuyin_key
            || (c.is_ascii_uppercase() && self.config.shift_letter_compose)
        {
            // 辅码态：字母进码段（逐键加权），不进拼音缓冲区
            if c.is_ascii_lowercase() && self.engine.push_aux_code(c) {
                return Effect::Changed(None);
            }
            // 大写（shift_letter_compose）落在辅码态：先清码段回拼音态（与 Esc 同语义）再收进缓冲区；
            // 码段不清会挂在已变化的缓冲区上继续筛
            if c.is_ascii_uppercase() && self.engine.in_aux() {
                self.engine.clear_aux();
            }
            if self.engine.standard_yima_passes_key(c) {
                return Effect::Passthrough;
            }
            return Effect::Changed(self.push_letter(c));
        }
        if c.is_ascii_uppercase() {
            if !self.composing()
                && self.engine.letter_guide_runv_enabled()
                && matches!(c, 'R' | 'U' | 'N' | 'V')
            {
                self.engine.push(c);
                return Effect::Changed(None);
            }
            let raw = self.composing().then(|| self.engine.take_raw());
            let effect = self.pass_through(c);
            return with_prefix(raw, effect, c);
        }
        if !self.composing() {
            if c == ';'
                && !codes::is_keypad(event.virtual_key)
                && self.engine.has_semicolon_phrases()
                && !self.engine.code_accepts_extra_key(';')
            {
                self.engine.push(';');
                return Effect::Changed(None);
            }
            if !codes::is_keypad(event.virtual_key)
                && self.engine.symbol_guide_key() == Some(c)
                && self.engine.has_symbol_guide()
            {
                self.engine.push(c);
                return Effect::Changed(None);
            }
            if !codes::is_keypad(event.virtual_key)
                && self.engine.reverse_accepts_start(c)
                && !self.engine.code_accepts_extra_key(c)
            {
                self.engine.push(c);
                return Effect::Changed(None);
            }
            if self.is_two_char_word_making_start(c) && !codes::is_keypad(event.virtual_key) {
                self.pending_word_making = Some(c);
                return Effect::Navigated;
            }
            if self.is_single_word_making_key(c) && !codes::is_keypad(event.virtual_key) {
                return self.toggle_word_making(c, event);
            }
            return self.apply_punctuation(c, event);
        }
        if self.engine.in_semicolon_phrase() && c == ';' && !codes::is_keypad(event.virtual_key) {
            self.engine.push(';');
            if let Some(text) = self.engine.semicolon_exact_unique() {
                self.engine.clear();
                return Effect::Changed(Some(text));
            }
            return Effect::Changed(None);
        }
        if self.engine.in_symbol_guide()
            && c.is_ascii_graphic()
            && (!c.is_ascii_digit()
                || (!self.navigated && self.engine.symbol_guide_accepts_next_char(c)))
            && self.page_step(event).is_none()
            && !codes::is_keypad(event.virtual_key)
        {
            self.engine.push(c);
            return Effect::Changed(None);
        }
        if self.is_two_char_word_making_start(c)
            && !codes::is_keypad(event.virtual_key)
            && !self.engine.code_accepts_extra_key(c)
        {
            self.pending_word_making = Some(c);
            return Effect::Navigated;
        }
        if self.is_single_word_making_key(c) && !codes::is_keypad(event.virtual_key) {
            return self.toggle_word_making(c, event);
        }
        self.apply_printable(c, event)
    }

    fn toggle_word_making(&mut self, c: char, event: &KeyEvent) -> Effect {
        if event.repeat {
            return if self.engine.is_making_word() || self.composing() || self.word_notice.is_some()
            {
                Effect::Navigated
            } else {
                self.apply_punctuation(c, event)
            };
        }
        if self.engine.is_making_word() {
            self.engine.cancel_making_word();
            self.word_feedback("已取消引导造词");
            return Effect::Navigated;
        }
        match self.engine.try_start_making_word() {
            Ok(()) => {
                self.word_feedback("引导造词：选完整段即收录，再按引导键取消");
                Effect::Navigated
            }
            Err(reason) if self.composing() => {
                self.word_feedback(word_error_notice(reason));
                Effect::Navigated
            }
            Err(_) => self.apply_punctuation(c, event),
        }
    }

    /// 字母进缓冲区，带上形码的规则：满码再敲字母先把高亮候选顶上屏，满码空码再敲字母清空错码重起（#1001），
    /// 敲满唯一的全码直接上屏。返回这一键上屏的文本（两条都触发时是两段连起来）。
    fn push_letter(&mut self, c: char) -> Option<String> {
        if let Some(commit) = self.engine.commit_protected_ding_42(c, self.navigated) {
            return (!commit.is_empty()).then_some(commit);
        }
        if let Some(commit) = self.engine.try_no_pattern_top(c) {
            self.engine.push(c);
            let committed: String = std::iter::once(commit)
                .chain(self.engine.commit_unique_code())
                .collect();
            return (!committed.is_empty()).then_some(committed);
        }
        let can_top = self.engine.code_tops(c)
            && (!self.engine.requires_exact_ding_top()
                || self
                    .layout_candidate(self.highlight)
                    .is_some_and(|candidate| self.engine.code_accepts_highlighted_top(&candidate)));
        let topped = can_top.then(|| self.commit_highlighted());
        if topped.is_none() && self.engine.code_blocks_empty(c) {
            self.notice = Some("当前编码无候选，已拦截空码输入".to_owned());
            return None;
        }
        if topped.is_none() && self.engine.code_clears_empty(c) {
            self.engine.clear();
        }

        let selected = self
            .navigated
            .then(|| self.layout_candidate(self.highlight))
            .flatten();
        self.engine
            .protect_ding_42_selection(c, self.navigated, selected.as_ref());
        self.engine.push(c);
        let committed: String = topped
            .into_iter()
            .chain(self.engine.commit_unique_code())
            .collect();
        (!committed.is_empty()).then_some(committed)
    }

    fn select_rime_choice(&mut self, c: char, event: &KeyEvent) -> Option<Effect> {
        if !self.engine.in_rime_choices() {
            return None;
        }
        if c == ' ' {
            return Some(Effect::Changed(Some(self.commit_highlighted())));
        }
        if let Some(index) = codes::digit(event).and_then(|digit| self.slot_index(digit)) {
            return Some(Effect::Changed(self.commit_index(index)));
        }
        if let Some(step) = self.page_step(event) {
            self.page(step);
            return Some(Effect::Navigated);
        }
        // 没选候选而开始打其他内容时，关闭列表，不自动上屏第一项。
        self.engine.clear();
        self.composed = None;
        None
    }

    /// 当前模式开着全角就让 Core 转（数字后的 `.` 与小键盘的键保持半角）；转不了的原样交给应用并告知 Core。
    fn apply_punctuation(&mut self, c: char, event: &KeyEvent) -> Effect {
        let english = event.modifiers.caps || event.modifiers.english_mode;
        if !codes::is_keypad(event.virtual_key)
            && self
                .engine
                .begin_rime_choices(c, self.full_width_for(english), english)
        {
            return Effect::Changed(None);
        }
        if !codes::is_keypad(event.virtual_key)
            && let Some(edit) =
                self.engine
                    .rime_punctuation(c, self.full_width_for(english), english, true)
        {
            return Effect::Changed(Some(self.apply_pair_edit(edit)));
        }
        // 数字与字母的自动空格要在 punctuate 之前判：它转不了时清掉上屏记录，之后就不知道上文了
        let lead = c.is_ascii_alphanumeric() && self.engine.auto_space_before(&c.to_string());
        if !codes::is_keypad(event.virtual_key)
            && self.full_width_for(english)
            && let Some(text) = self.engine.punctuate(c)
        {
            let text = text.to_owned();
            return Effect::Changed(Some(self.pair(text, english)));
        }
        // 没转全角的原字符（英文模式、关了全角）：半角括号与双引号也成对
        if !codes::is_keypad(event.virtual_key) && !lead {
            let text = self.pair(c.to_string(), english);
            if self.pending_caret.is_some() {
                return Effect::Changed(Some(text));
            }
        }
        self.engine.note_passthrough(c);
        if lead {
            Effect::Changed(Some(format!(" {c}")))
        } else {
            Effect::Passthrough
        }
    }

    /// 成对符号（#928）：符号 `text` 要补右半边或要跳过补上的那个时，记下要 DLL 做的光标编辑，返回要上屏的文本。
    fn pair(&mut self, text: String, english: bool) -> String {
        match self.engine.pair_punctuation(&text, english) {
            Some(edit) => self.apply_pair_edit(edit),
            None => text,
        }
    }

    pub(in crate::dispatch) fn apply_pair_edit(&mut self, edit: PairEdit) -> String {
        match edit {
            PairEdit::Insert { text, back } => {
                if back > 0 {
                    self.pending_caret = Some(CaretEdit::Back(back as u32));
                }
                text
            }
            PairEdit::Skip { closer } => {
                self.pending_caret = Some(CaretEdit::Skip(closer));
                closer.to_string()
            }
        }
    }

    /// 字符原样交给应用；开了自动空格且与上文是中西文交界时改由我们连同空格一起插入（macOS 壳的 `pass_through` 同理）。
    fn pass_through(&mut self, c: char) -> Effect {
        let lead = self.engine.auto_space_before(&c.to_string());
        self.engine.note_passthrough(c);
        if lead {
            Effect::Changed(Some(format!(" {c}")))
        } else {
            Effect::Passthrough
        }
    }

    /// 英文模式。开着候选：字母进缓冲区，选词与中文模式一样（空格选高亮、数字选当前页第 N 个、翻页键翻页），
    /// 词上屏后空格照样交给应用；数字对应的格子没有候选（词表没有的词、候选不足 N 个）时是标识符的一部分（`foo1`）。
    /// 回车 / 标点先把字母原样上屏。关着候选：字母由我们插入（大小写按 Shift）。
    /// 其他键按英文模式那份全角设置转，转不了的交给应用。
    fn apply_english(&mut self, c: char, candidates: bool, event: &KeyEvent) -> Effect {
        if let Some(effect) = self.select_rime_choice(c, event) {
            return effect;
        }
        let composing = self.composing();
        if !candidates {
            let raw = composing.then(|| self.engine.take_raw());
            let effect = if c.is_ascii_alphabetic() {
                let lead = self.engine.auto_space_before(&c.to_string());
                self.engine.note_passthrough(c);
                Effect::Changed(Some(if lead { format!(" {c}") } else { c.to_string() }))
            } else {
                self.apply_punctuation(c, event)
            };
            return with_prefix(raw, effect, c);
        }
        if composing
            && let Some(digit) = codes::digit(event)
            && let Some(index) = self.slot_index(digit)
        {
            return Effect::Changed(self.commit_index(index));
        }
        // 翻页键要排在连字符前面，否则 `-` 永远翻不回上一页；翻不动时 `-` 照旧是单词里的连字符（`well-known`）
        if composing
            && let Some(step) = self.page_step(event)
            && (c != '-' || self.can_page(step))
        {
            self.page(step);
            return Effect::Navigated;
        }
        if c.is_ascii_alphabetic()
            || (composing && (c.is_ascii_digit() || matches!(c, '_' | '\'' | '-')))
        {
            self.engine.push(c);
            return Effect::Changed(None);
        }
        let committed = composing.then(|| {
            if c == ' ' {
                self.commit_highlighted()
            } else {
                self.engine.take_raw()
            }
        });
        let effect = self.apply_punctuation(c, event);
        with_prefix(committed, effect, c)
    }

    /// 组句中的可打印键：数字选当前页第 N 个（没有这一格就进直输段），翻页键翻页，空格上屏高亮，
    /// 会转全角的标点上屏高亮候选再补标点，其余符号进英文直输段；已在直输段里就一律追加。
    /// 表达式模式（`v1+2`）里数字和运算符进算式；问字模式敲的还可能是码点（`u4e00`、`u+1f600`），数字与 `+` 进缓冲区；
    /// 微软 / 搜狗双拼的 `;` 是 ing 键，末尾有落单声母时进缓冲区。
    fn apply_printable(&mut self, c: char, event: &KeyEvent) -> Effect {
        let expression = self.engine.expression_mode();
        if self.engine.expression_input(c)
            || (self.engine.unicode_entry() && (c.is_ascii_digit() || c == '+'))
            || (c == ';' && self.engine.takes_semicolon())
            || self.engine.takes_aux_gather(c)
        {
            self.engine.push(c);
            return Effect::Changed(None);
        }
        // 英文直输段（缓冲区里已有 `-` 这类字符）：可见字符一律追加，数字与翻页键也不再选词 / 翻页；
        // 空格整段原样上屏，空格本身也要在（`hello, world`）；高亮挪到邮箱地址上时只上屏地址。
        // 符号引导模式（`/` 等）不属于英文直输段，需放行数字选词、空格上屏与翻页键。
        if self.engine.raw_mode() && !self.engine.in_symbol_guide() {
            if c == ' ' {
                let address = self
                    .layout_candidate(self.highlight)
                    .is_some_and(|candidate| candidate.kind == CandidateKind::Shortcut);
                let committed = self.commit_highlighted();
                if address {
                    return Effect::Changed(Some(committed));
                }
                self.engine.note_passthrough(c);
                return with_prefix(Some(committed), Effect::Passthrough, c);
            }
            if c.is_ascii_graphic() {
                self.engine.push(c);
                return Effect::Changed(None);
            }
        }
        // 只改普通中文组句；表达式、码点、问字与注音保留各自数字键语义。
        if self.config.numpad_digit == NumpadDigit::Direct
            && (0x60..=0x69).contains(&event.virtual_key)
            && c.is_ascii_digit()
            && !expression
            && !self.engine.question_mode()
            && !self.engine.is_zhuyin_mode()
        {
            self.engine.clear_aux();
            self.engine.push(c);
            return Effect::Changed(None);
        }
        // 辅码触发键：拼音打完整了、这个键也没被键盘方案吃掉 → 进辅码态（触发键不进缓冲区）
        if self.engine.aux_trigger(c) {
            return self.enter_highlighted_aux();
        }
        // 已经在辅码态里再敲触发键是幂等的，既不上屏候选也不当标点
        if self.engine.in_aux() && c == self.config.aux_code_key {
            return Effect::Changed(None);
        }
        // 连续输入间隔符（如 `;`）触发临时单字优先，不进缓冲区也不当标点
        if self.config.single_char_delimiter == Some(c)
            && !expression
            && !self.engine.question_mode()
            && !self.engine.raw_mode()
            && !self.engine.is_zhuyin_mode()
            && !self.engine.in_aux()
        {
            self.engine.enter_delimiter_single_first();
            return Effect::Changed(None);
        }
        // 一条候选都没有（拼音切得动、词库没词）时，辅码态里空格 / 标点 / 数字都不上屏原始拼音，
        // 吞掉停在辅码态等退格。码段本身只改次序、不筛候选，所以这不再是「码敲错一个字母」的后果。
        if self.engine.in_aux() && !self.engine.aux_code().is_empty() && self.candidate_count() == 0
        {
            return Effect::Changed(None);
        }
        if let Some(digit) = codes::digit(event)
            && (!self.engine.is_zhuyin_mode() || self.navigated)
        {
            if let Some(index) = self.slot_index(digit) {
                return Effect::Changed(self.commit_index(index));
            }
            // 问字模式里数字不是问题的一部分：没有这一格就不算
            if self.engine.question_mode() {
                return Effect::Changed(None);
            }
        }
        // 组句中二三候选符号快捷键（`[shortcut] select_second` / `select_third`，缺省关）；
        // 避开算式、问字、辅码态、注音、翻页键，以及当前页不足 2 / 3 个候选的情况（落回原语义）。
        if !expression
            && !self.engine.question_mode()
            && !self.engine.in_aux()
            && !self.engine.is_zhuyin_mode()
            && self.page_step(event).is_none()
            && let Some(slot) = self.config.quick_select.slot(c)
            && let Some(index) = self.slot_index(slot)
        {
            return Effect::Changed(self.commit_index(index));
        }
        // Super Tips 快捷上屏键：有激活提示且未与当前翻页键冲突时直接展开宏并上屏
        if !expression
            && !self.engine.question_mode()
            && !self.engine.is_zhuyin_mode()
            && !self
                .config
                .super_tips
                .conflicts_with_page_keys(self.config.page_keys)
            && self.config.super_tips.commit_key_char() == Some(c)
        {
            let lead = self.layout_candidate(self.highlight).map(|cand| cand.text);
            if let Some(tip) = self.engine.current_tip(lead.as_deref()).map(str::to_owned) {
                let remembered = if self.is_private() {
                    None
                } else {
                    self.last_committed.as_deref()
                };
                let expanded = crate::dispatch::macros::expand_macros(&tip, remembered);
                let held = self.engine.take_held();
                self.engine.clear();
                let committed = format!("{held}{expanded}");
                if !self.is_private() {
                    self.last_committed = Some(committed.clone());
                }
                return Effect::Changed(Some(committed));
            }
        }
        // `-` `=` 翻不动时落回原字符（与 macOS 一致）；`[` `]` `,` `.` 翻不动照旧吃键，落字会往文档里插标点
        if let Some(step) = self.page_step(event)
            && (!matches!(c, '-' | '=') || self.can_page(step))
        {
            self.page(step);
            return Effect::Navigated;
        }
        if c == ' ' {
            if self.engine.zhuyin_needs_tone() {
                self.engine.push(c);
                return Effect::Changed(None);
            }
            return Effect::Changed(Some(self.commit_highlighted()));
        }
        // 表达式 / 问字模式下的其他字符不进缓冲区（与 macOS 壳一致），辅码态里敲标点同理（码段随之清空）；
        // 普通拼音组句里的标点也一样——会转全角的（`,` `.` `?` `!` 引号、括号这些）先把高亮候选上屏再补标点
        //（`nihao,` 一气打完「你好，」），翻页键已在前面上方拦走，数字后的 `.` 是否保持半角由 Core 判断；
        // 这条上屏行为由 `[general] punct_commits` 控制（缺省关：标点进英文直输段），单用形码时总是上屏（五笔的习惯）。
        // 不会转的符号（`-` `/` `@`）仍进英文直输段；`'` 是隔音符，任何模式都进缓冲区。
        if (c != '\''
            && (expression
                || self.engine.question_mode()
                || ((self.config.punct_commits || self.engine.composing_code())
                    && !self.engine.offers_custom_spelling()
                    && (punctuation::converts(c)
                        || self
                            .engine
                            .has_rime_punctuation(c, self.full_width_for(false))))))
            || self.engine.in_aux()
        {
            // 高亮候选没吃完拼音时它留在组句里：连同前面留着的先交给应用，标点才接得在后面
            let committed = self.commit_highlighted() + &self.engine.take_held();
            let effect = self.apply_punctuation(c, event);
            return with_prefix(Some(committed), effect, c);
        }
        self.engine.push(c);
        Effect::Changed(None)
    }

    /// 数字键在当前页对应的格子下标；这一页没有这一格（`gpt6` 只有三个候选）返回 `None`，数字当内容进缓冲区。
    /// 云端词还没到的占位格算有：按了不算，免得结果一到就选错。
    pub(super) fn slot_index(&self, digit: usize) -> Option<usize> {
        let page_size = self.config.page_size;
        let page_start = self.highlight / page_size * page_size;
        let offset = if !self.hook_without_inline_host
            && matches!(self.config.preedit, yima_platform::PreeditMode::Embedded)
            && self.engine.phrase_aux_focus().is_none()
            && page_start == 0
        {
            1
        } else {
            0
        };
        let index = page_start + digit - 1 + offset;
        (digit <= page_size && index < self.candidate_count()).then_some(index)
    }

    /// 上屏高亮候选；没有候选时缓冲原样上屏，形码空码（编码查不到词）时清掉编码、什么都不上屏。
    fn commit_highlighted(&mut self) -> String {
        if self.engine.composing_code() && self.candidate_count() == 0 {
            self.engine.clear();
            return String::new();
        }
        match self.commit_index(self.highlight) {
            Some(text) => text,
            None => self.engine.take_raw(),
        }
    }

    pub(in crate::dispatch) fn composing(&self) -> bool {
        !self.engine.composition().is_empty() || !self.vietnamese.is_empty()
    }
}

fn word_error_notice(reason: yima_core::ExplicitWordError) -> &'static str {
    use yima_core::ExplicitWordError as Error;
    match reason {
        Error::Private => "未造词：当前输入框为密码或私密禁区，已禁止造词",
        Error::Disabled => "未造词：学习或造词已关闭",
        Error::UnsupportedInput => "未造词：请使用中文或形码候选",
        Error::ProtectedWord => "未造词：当前词组含受保护内容",
        Error::NoCandidate => "未造词：没有可选候选，已保留输入",
        Error::Incomplete => "未造词：请先选到整段末尾，已保留输入",
        Error::MissingReadings => "未造词：需要至少两个编码或读音齐全的汉字",
        Error::Storage => "未造词：无法写入用户词库，已保留输入",
    }
}

/// Ctrl 按着、Alt 与 Win 没按（Shift 随它 —— `;` 加 Shift 敲出来是 `:`，字符对不上就不会走到这里）。
fn ctrl_without_alt_win(modifiers: KeyModifiers) -> bool {
    let chord = modifiers.chord();
    chord.ctrl && !chord.alt && !chord.win
}

/// 只按着 Ctrl（不带 Shift / Alt / Win）：用于按音节移/删光标与 `Ctrl + 字母` 音节定位。
fn ctrl_only(modifiers: KeyModifiers) -> bool {
    let chord = modifiers.chord();
    chord.ctrl && !chord.shift && !chord.alt && !chord.win
}

/// 大千注音 `Ctrl + 标点` 对应的半角标点键（按虚拟键码优先，兼容 Ctrl 组合下 `character` 为控制符或空）。
fn zhuyin_ctrl_punct_key(event: &KeyEvent) -> Option<char> {
    match event.virtual_key {
        0xBC => Some(','),
        0xBE => Some('.'),
        0xBA => Some(';'),
        0xBF => Some('/'),
        0xDE => Some('\''),
        0xBD => Some('-'),
        _ => event
            .character
            .filter(|c| matches!(c, ',' | '.' | ';' | '/' | '\'' | '-')),
    }
}
