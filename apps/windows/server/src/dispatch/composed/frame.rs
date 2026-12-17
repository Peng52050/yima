//! 按组句状态生成帧：给 DLL 的（老协议降级、输入框显示原始按键）与自绘窗的，符号面板翻译组的 preedit 是译文。

use yima_core::candidate::arrows::Focus;
use yima_core::{
    Candidate, CandidateKind, CandidateList, Cell, Engine, Grid, Query, differs_from_lead,
};
use yima_platform::PreeditMode;
use yima_platform::protocol::{Frame, PROTOCOL_VERSION, PreeditKind, PreeditSegment};

use super::{Composed, marked_parts};
use crate::dispatch::Router;

impl Router {
    /// 按当前状态生成一帧（DLL 版）；推荐同时需要自绘帧和 DLL 帧时调 [`Self::frame_pair`]，免得重复计算。
    pub(in crate::dispatch) fn current_frame(&self) -> Frame {
        self.frame_for_dll(&self.raw_frame())
    }

    /// 按当前状态一次性算出 `(自绘帧, DLL 帧)`：只跑一次 `composed_frame()` 与 `annotate()`。
    pub(in crate::dispatch) fn frame_pair(&self) -> (Frame, Frame) {
        let shown = self.self_drawn_frame();
        let dll = self.frame_for_dll(&shown);
        (shown, dll)
    }

    fn frame_for_dll(&self, shown: &Frame) -> Frame {
        let mut frame = shown.clone();
        self.show_typed_keys(&mut frame);
        self.downgrade_for_old_dll(&mut frame);
        frame
    }

    /// 给 DLL 的帧只管应用输入框：双拼「输入框显示原始按键」开着时换成敲的键，拼音行由 Server 自绘照旧全拼。
    fn show_typed_keys(&self, frame: &mut Frame) {
        if frame.preedit_mode.shows_lead_inline()
            || self.translation.is_some()
            || self.engine.panel_translating()
        {
            return;
        }
        let Some(Composed::Candidates {
            typed_keys: Some(keys),
            ..
        }) = &self.composed
        else {
            return;
        };
        frame.preedit = vec![PreeditSegment {
            text: keys.text.clone(),
            kind: PreeditKind::Typed,
        }];
        frame.cursor = keys.cursor;
    }

    /// 自绘候选窗用的帧：不做老 DLL 降级，码段照常画。
    pub(in crate::dispatch) fn self_drawn_frame(&self) -> Frame {
        self.raw_frame()
    }

    /// 协议比 Server 老的 DLL 不认识 `AuxCode` 段与颜文字、符号两种候选，收到会整条消息解析失败：
    /// 码段降级成普通拼音段，那两种候选按 emoji 发（DLL 不看候选种类，只要解得出来）。
    fn downgrade_for_old_dll(&self, frame: &mut Frame) {
        if self.focused_dll_protocol() >= PROTOCOL_VERSION {
            return;
        }
        for segment in &mut frame.preedit {
            if segment.kind == PreeditKind::AuxCode {
                segment.kind = PreeditKind::Typed;
            }
        }
        for candidate in &mut frame.candidates.items {
            if matches!(
                candidate.kind,
                CandidateKind::Kaomoji | CandidateKind::Symbol
            ) {
                candidate.kind = CandidateKind::Emoji;
            }
        }
    }

    /// 焦点会话的 DLL 协议版本；没有焦点会话时按最新（不必降级）。
    pub(in crate::dispatch) fn focused_dll_protocol(&self) -> u32 {
        self.focused
            .and_then(|session| self.sessions.get(&session))
            .map_or(PROTOCOL_VERSION, |info| info.protocol)
    }

    fn raw_frame(&self) -> Frame {
        if let Some(translation) = &self.translation {
            return self.translation_frame(translation);
        }
        let mut frame = self.composed_frame();
        if let Some((notice, _)) = &self.word_notice {
            frame.notice = Some(notice.clone());
        }
        frame.symbol_panel = self.panel_open();
        if frame.symbol_panel {
            frame.phrase_aux_index = None;
        }
        if frame.symbol_panel && self.engine.panel_translating() {
            frame.panel_text_box = self.engine.composition().is_empty();
            self.translate_preedit(&mut frame);
        }
        frame.syllable_jump_mask = if self.config.syllable_jump && !frame.panel_text_box {
            self.engine.syllable_jump_mask()
        } else {
            0
        };
        frame
    }

    /// 翻译组：拼音画在面板的框里，应用里放最近一条译文；行内不显示拼音的设置也照样放，译文只能在那里看。
    fn translate_preedit(&self, frame: &mut Frame) {
        let text = self.engine.panel_preedit().unwrap_or_default().to_owned();
        frame.cursor = text.chars().count();
        frame.preedit = if text.is_empty() {
            Vec::new()
        } else {
            vec![PreeditSegment {
                text,
                kind: PreeditKind::Typed,
            }]
        };
        frame.preedit_mode = PreeditMode::Inline;
        frame.window_preedit = None;
    }

    fn effective_preedit_mode(&self) -> PreeditMode {
        if self.config.apps.preedit_window_only_on(self.focused_app()) {
            PreeditMode::Window
        } else {
            self.config.preedit
        }
    }

    fn composed_frame(&self) -> Frame {
        let preedit_mode = self.effective_preedit_mode();
        match &self.composed {
            None => Frame {
                preedit_mode,
                ..Frame::default()
            },
            Some(Composed::Vietnamese { text, candidates }) => Frame {
                preedit: vec![PreeditSegment {
                    text: text.clone(),
                    kind: PreeditKind::Typed,
                }],
                preedit_mode,
                cursor: text.chars().count(),
                window_preedit: None,
                candidates: CandidateList {
                    items: candidates.clone(),
                },
                highlight: self.highlight.min(candidates.len().saturating_sub(1)),
                page: 0,
                page_count: 1,
                layout: self.config.layout,
                columns: 0,
                column_ems: Vec::new(),
                appearance: self.config.appearance,
                aux_code_show: false,
                translation_pos: false,
                english_reading_ipa: false,
                sentence: None,
                notice: None,
                symbol_panel: false,
                panel_text_box: false,
                syllable_jump_mask: 0,
                differs: Vec::new(),
                markers: Vec::new(),
                marker_position: String::new(),
                marker_scale: 0.65,
                marker_opacity: 0.75,
                phrase_aux_index: None,
                tip: None,
            },
            Some(Composed::Raw { text, cursor }) => Frame {
                preedit: vec![PreeditSegment {
                    text: text.clone(),
                    kind: PreeditKind::Typed,
                }],
                preedit_mode,
                cursor: *cursor,
                window_preedit: None,
                candidates: CandidateList { items: Vec::new() },
                highlight: usize::MAX,
                page: 0,
                page_count: 1,
                layout: self.config.layout,
                columns: 0,
                column_ems: Vec::new(),
                appearance: self.config.appearance,
                aux_code_show: self.config.aux_code_show,
                translation_pos: self.config.translation_pos,
                english_reading_ipa: self.config.show_english_pronunciation,
                sentence: None,
                notice: self
                    .notice
                    .clone()
                    .or_else(|| {
                        self.engine
                            .is_making_word()
                            .then(|| "引导造词：选完整段即收录".to_owned())
                    })
                    .or_else(|| self.engine.mode_hint().map(str::to_owned)),
                symbol_panel: false,
                panel_text_box: false,
                syllable_jump_mask: 0,
                differs: Vec::new(),
                markers: Vec::new(),
                marker_position: String::new(),
                marker_scale: 0.65,
                marker_opacity: 0.75,
                phrase_aux_index: None,
                tip: None,
            },
            Some(Composed::Candidates {
                preedit,
                cursor,
                layout,
                spelling,
                ..
            }) => {
                let page_size = self.config.page_size;
                let highlight = self.highlight.min(layout.len().saturating_sub(1));
                // 高亮候选的读音切法与首选不同（`ganga` 的 尴尬 / 刚啊）：拼音行按它重切
                let candidate = layout.candidate(highlight);
                let followed = (spelling.spelling_of(candidate) != spelling.spelled).then(|| {
                    let mut followed = (**spelling).clone();
                    followed.follow(candidate);
                    followed
                });
                let query = followed.as_ref().unwrap_or(spelling);
                let (preedit, cursor) = match &followed {
                    Some(followed) => {
                        let (preedit, cursor, _) = marked_parts(followed);
                        (preedit, cursor)
                    }
                    None => (preedit.clone(), *cursor),
                };
                let window_preedit = window_parts(&self.engine, query, candidate, &preedit);
                let page = highlight / page_size;
                // 横排展开成矩阵时画视口里的几行（空位是占位候选），序号只标在高亮所在那一行；
                // 单行时只画当前页。高亮下标跟着换成视口内的。
                let viewport = self.grid.as_ref().map(|grid| grid.rows(layout));
                // 视口首格在整份候选里的下标（单行时是页首）
                let first = match &viewport {
                    Some(rows) => rows.start * page_size,
                    None => page * page_size,
                };
                let (items, columns) =
                    match viewport {
                        Some(rows) => {
                            let mut items = Vec::new();
                            for row in rows {
                                let mut cells = layout.page(row);
                                cells.resize(page_size, Cell::Empty);
                                items.extend(cells.into_iter().map(|cell| {
                                    cell.candidate().cloned().unwrap_or_else(empty_cell)
                                }));
                            }
                            (items, page_size)
                        }
                        None => (
                            layout
                                .page(page)
                                .into_iter()
                                .filter_map(|cell| cell.candidate().cloned())
                                .collect(),
                            0,
                        ),
                    };
                let differs = if self.config.candidate_diff_highlight {
                    match layout.candidate(0) {
                        Some(lead) => items
                            .iter()
                            .map(|candidate| differs_from_lead(lead, candidate))
                            .collect(),
                        None => Vec::new(),
                    }
                } else {
                    Vec::new()
                };
                let is_reranked = |candidate: &Candidate| {
                    self.config.mark_reranked
                        && !candidate.text.is_empty()
                        && !matches!(
                            candidate.kind,
                            CandidateKind::Cloud
                                | CandidateKind::Symbol
                                | CandidateKind::Emoji
                                | CandidateKind::Kaomoji
                                | CandidateKind::Shortcut
                                | CandidateKind::Custom(_)
                        )
                        && spelling.is_reranked(&candidate.text)
                };
                let markers: Vec<String> = items
                    .iter()
                    .map(|candidate| {
                        if candidate.text.is_empty() {
                            String::new()
                        } else {
                            let super_marker = self
                                .config
                                .super_comment
                                .marker_for(self.engine.candidate_origin(candidate));
                            encode_reranked_marker(super_marker, is_reranked(candidate))
                        }
                    })
                    .collect();
                let marker_position = if self.config.super_comment.enabled {
                    self.config.super_comment.normalized_position().to_owned()
                } else {
                    String::new()
                };
                let tip = self
                    .engine
                    .current_tip(layout.candidate(highlight).map(|c| c.text.as_str()))
                    .map(|raw| {
                        crate::dispatch::macros::expand_macros(raw, self.last_committed.as_deref())
                    });
                let mut preedit = preedit;
                let mut cursor = cursor;
                let mut window_preedit = window_preedit;
                let mut differs = differs;
                let mut markers = markers;
                let mut sentence = self.sentence.clone();
                let mut notice = self
                    .notice
                    .clone()
                    .or_else(|| {
                        self.engine
                            .is_making_word()
                            .then(|| "引导造词：选完整段即收录".to_owned())
                    })
                    .or_else(|| self.engine.mode_hint().map(str::to_owned));
                let mut items = items;
                let phrase_aux_index = self.engine.phrase_aux_focus();
                let mut frame_highlight =
                    if self.config.two_area_arrows() && self.focus == Focus::Pinyin {
                        usize::MAX
                    } else {
                        highlight - first
                    };
                if self.config.preedit.shows_lead_inline() {
                    // 内嵌 / 盲打：行内直接展示首选项文本，隐藏顶部拼音行与统计提示
                    if !self.hook_without_inline_host
                        && let Some(lead) = layout.candidate(0)
                    {
                        let lead_chars = lead.text.chars().count();
                        preedit = vec![PreeditSegment {
                            text: lead.text.clone(),
                            kind: PreeditKind::Typed,
                        }];
                        cursor = lead_chars;
                    }
                    window_preedit = None;
                    sentence = None;
                    notice = None;
                    if self.config.preedit.hides_window() {
                        items.clear();
                        differs.clear();
                        markers.clear();
                        frame_highlight = usize::MAX;
                    } else if !self.hook_without_inline_host
                        && matches!(self.config.preedit, yima_platform::PreeditMode::Embedded)
                        && first == 0
                        && phrase_aux_index.is_none()
                        && !items.is_empty()
                    {
                        // 内嵌模式：第 1 候选已显示在行内，候选窗从原第 2 候选起展示并重编号 1..N
                        items.remove(0);
                        if !differs.is_empty() {
                            differs.remove(0);
                        }
                        if !markers.is_empty() {
                            markers.remove(0);
                        }
                        frame_highlight = if frame_highlight == 0 || frame_highlight == usize::MAX {
                            usize::MAX
                        } else {
                            frame_highlight - 1
                        };
                    }
                }
                let no_phrase_aux_match = phrase_aux_index.is_some()
                    && self.engine.in_aux()
                    && !self.engine.aux_code().is_empty()
                    && items
                        .get(frame_highlight)
                        .is_some_and(|candidate| candidate.aux_code.is_none());
                let mut candidates = CandidateList { items };
                // 按当前页惰性组装候选译文与动态学习注释（仅处理当前可见页，长句每键零退化）
                self.engine.annotate(&mut candidates);
                if self.config.super_comment.enabled
                    && (self.config.super_comment.show_tone_pinyin
                        || self.config.super_comment.show_aux_hint
                        || self.config.super_comment.show_chaizi)
                {
                    for cand in &mut candidates.items {
                        if cand.aux_code.is_some() {
                            continue;
                        }
                        if self.config.super_comment.show_tone_pinyin && !cand.syllables.is_empty()
                        {
                            cand.aux_code = Some(cand.syllables.join(" "));
                        }
                    }
                }
                let phrase_aux_index = phrase_aux_index.filter(|&index| {
                    candidates
                        .items
                        .get(frame_highlight)
                        .is_some_and(|candidate| {
                            candidate.kind == CandidateKind::Chinese
                                && candidate.text.chars().nth(index).is_some()
                        })
                });
                if !self.config.preedit.shows_lead_inline()
                    && let Some(index) = phrase_aux_index
                    && let Some(candidate) = candidates.items.get(frame_highlight)
                    && let Some(ch) = candidate.text.chars().nth(index)
                    && notice.is_none()
                {
                    notice = Some(if no_phrase_aux_match {
                        format!("第 {} 字「{ch}」无匹配，保留原词", index + 1)
                    } else {
                        format!("正在筛第 {} 字「{ch}」", index + 1)
                    });
                }
                Frame {
                    preedit,
                    phrase_aux_index,
                    preedit_mode,
                    cursor,
                    window_preedit,
                    candidates,
                    highlight: frame_highlight,
                    page,
                    page_count: layout.pages().max(1),
                    layout: self.config.layout,
                    columns,
                    column_ems: if columns > 0 {
                        Grid::column_ems(layout)
                    } else {
                        Vec::new()
                    },
                    appearance: self.config.appearance,
                    aux_code_show: self.config.aux_code_show,
                    translation_pos: self.config.translation_pos,
                    english_reading_ipa: self.config.show_english_pronunciation,
                    sentence,
                    notice,
                    symbol_panel: false,
                    panel_text_box: false,
                    syllable_jump_mask: 0,
                    differs,
                    markers,
                    marker_position,
                    marker_scale: self.config.super_comment.clamped_scale(),
                    marker_opacity: self.config.super_comment.clamped_opacity(),
                    tip: if self.config.preedit.shows_lead_inline() {
                        None
                    } else {
                        tip
                    },
                }
            }
        }
    }
}

/// 把超评标记与「本地模型重排置顶」标识编入帧 `markers`（仅自绘渲染端识别）。
fn encode_reranked_marker(super_marker: &str, reranked: bool) -> String {
    if !reranked {
        super_marker.to_owned()
    } else if super_marker.is_empty() {
        "\x1f".to_owned()
    } else {
        format!("\x1f{super_marker}")
    }
}

/// 矩阵视口里空位的占位候选：文本为空，渲染端按空格子画。
fn empty_cell() -> Candidate {
    Candidate {
        text: String::new(),
        kind: CandidateKind::Chinese,
        syllables: Vec::new(),
        reading: None,
        translation: None,
        aux_code: None,
    }
}

/// 候选窗口顶部的拼音行：双拼「候选窗显示按键」开着时是敲的键；带调拼音开着、高亮候选读得出声调时换成它的读音；
/// 与行内拼音相同时不另给。
fn window_parts(
    engine: &Engine,
    query: &Query,
    candidate: Option<&Candidate>,
    preedit: &[PreeditSegment],
) -> Option<Box<(Vec<PreeditSegment>, usize)>> {
    let (segments, cursor) = if query.shuangpin_raw_window {
        query.window_segments(None)
    } else {
        let toned = engine.toned_syllables(candidate?)?;
        query.window_segments(Some(&toned))
    };
    let segments: Vec<PreeditSegment> = segments.iter().map(Into::into).collect();
    (segments != preedit).then(|| Box::new((segments, cursor)))
}
