//! 单字辅码索引与词尾筛选，不依赖随包大词库。

use std::fs;
use std::sync::Arc;

use yima_core::{AuxCodeMode, Engine, ShuangpinScheme};
use yima_dictionary::{AuxCodeTable, Dictionary, import_character_aux_code_table};

fn engine(words: &str, codes: &str) -> Engine {
    let mut engine = Engine::new(Dictionary::parse(words).unwrap());
    engine.set_aux_enabled(true);
    engine.set_aux_codes(vec![Arc::new(AuxCodeTable::parse(codes).unwrap())]);
    engine
}

fn push(engine: &mut Engine, text: &str) {
    for ch in text.chars() {
        engine.push(ch);
    }
}

fn candidates(engine: &Engine) -> Vec<String> {
    engine
        .query()
        .unwrap()
        .candidates
        .items
        .into_iter()
        .map(|candidate| candidate.text)
        .collect()
}

#[test]
fn trigger_filters_word_tail_and_respects_original_order_and_recovery() {
    let mut e = engine(
        "力\tli\t1000\n利\tli\t200\n权\tquan\t600\n权利\tquan li\t1000\n权力\tquan li\t900\n全力\tquan li\t800\n争权利\tzheng quan li\t300\n争权力\tzheng quan li\t150\n",
        "利\tp\n利\tpq\n力\tz\n权\th\n权力\tp\n",
    );
    for (keys, code, expected) in [
        ("li", 'p', &["利"][..]),
        ("quanli", 'p', &["权利"][..]),
        ("quanli", 'z', &["权力", "全力"][..]),
        ("zhengquanli", 'p', &["争权利"][..]),
    ] {
        e.clear();
        push(&mut e, keys);
        let before = candidates(&e);
        assert!(e.aux_trigger(';'));
        e.enter_aux();
        assert!(e.push_aux_code(code));
        assert_eq!(candidates(&e), expected);
        assert!(e.push_aux_code('x'));
        assert!(candidates(&e).is_empty());
        e.backspace(false);
        assert_eq!(candidates(&e), expected);
        e.clear_aux();
        assert_eq!(candidates(&e), before);
    }
    e.clear();
    push(&mut e, "quanli");
    e.set_aux_code_key('=', ('[', ']'));
    assert!(!e.aux_trigger(';'));
    assert!(e.aux_trigger('='));
    e.enter_aux();
    assert!(e.push_aux_code('z'));
    e.set_blocked_words(vec!["权力".to_owned()]);
    assert_eq!(candidates(&e), ["全力"]);
    e.set_shuangpin(Some(ShuangpinScheme::Xiaohe));
    assert!(!e.in_aux());
}

#[test]
fn strict_filter_can_recall_candidate_after_the_original_display_limit() {
    let mut words = "甲贝\tjia bei\t1\n".to_owned();
    for (index, cp) in (0x4e00..0x5100).enumerate() {
        let ch = char::from_u32(cp).unwrap();
        words.push_str(&format!("甲{ch}\tjia bei\t{}\n", index + 50));
    }
    let mut e = engine(&words, "贝\tp\n");
    push(&mut e, "jia'bei");
    assert!(!candidates(&e).iter().any(|word| word == "甲贝"));
    e.enter_aux();
    assert!(e.push_aux_code('p'));
    assert_eq!(candidates(&e), ["甲贝"]);
}

#[test]
fn gather_key_must_resolve_one_character_and_leave_empty_slash_to_symbols() {
    let mut e = engine("你\tni\t900\n拟\tni\t100\n", "你\trf\n拟\trg\n");
    e.set_shuangpin(Some(ShuangpinScheme::Xiaohe));
    e.set_aux_mode(AuxCodeMode::Direct);
    e.set_aux_gather_key('=', ('[', ']'));
    assert!(!e.takes_aux_gather('/'));
    assert!(!e.takes_aux_gather('='));
    push(&mut e, "nirf");
    assert_eq!(e.query().unwrap().syllable_aux, vec![Some("rf".to_owned())]);
    assert!(e.takes_aux_gather('='));
    assert!(!e.takes_aux_gather('/'));
    push(&mut e, "=");
    assert_eq!(candidates(&e), ["你"]);
    e.clear();
    push(&mut e, "nirx");
    assert!(!e.takes_aux_gather('='));
    e.set_aux_codes(vec![Arc::new(
        AuxCodeTable::parse("你\trf\n拟\trf\n").unwrap(),
    )]);
    e.clear();
    push(&mut e, "nirf");
    assert!(!e.takes_aux_gather('='));
}

#[test]
fn character_import_keeps_polyphonic_and_alternative_codes_not_phrase_rows() {
    let root = std::env::temp_dir().join(format!("yima-aux-tail-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let source = root.join("sample.tsv");
    fs::write(
        &source,
        "\u{feff}坏行\n利\tli;p\n利\tp\n利\tpq\n行\txing;df hang/ru\n词组\tabc\n无\t1234\n空\t\n",
    )
    .unwrap();
    let done = import_character_aux_code_table(&source, &root.join("build")).unwrap();
    assert_eq!(done.report.characters, 2);
    assert_eq!(done.report.character_codes, 4);
    assert_eq!(done.report.duplicate_entries, 1);
    assert_eq!(done.report.non_character_entries, 1);
    let table = AuxCodeTable::open(&done.path).unwrap();
    assert_eq!(table.codes_of("利").collect::<Vec<_>>(), ["p", "pq"]);
    assert_eq!(table.codes_of("行").collect::<Vec<_>>(), ["df", "ru"]);
    assert_eq!(table.codes_of("词组").count(), 0);
    fs::remove_dir_all(root).unwrap();
}

/// 实表复评：按键串先汇总高频重码组，再对各组前十个有尾码的词比较。
#[test]
#[ignore = "requires release dictionary and stroke code table; use YIMA_AUX_EVAL_DATA"]
fn real_table_recall_comparison() {
    use std::collections::HashMap;
    let data = std::env::var_os("YIMA_AUX_EVAL_DATA").expect("set YIMA_AUX_EVAL_DATA");
    let data = std::path::PathBuf::from(data);
    let table = Arc::new(AuxCodeTable::open(&data.join("codes/stroke.qj")).unwrap());
    let size = std::env::var("YIMA_AUX_EVAL_GROUPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(100usize);
    for direct in [false, true] {
        let dict = Dictionary::open_qj(&data.join("dict.qj")).unwrap();
        type AuxGroups = HashMap<(usize, String), Vec<(String, char, u32)>>;
        let mut groups = AuxGroups::new();
        for hit in dict.entries() {
            let n = hit.text.chars().count();
            let Some(ch) = hit.text.chars().next_back() else {
                continue;
            };
            let mut utf8 = [0; 4];
            let Some(code) = table
                .codes_of(ch.encode_utf8(&mut utf8))
                .next()
                .and_then(|code| code.chars().next())
            else {
                continue;
            };
            if hit.syllables().count() != n {
                continue;
            }
            let keys = if direct {
                let mut keys = String::new();
                for syllable in hit.syllables() {
                    let Some(pair) = ShuangpinScheme::Xiaohe.encode(syllable) else {
                        keys.clear();
                        break;
                    };
                    keys.extend(pair);
                }
                keys
            } else {
                hit.syllables().collect::<String>()
            };
            if !keys.is_empty() {
                groups.entry((n.min(3), keys)).or_default().push((
                    hit.text.to_owned(),
                    code,
                    hit.frequency,
                ));
            }
        }
        let mut e = Engine::new(dict);
        e.set_aux_enabled(true);
        e.set_aux_codes(vec![table.clone()]);
        if direct {
            e.set_shuangpin(Some(ShuangpinScheme::Xiaohe));
            e.set_aux_mode(AuxCodeMode::Direct);
        }
        for tier in 1..=3 {
            let mut selected: Vec<_> = groups
                .iter()
                .filter(|((bucket, _), words)| *bucket == tier && words.len() >= 2)
                .collect();
            selected.sort_by_key(|((_, keys), words)| {
                (
                    std::cmp::Reverse(words.iter().map(|word| u64::from(word.2)).sum::<u64>()),
                    keys.as_str(),
                )
            });
            let mut sums = [0i64; 8];
            for ((_, keys), words) in selected.into_iter().take(size) {
                e.clear();
                push(&mut e, keys);
                let before = e
                    .query()
                    .ok()
                    .map(|q| q.candidates.items)
                    .unwrap_or_default();
                let mut words = words.clone();
                words.sort_by_key(|(word, _, freq)| (std::cmp::Reverse(*freq), word.clone()));
                let mut seen = std::collections::HashSet::new();
                for (word, code, _) in words
                    .into_iter()
                    .filter(|(w, _, _)| seen.insert(w.clone()))
                    .take(10)
                {
                    e.clear();
                    push(&mut e, keys);
                    if direct {
                        e.push(code);
                    } else {
                        e.enter_aux();
                        e.push_aux_code(code);
                    }
                    let after = e
                        .query()
                        .ok()
                        .map(|q| q.candidates.items)
                        .unwrap_or_default();
                    let a = before.iter().position(|candidate| candidate.text == word);
                    let b = after.iter().position(|candidate| candidate.text == word);
                    sums[0] += 1;
                    sums[1] += i64::from(a == Some(0));
                    sums[2] += i64::from(b == Some(0));
                    sums[3] += i64::from(a.is_some_and(|rank| rank < 9));
                    sums[4] += i64::from(b.is_some_and(|rank| rank < 9));
                    sums[5] += i64::from(a.is_none());
                    sums[6] += i64::from(b.is_none());
                    if let (Some(a), Some(b)) = (a, b) {
                        // 每页九词，翻一次一键；全拼另计一个引导键。
                        sums[7] += (a / 9) as i64 - (b / 9) as i64 - if direct { 1 } else { 2 };
                    }
                }
            }
            println!(
                "mode={} tier={tier} targets={} top1={}→{} first_page={}→{} missing={}→{} net_saved_keys_for_shared={}",
                if direct { "xiaohe" } else { "full_pinyin" },
                sums[0],
                sums[1],
                sums[2],
                sums[3],
                sums[4],
                sums[5],
                sums[6],
                sums[7]
            );
        }
    }
}

#[test]
fn filter_does_not_follow_session_focus_and_privacy_boundary() {
    use yima_core::EngineSession;

    let mut e = engine(
        "权利\tquan li\t1000\n权力\tquan li\t900\n",
        "利\tp\n力\tz\n",
    );
    let mut first_window = EngineSession::default();
    let mut second_window = EngineSession::default();
    e.swap_session(&mut first_window);
    push(&mut e, "quanli");
    let original = candidates(&e);
    e.enter_aux();
    assert!(e.push_aux_code('p'));
    assert_eq!(candidates(&e), ["权利"]);
    e.note_page_turn();
    assert_eq!(candidates(&e), ["权利"]);

    e.swap_session(&mut first_window);
    e.swap_session(&mut second_window);
    assert!(!e.in_aux());
    push(&mut e, "quanli");
    assert_eq!(candidates(&e), original);
    e.swap_session(&mut second_window);
    e.swap_session(&mut first_window);
    assert!(!e.in_aux());
    assert_eq!(candidates(&e), original);

    e.enter_aux();
    assert!(e.push_aux_code('p'));
    e.set_private(true);
    assert!(!e.in_aux());
    e.enter_aux();
    assert!(e.push_aux_code('z'));
    e.set_private(false);
    assert!(!e.in_aux());
    assert_eq!(candidates(&e), original);

    e.enter_aux();
    assert!(e.push_aux_code('p'));
    e.discard_input();
    assert!(!e.in_aux());
}

#[test]
fn full_pinyin_aliases_are_independent_and_keep_canonical_umlaut() {
    let mut e = engine(
        "去\tqu\t1000\n略\tlve\t900\n女\tnv\t800\n滚\tgun\t700\n贵\tgui\t600\n九\tjiu\t500\n",
        "去\th\n",
    );
    let uses = |engine: &mut Engine, text: &str, canonical: &str| {
        engine.clear();
        push(engine, text);
        engine.query().ok().is_some_and(|query| {
            query.segmentations.iter().any(|segmentation| {
                segmentation.syllables.len() == 1
                    && segmentation.syllables[0].complete
                    && segmentation.syllables[0].pattern().text == canonical
                    && query.tail.is_empty()
            })
        })
    };
    assert!(uses(&mut e, "qv", "qu"));
    assert!(uses(&mut e, "lue", "lve"));
    assert!(!uses(&mut e, "guen", "gun"));
    e.set_uv_equivalence(false);
    assert!(!uses(&mut e, "qv", "qu"));
    assert!(!uses(&mut e, "lue", "lve"));
    assert!(uses(&mut e, "qu", "qu"));
    assert!(uses(&mut e, "nü", "nv"));
    assert!(uses(&mut e, "nve", "nve"));
    assert!(uses(&mut e, "lv", "lv"));
    e.set_tolerant_spelling(true);
    assert!(!uses(&mut e, "qv", "qu"));
    for (alternate, canonical) in [("guen", "gun"), ("guei", "gui"), ("jiou", "jiu")] {
        assert!(uses(&mut e, alternate, canonical), "{alternate}");
        assert!(uses(&mut e, canonical, canonical), "{canonical}");
    }
    e.clear();
    push(&mut e, "guen'qu");
    let query = e.query().unwrap();
    let candidate = query
        .candidates
        .items
        .iter()
        .find(|candidate| candidate.text == "滚")
        .unwrap();
    let _ = e.commit(candidate);
    assert_eq!(e.composition().scope().trim_start_matches('\''), "qu");
    e.set_uv_equivalence(true);
    e.set_tolerant_spelling(false);
    assert!(uses(&mut e, "qv", "qu"));
    assert!(!uses(&mut e, "guen", "gun"));
}

#[test]
fn rime_tolerant_alias_works_inside_phrase_and_consumes_only_the_selected_syllable() {
    use yima_platform::{Config, apply_spelling_rules};
    let mut e = engine(
        "滚	gun	80
去	qu	20
",
        "滚	ab
去	cd
",
    );
    let mut config = Config::default();
    config.general.spelling_correction = false;
    config.tolerant_spelling_rules.enabled = true;
    config.tolerant_spelling_rules.rules = r#"
speller:
  algebra:
    # ===== 自动纠错 =====
    - derive/^qu$/qxz/
    # ===== 容错拼写 =====
    - 'derive/^gun$/gzzz/' # 输入别名
"#
    .to_owned();

    let uses = |e: &mut Engine, raw: &str| {
        e.clear();
        push(e, raw);
        e.query().ok().is_some_and(|q| {
            q.tail.is_empty()
                && q.segmentations.iter().any(|s| {
                    s.syllables
                        .iter()
                        .map(|syllable| syllable.pattern().text)
                        .eq(["gun", "qu"])
                })
        })
    };
    apply_spelling_rules(&mut e, &config);
    assert!(!uses(&mut e, "gzzzqu"));
    config.general.tolerant_spelling = true;
    apply_spelling_rules(&mut e, &config);
    assert!(uses(&mut e, "gzzzqu"));
    assert!(uses(&mut e, "gzzz'qu"));
    assert!(!uses(&mut e, "gzzzqxz"));
    assert!(uses(&mut e, "gunqu"));
    assert!(uses(&mut e, "guenqu"));
    assert!(uses(&mut e, "gzzzqu"));
    let q = e.query().unwrap();
    let rolling = q
        .candidates
        .items
        .iter()
        .find(|item| item.text == "滚")
        .unwrap();
    let _ = e.commit(rolling);
    assert_eq!(e.composition().scope(), "qu");
    config.tolerant_spelling_rules.enabled = false;
    apply_spelling_rules(&mut e, &config);
    assert!(!uses(&mut e, "gzzzqu"));
    assert!(uses(&mut e, "guenqu"));
}
