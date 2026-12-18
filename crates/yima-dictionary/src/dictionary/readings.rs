//! 多音字全部读音的词频之和，给 [`crate::Match::reading_share`] 用：语言模型只按字形给分，
//! 少见读音（`区 ou`）不折算会拿到常见读音的分。

use std::collections::HashMap;

use yima_format::{Table, Text};
use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout};

use super::Dictionary;

/// `.ym`/`.qj` 零拷贝读音和文本池分节。
pub(super) const READINGS_TEXT_TAG: [u8; 4] = *b"RDXT";
/// `.ym`/`.qj` 零拷贝读音和索引分节（按 UTF-8 词文本升序，支持二分）。
pub(super) const READINGS_INDEX_TAG: [u8; 4] = *b"RDXI";

#[derive(Debug, Clone, Copy, Default, FromBytes, Immutable, IntoBytes, KnownLayout)]
#[repr(C)]
pub(super) struct ReadingSlot {
    pub(super) start: u32,
    pub(super) len: u16,
    pub(super) _pad: u16,
    pub(super) total: u32,
}

/// 单字 → 它全部读音的词频之和。只收不止一个读音的字：一个读音的占比总是 1，不必记。
/// 新版本 `.ym` 直接映射 `RDXT`/`RDXI` 实现零堆分配；旧版本 `.qj` 落回已排序的紧凑 `Vec`（无 HashMap 桶开销）。
#[derive(Debug)]
pub(super) enum Readings {
    Mapped {
        texts: Text,
        slots: Table<ReadingSlot>,
    },
    Owned(Vec<(Box<str>, u32)>),
}

impl Default for Readings {
    fn default() -> Self {
        Self::Owned(Vec::new())
    }
}

impl Readings {
    /// 从 `.ym`/`.qj` 的零拷贝分节直接构建。
    pub(super) fn from_mapped(texts: Text, slots: Table<ReadingSlot>) -> Self {
        Self::Mapped { texts, slots }
    }

    /// 从 `STAT` 分节按紧凑有序 `Vec` 构建（已排序或重新排序，消除 HashMap 桶与每键节点开销）。
    pub(super) fn from_sorted_vec(mut entries: Vec<(Box<str>, u32)>) -> Self {
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        Self::Owned(entries)
    }

    /// 逐条遍历（始终有序），写库时落盘用。
    pub(super) fn entries(&self) -> Vec<(&str, u32)> {
        match self {
            Self::Mapped { texts, slots } => slots
                .iter()
                .filter_map(|slot| {
                    let s = slot.start as usize;
                    let e = s.checked_add(usize::from(slot.len))?;
                    let key = texts.get(s..e)?;
                    Some((key, slot.total))
                })
                .collect(),
            Self::Owned(entries) => entries.iter().map(|(k, v)| (&**k, *v)).collect(),
        }
    }

    /// 编码零拷贝 `RDXT` + `RDXI` 分节字节。
    pub(super) fn encode_mapped(&self) -> (Vec<u8>, Vec<ReadingSlot>) {
        let mut pairs = self.entries();
        pairs.sort_unstable_by(|a, b| a.0.cmp(b.0));
        let mut texts = Vec::with_capacity(pairs.len() * 4);
        let mut slots = Vec::with_capacity(pairs.len());
        for (text, total) in pairs {
            let start = texts.len() as u32;
            let len = u16::try_from(text.len()).unwrap_or(u16::MAX);
            texts.extend_from_slice(&text.as_bytes()[..usize::from(len)]);
            slots.push(ReadingSlot {
                start,
                len,
                _pad: 0,
                total,
            });
        }
        (texts, slots)
    }

    /// 一条都没算过（空词库，或还没走过 [`Self::build`]）。
    pub(super) fn is_empty(&self) -> bool {
        match self {
            Self::Mapped { slots, .. } => slots.is_empty(),
            Self::Owned(entries) => entries.is_empty(),
        }
    }

    /// 只走单音节的键（键里没有空格），多字的（儿化的 `哪儿 nar`）跳过。
    pub(super) fn build(dictionary: &Dictionary) -> Self {
        let mut seen: HashMap<&str, (u32, u32)> = HashMap::new();
        for entry in dictionary.index.iter() {
            if dictionary.key(entry).contains(' ') {
                continue;
            }
            let first = entry.first_slot as usize;
            for slot in &dictionary.slots[first..first + entry.slot_count as usize] {
                let text = dictionary.text(slot);
                if text.chars().nth(1).is_some() {
                    continue;
                }
                let (total, readings) = seen.entry(text).or_default();
                *total = total.saturating_add(slot.frequency);
                *readings += 1;
            }
        }
        let mut entries: Vec<(Box<str>, u32)> = seen
            .into_iter()
            .filter(|(_, (_, readings))| *readings > 1)
            .map(|(text, (total, _))| (text.into(), total))
            .collect();
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        Self::Owned(entries)
    }

    /// `text` 全部读音的词频之和；不是多音字时是 0。
    #[inline]
    pub(super) fn total(&self, text: &str) -> u32 {
        match self {
            Self::Mapped { texts, slots } => slots
                .binary_search_by(|slot| {
                    let s = slot.start as usize;
                    let e = s + usize::from(slot.len);
                    let key = texts.get(s..e).unwrap_or("");
                    key.cmp(text)
                })
                .ok()
                .map_or(0, |idx| slots[idx].total),
            Self::Owned(entries) => entries
                .binary_search_by(|(key, _)| key.as_ref().cmp(text))
                .ok()
                .map_or(0, |idx| entries[idx].1),
        }
    }
}
