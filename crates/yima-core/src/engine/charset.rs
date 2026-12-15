//! 字集过滤（对齐万象拼音 `charset` 思路）：
//! - 大字集（默认关）：保留全部汉字与生僻扩充字；
//! - 小字集（开）：过滤掉 CJK 扩展区 A–I（U+3400–U+4DBF、U+20000–U+3FFFF）生僻字，
//!   保留 CJK 基本汉字区（U+4E00–U+9FFF，完整覆盖《通用规范汉字表》8105 字与 GB2312/GBK/Big5 常用字）、
//!   兼容汉字及标点/字母/表情；若过滤后为空则自动保底返回原候选，避免无字可打。

use super::Engine;
use crate::candidate::Candidate;

/// 判断字符是否属于「小字集（常用字）」允许范围。
pub(super) fn is_common_char(ch: char) -> bool {
    let cp = ch as u32;
    let is_cjk_ext = (0x3400..=0x4DBF).contains(&cp) || (0x20000..=0x3FFFF).contains(&cp);
    !is_cjk_ext
}

pub(super) fn filter_candidates(items: &mut Vec<Candidate>) {
    if items.is_empty() {
        return;
    }
    let kept: Vec<Candidate> = items
        .iter()
        .filter(|c| c.text.chars().all(is_common_char))
        .cloned()
        .collect();
    if !kept.is_empty() {
        *items = kept;
    }
}

impl Engine {
    /// 切换字集过滤（小字集 / 大字集），返回切换后的状态（`true` = 小字集过滤开启）。
    pub fn toggle_charset_filter(&mut self) -> bool {
        self.charset_filter = !self.charset_filter;
        self.invalidate_choice_snapshot();
        self.charset_filter
    }

    /// 当前是否开启小字集过滤。
    pub fn charset_filter_enabled(&self) -> bool {
        self.charset_filter
    }

    /// 持久切换「仅输入单字」与「单字 + 词组混合」，返回切换后是否为仅单字模式。
    pub fn toggle_single_char_lock(&mut self) -> bool {
        self.single_char_lock = !self.single_char_lock;
        self.invalidate_choice_snapshot();
        self.single_char_lock
    }

    /// 当前是否处于持久「仅输入单字」模式。
    pub fn single_char_locked(&self) -> bool {
        self.single_char_lock
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yima_dictionary::Dictionary;

    #[test]
    fn charset_filter_hides_cjk_extensions_but_keeps_fallback() {
        let dict = "啊\ta\t5000\n𠼞\ta\t4000\n㐀\ta\t3000\n";
        let mut engine = Engine::new(Dictionary::parse(dict).unwrap());
        engine.push('a');
        let all: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(all, vec!["啊", "𠼞", "㐀"]);

        assert!(engine.toggle_charset_filter());
        let common: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(common, vec!["啊"]);

        assert!(!engine.toggle_charset_filter());
        let restored: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(restored, vec!["啊", "𠼞", "㐀"]);
    }

    #[test]
    fn charset_filter_falls_back_when_only_rare_chars_exist() {
        let dict = "𠼞\ta\t4000\n㐀\ta\t3000\n";
        let mut engine = Engine::new(Dictionary::parse(dict).unwrap());
        assert!(engine.toggle_charset_filter());
        engine.push('a');
        let items: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(items, vec!["𠼞", "㐀"]);
    }

    #[test]
    fn single_char_lock_persists_across_commits() {
        let dict = "你好\tni hao\t9000\n你\tni\t5000\n好\thao\t5000\n";
        let mut engine = Engine::new(Dictionary::parse(dict).unwrap());
        assert!(engine.toggle_single_char_lock());
        engine.push('n');
        engine.push('i');
        engine.push('h');
        engine.push('a');
        engine.push('o');
        let first = engine.query().unwrap().candidates.items;
        assert!(first.iter().all(|c| c.text.chars().count() == 1));
        let pick = first[0].clone();
        let _ = engine.commit(&pick);
        // 上屏后仍保持仅单字锁定，直到再次切换
        assert!(engine.single_char_locked());
        assert!(!engine.toggle_single_char_lock());
    }
}
