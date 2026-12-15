//! 单字定位的非颜色标记；只接收展示索引，不往候选文字或输入流里写任何内容。

use bamboo_slip::taffy::{Dimension, LengthPercentageAuto, NodeId, Position, Rect, Size, Style};
use bamboo_slip::{Color, RenderError, Scene, Visual};

use crate::Frame;

/// 当前可见帧中的单字位置。盲打与没有进入选字的帧不传标记。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CharacterCue {
    /// 当前页的候选位置（从零起）与原文中的 Unicode 字符位置（从零起，不是字节）。
    Candidate { row: usize, scalar: usize },
}

pub(super) struct CueTarget<'a> {
    pub(super) row: usize,
    pub(super) scalar: usize,
    prefix: &'a str,
}

impl<'a> CueTarget<'a> {
    pub(super) fn from_frame(frame: &'a Frame, cue: CharacterCue) -> Option<Self> {
        let CharacterCue::Candidate { row, scalar } = cue;
        let text = &frame.rows.get(row)?.text;
        let (start, ch) = text.char_indices().nth(scalar)?;
        if !han(ch) {
            return None;
        }
        Some(Self {
            row,
            scalar,
            prefix: &text[..start + ch.len_utf8()],
        })
    }

    // 矩阵会截断，长文本会清理换行；保持原前缀才能证明没指向另一字或省略号。
    pub(super) fn still_visible(&self, row: usize, shown: &str) -> bool {
        row == self.row && shown.starts_with(self.prefix)
    }
}

fn han(ch: char) -> bool {
    matches!(ch as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff
        | 0x20000..=0x2a6df | 0x2a700..=0x2ebef | 0x2ebf0..=0x2ee5f
        | 0x2f800..=0x2fa1f | 0x30000..=0x323af)
}

pub(super) struct GlyphCue {
    pub(super) text: NodeId,
    pub(super) start: f32,
    pub(super) end: f32,
    pub(super) line_height: f32,
    pub(super) color: Color,
}

impl GlyphCue {
    /// 文字按原节点正常排版；另画一条只占单字宽的线，不改变原候选的命中区域。
    pub(super) fn append(
        &self,
        scene: &mut Scene,
        root: NodeId,
        scale: f32,
    ) -> Result<bool, RenderError> {
        let Some(located) = scene
            .paint_order(root)?
            .into_iter()
            .find(|item| item.node == self.text)
        else {
            return Ok(false);
        };
        let (x, y, width, height) = located.rect;
        let thickness = (1.5 * scale).ceil().max(2.0);
        let inset = scale.min((self.end - self.start) / 4.0);
        let mut left = (x + self.start + inset).ceil();
        let mut right = (x + (self.end - inset).min(width)).floor();
        let top = (y + self.line_height.min(height) - thickness).floor();
        if let Some((clip_x, clip_y, clip_w, clip_h)) = located.clip {
            left = left.max(clip_x);
            right = right.min(clip_x + clip_w);
            if top < clip_y || top + thickness > clip_y + clip_h {
                return Ok(false);
            }
        }
        if right <= left || top < y {
            return Ok(false);
        }
        let marker = scene.node(
            Style {
                position: Position::Absolute,
                inset: Rect {
                    left: LengthPercentageAuto::length(left),
                    top: LengthPercentageAuto::length(top),
                    right: LengthPercentageAuto::auto(),
                    bottom: LengthPercentageAuto::auto(),
                },
                size: Size {
                    width: Dimension::length(right - left),
                    height: Dimension::length(thickness),
                },
                ..Style::default()
            },
            Visual::solid(self.color, 0.0),
            &[],
        )?;
        scene.append(root, marker)?;
        Ok(true)
    }
}
