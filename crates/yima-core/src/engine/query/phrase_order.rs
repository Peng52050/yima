//! 在普通候选排序之后，恢复自定义短语与方案词库的来源层级。

use std::collections::{HashMap, HashSet};

use crate::{Candidate, CandidateKind, Engine, Segmentation};

use crate::engine::{MAX_CANDIDATES, charset::is_common_char};

impl Engine {
    pub(super) fn restore_phrase_source_order(
        &self,
        items: &mut Vec<Candidate>,
        segmentations: &[Segmentation],
        complete: bool,
    ) {
        let exact_codes: HashSet<&str> = if items.iter().any(|c| c.kind == CandidateKind::Code) {
            self.code_hits(self.composition.scope(), MAX_CANDIDATES)
                .into_iter()
                .filter(|hit| hit.exact)
                .map(|hit| hit.text)
                .collect()
        } else {
            HashSet::new()
        };
        let mut scheme_freqs: HashMap<(&str, Vec<&str>), u32> = HashMap::new();
        let mut reserve = Vec::new();
        let limit = items.len().max(MAX_CANDIDATES);
        if complete && self.scheme_dictionary_count > 0 {
            let single = self.single_char_lock || self.composition.single_chars();
            let start = self
                .extra_dictionaries
                .len()
                .saturating_sub(self.scheme_dictionary_count);
            // 先完整切分，再简拼/前缀切分，并在方案词库内部记录最高静态词频以便严格按词频排序。
            let ordered_segs = segmentations
                .iter()
                .filter(|seg| seg.incomplete_count() == 0)
                .chain(segmentations.iter().filter(|seg| seg.incomplete_count() > 0));
            for seg in ordered_segs {
                let patterns = seg.patterns();
                for dict in &self.extra_dictionaries[start..] {
                    for word in dict.lookup_exact(&patterns) {
                        let syllables: Vec<_> = word.syllables().collect();
                        if self
                            .blocked
                            .iter()
                            .any(|blocked| word.text.contains(blocked.as_str()))
                            || (single && word.text.chars().count() != 1)
                            || (self.charset_filter && !word.text.chars().all(is_common_char))
                        {
                            continue;
                        }
                        let key = (word.text, syllables.clone());
                        let is_new = !scheme_freqs.contains_key(&key);
                        scheme_freqs
                            .entry(key)
                            .and_modify(|f| *f = (*f).max(word.frequency))
                            .or_insert(word.frequency);
                        if is_new {
                            reserve.push((word, syllables));
                        }
                    }
                }
            }
        }
        if exact_codes.is_empty()
            && scheme_freqs.is_empty()
            && !items
                .iter()
                .any(|item| matches!(item.kind, CandidateKind::Custom(n) if n > 0))
        {
            return;
        }

        // 低频的方案精确项可能在普通排序的候选上限之外，补回后再按来源截断。
        let present: HashSet<_> = items
            .iter()
            .filter(|c| c.kind == CandidateKind::Chinese)
            .map(|c| {
                (
                    c.text.as_str(),
                    c.syllables.iter().map(String::as_str).collect::<Vec<_>>(),
                )
            })
            .collect();
        reserve.sort_by_key(|(word, _)| std::cmp::Reverse(word.frequency));
        let restored: Vec<_> = reserve
            .into_iter()
            .filter(|(word, syllables)| !present.contains(&(word.text, syllables.clone())))
            .take(MAX_CANDIDATES)
            .map(|(word, syllables)| Candidate {
                text: word.text.to_owned(),
                kind: CandidateKind::Chinese,
                syllables: syllables.into_iter().map(str::to_owned).collect(),
                reading: None,
                translation: None,
                aux_code: None,
            })
            .collect();
        drop(present);
        items.extend(restored);
        let mut tagged: Vec<_> = std::mem::take(items)
            .into_iter()
            .map(|candidate| {
                let key = match candidate.kind {
                    // 第 3 级：自定义短语
                    CandidateKind::Custom(n) if n > 0 => (0u8, n as u32),
                    CandidateKind::Code if exact_codes.contains(candidate.text.as_str()) => (1u8, 0u32),
                    // 第 4 级：自定义方案词库（有词频时严格按方案词频降序）
                    CandidateKind::Chinese if !scheme_freqs.is_empty() => {
                        let syls: Vec<&str> = candidate.syllables.iter().map(String::as_str).collect();
                        if let Some(&freq) = scheme_freqs.get(&(candidate.text.as_str(), syls)) {
                            (1u8, u32::MAX.saturating_sub(freq))
                        } else {
                            (2u8, 0u32)
                        }
                    }
                    // 第 5 级：系统自动词库
                    _ => (2u8, 0u32),
                };
                (key, candidate)
            })
            .collect();
        tagged.sort_by_key(|(key, _)| *key);
        let mut seen = HashSet::new();
        items.extend(
            tagged
                .into_iter()
                .filter_map(|(_, candidate)| {
                    seen.insert(candidate.text.clone()).then_some(candidate)
                })
                .take(limit),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CustomPhrase, ShortcodeTable};
    use yima_dictionary::Dictionary;

    #[test]
    fn query_orders_the_four_sources_and_retains_only_the_highest_duplicate() {
        let base = Dictionary::parse("基础\tni hao\t90000\n重复\tni hao\t200\n").unwrap();
        let scheme = Dictionary::parse("方案\tni hao\t1\n重复\tni hao\t1\n").unwrap();
        let mut engine = Engine::new(base);
        engine.set_extra_dictionaries_with_scheme_tail(vec![scheme], 1);
        engine
            .set_custom_phrases(vec![
                CustomPhrase::new("nihao", "自定义"),
                CustomPhrase::new("nihao", "重复"),
            ])
            .unwrap();
        engine.set_shortcodes(ShortcodeTable::parse_text("nihao\t简码\nnihao\t重复\n"));
        engine.set_input("nihao");

        let query = engine.query().unwrap();
        let items = query
            .candidates
            .items
            .iter()
            .map(|item| item.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(&items[..5], ["简码", "重复", "自定义", "方案", "基础"]);
        assert_eq!(items.iter().filter(|&&text| text == "重复").count(), 1);

        engine.set_shortcode_priority(false);
        let query = engine.query().unwrap();
        assert_eq!(query.candidates.items[0].text, "自定义");
        engine.replace_base_extra_dictionaries(Vec::new());
        assert!(
            engine
                .query()
                .unwrap()
                .candidates
                .items
                .iter()
                .any(|c| c.text == "方案")
        );
        engine.set_extra_dictionaries(Vec::new());
        assert!(
            !engine
                .query()
                .unwrap()
                .candidates
                .items
                .iter()
                .any(|c| c.text == "方案")
        );
    }

    #[test]
    fn low_frequency_exact_scheme_entry_is_not_trimmed_by_base_frequency() {
        let mut base = String::new();
        for n in 0..(MAX_CANDIDATES + 40) {
            let ch = char::from_u32(0x4e10 + n as u32).unwrap();
            base.push_str(&format!("基{ch}\tni hao\t900000\n"));
        }
        let mut engine = Engine::new(Dictionary::parse(&base).unwrap());
        let scheme = Dictionary::parse("方案\tni hao\t1\n").unwrap();
        engine.set_extra_dictionaries_with_scheme_tail(vec![scheme], 1);
        engine.set_input("nihao");
        let query = engine.query().unwrap();
        assert_eq!(query.candidates.items[0].text, "方案");
        engine.set_blocked_words(vec!["方案".into()]);
        assert!(
            engine
                .query()
                .unwrap()
                .candidates
                .items
                .iter()
                .all(|item| item.text != "方案")
        );
    }

    #[test]
    fn uncoded_han_phrase_uses_full_pinyin_without_changing_exact_custom_behavior() {
        let base = Dictionary::parse("你\tni\t10\n好\thao\t10\n").unwrap();
        let mut engine = Engine::new(base);
        engine
            .set_custom_phrases(vec![CustomPhrase::new("", "你好")])
            .unwrap();
        engine.set_input("nihao");
        let query = engine.query().unwrap();
        assert_eq!(query.candidates.items[0].text, "你好");
        assert_eq!(query.candidates.items[0].kind, CandidateKind::Custom(1));
        engine.set_blocked_words(vec!["你好".into()]);
        assert_eq!(engine.query().unwrap().candidates.items[0].text, "你好");
    }

    #[test]
    fn indexed_phrases_preserve_ui_identity_and_ignore_disabled_entries() {
        let mut engine = Engine::new(Dictionary::parse("你好\tni hao\t10\n").unwrap());
        let mut disabled = CustomPhrase::new("nihao", "不开启");
        disabled.enabled = false;
        disabled.weight = 999;
        let mut priority = CustomPhrase::new("nihao", "年度 {year}");
        priority.weight = 998;
        engine
            .set_custom_phrases(vec![
                CustomPhrase::new("zz", "另一个编码"),
                CustomPhrase::new("nihao", "同权先到"),
                disabled,
                priority,
                CustomPhrase::new("nihao", "同权后到"),
                CustomPhrase::new("nihao", "年度 {year:04}"),
                CustomPhrase::new("nihaoz", "不应按前缀命中"),
            ])
            .unwrap();
        engine.set_input("nihao");
        let query = engine.query().unwrap();
        let items = &query.candidates.items;
        assert!(items[0].text.starts_with("年度 ") && !items[0].text.contains("{year}"));
        assert_eq!(engine.pin_target(&items[0]).unwrap().1, "年度 {year}");
        assert_eq!(
            (&items[1].text[..], &items[2].text[..]),
            ("同权先到", "同权后到")
        );
        assert_eq!(items[2].kind, CandidateKind::Custom(3));
        assert_eq!(
            items
                .iter()
                .filter(|c| matches!(c.kind, CandidateKind::Custom(_)))
                .count(),
            3
        );
        engine.set_custom_phrases(Vec::new()).unwrap();
        assert!(
            !engine
                .query()
                .unwrap()
                .candidates
                .items
                .iter()
                .any(|c| matches!(c.kind, CandidateKind::Custom(_)))
        );
    }

    #[test]
    fn custom_scheme_dictionary_beats_default_dictionary_on_abbreviated_pinyin() {
        let base = Dictionary::parse("你好\tni hao\t90000\n").unwrap();
        let scheme = Dictionary::parse("拟好\tni hao\t1\n").unwrap();
        let mut engine = Engine::new(base);
        engine.set_extra_dictionaries_with_scheme_tail(vec![scheme], 1);
        engine.set_input("nh");

        let query = engine.query().unwrap();
        assert_eq!(query.candidates.items[0].text, "拟好");
    }

    #[test]
    fn five_tier_ranking_orders_global_scheme_phrase_scheme_freq_and_base_with_dedup() {
        let base = Dictionary::parse("系统高\tni hao\t900000\n方案高\tni hao\t999999\n").unwrap();
        let scheme = Dictionary::parse("方案低\tni hao\t10\n方案高\tni hao\t50000\n").unwrap();
        let mut engine = Engine::new(base);
        engine.set_extra_dictionaries_with_scheme_tail(vec![scheme], 1);
        engine
            .set_custom_phrases(vec![
                CustomPhrase::new("nihao", "自定义"),
                CustomPhrase::new("nihao", "全局简"),
            ])
            .unwrap();
        engine.set_global_shortcodes(ShortcodeTable::parse_text("nihao\t全局简\n"));
        engine.set_shortcodes(ShortcodeTable::parse_text("nihao\t方案简\nnihao\t自定义\n"));
        engine.set_input("nihao");

        let query = engine.query().unwrap();
        let texts: Vec<&str> = query
            .candidates
            .items
            .iter()
            .map(|c| c.text.as_str())
            .collect();
        assert_eq!(
            &texts[..6],
            ["全局简", "方案简", "自定义", "方案高", "方案低", "系统高"]
        );
        assert_eq!(texts.iter().filter(|&&t| t == "全局简").count(), 1);
        assert_eq!(texts.iter().filter(|&&t| t == "方案高").count(), 1);
    }
}
