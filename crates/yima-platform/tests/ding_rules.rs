//! 用合成码表测试方案声明、大小码与会话切换，不依赖产品词库。
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use yima_core::{CodeInputMode, DingCategory, Engine};
use yima_dictionary::Dictionary;
use yima_platform::{CodeRules, code_schemes};

struct SchemeDir(PathBuf);

impl SchemeDir {
    fn new(id: &str, descriptor: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("yima-ding-{}-{stamp}", std::process::id()));
        let dir = root.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("scheme.toml"), descriptor).unwrap();
        fs::write(
            dir.join("table.tsv"),
            "甲\tbc\t5\n乙\tbca\t5\n丙\tbcaa\t5\n丁\tbcbe\t5\n",
        )
        .unwrap();
        Self(dir)
    }
}

impl Drop for SchemeDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

const YIMA_YI: &str = include_str!("../../../data/schemes/yima_yi/scheme.toml");

#[test]
fn parses_kind_alias_and_preserves_scheme_ding_defaults_on_partial_override() {
    for descriptor in [YIMA_YI.to_owned(), YIMA_YI.replace("type =", "kind =")] {
        let scheme = SchemeDir::new("yima_yi", &descriptor);
        let entry = code_schemes::from_dir(&scheme.0).unwrap();
        assert_eq!(entry.input_mode, CodeInputMode::DingSet);
        assert_eq!(entry.ding_rule.category, DingCategory::Hybrid);
        assert_eq!(entry.ding_rule.pattern, "AUBB");
        assert_eq!(entry.ding_rule.unique_auto_commit_len, 3);
        assert!(entry.toggle_ding_mode);
        let customized = entry.with_rules(CodeRules {
            no_conflict_top: Some(false),
            unique_auto_commit_len: Some(0),
            ding_major_keys: Some("bcd".to_owned()),
            ..CodeRules::default()
        });
        let rule = customized.ding_rule;
        assert!(!rule.no_conflict_top);
        assert_eq!(rule.major_keys, "bcd");
        assert_eq!(rule.minor_keys, "aeiou");
        assert_eq!(rule.category, DingCategory::Hybrid);
        assert_eq!(rule.pattern, "AUBB");
        assert_eq!(rule.unique_auto_commit_len, 0);
        assert!(!rule.forbid_minor_start);
    }
    let legacy_aux = SchemeDir::new("not_code", "kind = \"aux\"");
    assert!(code_schemes::from_dir(&legacy_aux.0).is_none());
}

#[test]
fn toggle_twice_preserves_personalized_rules_and_ignores_unsupported_modes() {
    let src = SchemeDir::new("yima_yi", YIMA_YI);
    let customized = code_schemes::from_dir(&src.0)
        .unwrap()
        .with_rules(CodeRules {
            ding_major_keys: Some("bcdr".to_owned()),
            ding_pattern: Some("AUBB".to_owned()),
            unique_auto_commit_len: Some(2),
            show_code: Some(true),
            ..CodeRules::default()
        });
    let mut engine = Engine::new(Dictionary::parse("你\tni\t1000\n").unwrap());
    assert!(engine.toggle_ding_42_fixed3().is_none());
    engine.set_code_scheme(Some(customized.load().unwrap()));
    engine.set_phonetic(false);
    let original = engine.code_scheme().unwrap().ding_rule.clone();
    assert_eq!(engine.toggle_ding_42_fixed3().unwrap().0, "fixed_3");
    engine.set_code_advanced_rules(
        CodeInputMode::DingSet,
        original.clone(),
        customized.empty_action,
    );
    assert_eq!(
        engine.code_scheme().unwrap().input_mode,
        CodeInputMode::Fixed3
    );
    assert_eq!(engine.toggle_ding_42_fixed3().unwrap().0, "ding_set");
    for _ in 0..50 {
        assert_eq!(engine.toggle_ding_42_fixed3().unwrap().0, "fixed_3");
        assert_eq!(engine.toggle_ding_42_fixed3().unwrap().0, "ding_set");
    }
    engine.push('b');
    assert!(
        engine.toggle_ding_42_fixed3().is_none(),
        "不得在组字时改规则"
    );
    engine.clear();
    assert_eq!(engine.code_scheme().unwrap().ding_rule, original);
    assert!(engine.code_scheme().unwrap().show_code);
    engine.set_phonetic(true);
    assert!(engine.toggle_ding_42_fixed3().is_none());

    let wubi = SchemeDir::new("wubi86", "type = \"code\"\nphrase_rule = \"wubi86\"");
    engine.set_code_scheme(Some(
        code_schemes::from_dir(&wubi.0).unwrap().load().unwrap(),
    ));
    engine.set_phonetic(false);
    assert!(engine.toggle_ding_42_fixed3().is_none());
    assert_eq!(
        engine.code_scheme().unwrap().input_mode,
        CodeInputMode::Auto
    );
}

#[test]
fn hybrid_classifies_aa_and_aaab_and_only_tops_at_the_invalid_slot() {
    let src = SchemeDir::new("yima_yi", YIMA_YI);
    let entry = code_schemes::from_dir(&src.0).unwrap();
    // bc 是 AA（大码+大码），bcbe 是 AAAB；第三位的大码不属于 AUBB。
    assert!(entry.ding_rule.allows(0, 'b'));
    assert!(entry.ding_rule.allows(1, 'c'));
    assert!(!entry.ding_rule.allows(2, 'b'));
    assert!(entry.ding_rule.allows(2, 'a'));
    assert!(entry.ding_rule.allows(3, 'e'));
    let mut engine = Engine::new(Dictionary::parse("你\tni\t1000\n").unwrap());
    engine.set_phonetic(false);
    engine.set_code_scheme(Some(entry.load().unwrap()));
    engine.push('b');
    assert!(!engine.code_tops('c'));
    engine.push('c');
    assert!(!engine.code_tops('a'));
    assert!(!engine.code_tops('b')); // 42 顶由独立路径分段
    assert!(engine.toggle_ding_42_fixed3().is_none());
    engine.clear();
    engine.toggle_ding_42_fixed3().unwrap();
    engine.push('b');
    engine.push('c');
    assert!(!engine.code_tops('b'));
    engine.push('a');
    assert!(engine.code_tops('b'));
}

const YIMA: &str = include_str!("../../../data/schemes/yima/scheme.toml");
const STANDARD_CODES: &str = "时\twj\t9\n显\twji\t9\n申\twjii\t9\n丫\twjiii\t9\n脱\thko\t9\n祝\thkou\t9\n竞\thkouu\t9\n悦\thkouuu\t9\n的\tdk\t9\n中\tvi\t9\n你\tja\t9\n忽\tjlru\t9\n一\ta\t9\n甲\tzei\t5\n乙\tzei\t4\n";

fn standard_engine(rules: CodeRules) -> Engine {
    let src = SchemeDir::new("yima", YIMA);
    fs::write(src.0.join("table.tsv"), STANDARD_CODES).unwrap();
    let scheme = code_schemes::from_dir(&src.0)
        .unwrap()
        .with_rules(rules)
        .load()
        .unwrap();
    let mut engine = Engine::new(Dictionary::parse("你\tni\t1000\n").unwrap());
    engine.set_phonetic(false);
    engine.set_code_scheme(Some(scheme));
    engine
}

fn type_keys(e: &mut Engine, keys: &str) {
    e.clear();
    for key in keys.chars() {
        e.push(key);
    }
}

#[test]
fn standard_yima_preset_keeps_explicit_legacy_pattern() {
    let e = standard_engine(CodeRules::default());
    let scheme = e.code_scheme().unwrap();
    assert!(scheme.standard_yima());
    assert_eq!(scheme.ding_rule.pattern, "AUB*");
    assert_eq!(scheme.ding_rule.category, DingCategory::TwoKey);
    assert_eq!(scheme.ding_rule.major_keys, "abcdfghjklmnpqstvwxyz");
    assert_eq!(scheme.ding_rule.minor_keys, "eruio");
    assert!(scheme.standard_yima_end("wjiii"));
    assert!(scheme.standard_yima_end("hkouuu"));
    assert!(!scheme.standard_yima_end("wjiiid"));
    assert!(!e.supports_ding_toggle());
    assert_eq!(
        yima_core::BUILTIN_DING_PRESETS
            .iter()
            .find(|p| p.id == "yima")
            .unwrap()
            .pattern,
        "AUB*"
    );
    for pattern in ["AUBU", "AUBB"] {
        let legacy = standard_engine(CodeRules {
            ding_pattern: Some(pattern.into()),
            ..CodeRules::default()
        });
        assert_eq!(legacy.code_scheme().unwrap().ding_rule.pattern, pattern);
        assert!(!legacy.code_scheme().unwrap().standard_yima());
    }
}

#[test]
fn standard_v20_keeps_five_and_six_keys_and_tops_only_exact_highlight() {
    let mut e = standard_engine(CodeRules::default());
    for (keys, expected) in [
        ("wj", "时"),
        ("wji", "显"),
        ("wjii", "申"),
        ("wjiii", "丫"),
        ("hkouuu", "悦"),
    ] {
        type_keys(&mut e, keys);
        assert!(e.code_tops('d'));
        assert!(!e.code_tops('i'));
        assert!(e.commit_unique_code().is_none(), "默认不抢先上屏 {keys}");
        let candidates = e.query().unwrap().candidates.items;
        let candidate = candidates.iter().find(|c| c.text == expected).unwrap();
        assert!(e.code_accepts_highlighted_top(candidate));
        if keys == "wjii" {
            let prefix = candidates.iter().find(|c| c.text == "丫").unwrap();
            assert!(!e.code_accepts_highlighted_top(prefix));
        }
        assert_eq!(e.commit(candidate), expected);
        e.push('d');
        assert_eq!(e.composition().text(), "d");
        e.push('k');
        assert_eq!(e.query().unwrap().candidates.items[0].text, "的");
    }
    let mut leaf = standard_engine(CodeRules {
        auto_commit: Some(true),
        ..CodeRules::default()
    });
    type_keys(&mut leaf, "wjii");
    assert!(
        leaf.commit_unique_code().is_none(),
        "四位精确唯一但还有后继"
    );
    type_keys(&mut leaf, "wjiii");
    assert_eq!(leaf.commit_unique_code().as_deref(), Some("丫"));
    type_keys(&mut leaf, "zei");
    assert!(leaf.commit_unique_code().is_none(), "重码叶节点不自动提交");
}

#[test]
fn standard_v20_handles_prefix_misses_minor_start_and_one_key_explicitly() {
    let mut e = standard_engine(CodeRules::default());
    assert!(e.standard_yima_passes_key('r'), "r 是小码");
    assert!(!e.standard_yima_passes_key('v'), "v 是大码");
    assert!(!e.standard_yima_passes_key('a'), "a 是大码");
    type_keys(&mut e, "a");
    assert!(!e.code_tops('b'), "一简不能隐式顶出");
    let one = e.query().unwrap().candidates.items[0].clone();
    assert_eq!(e.commit(&one), "一", "主动确认一简可上屏");
    type_keys(&mut e, "jl");
    assert!(!e.code_tops('d'), "jl 前缀还不能上屏");
    assert!(!e.code_tops('r'));
    type_keys(&mut e, "hh");
    assert!(!e.code_tops('d'), "空码不能上屏");
    type_keys(&mut e, "wjii");
    assert!(!e.code_tops('o'), "小码无续打候选也不能顶前词");
}

#[test]
fn rejects_invalid_merged_ding_rules() {
    let src = SchemeDir::new("yima_yi", YIMA_YI);
    let entry = code_schemes::from_dir(&src.0)
        .unwrap()
        .with_rules(CodeRules {
            ding_major_keys: Some("bacd".into()), // a 同时属于继承的小码
            ..CodeRules::default()
        });
    assert!(matches!(
        entry.load(),
        Err(yima_dictionary::DictionaryError::InvalidDingRule(_))
    ));
}

#[test]
fn built_in_preset_requires_table_and_loads_rules_from_packed_id() {
    let source = SchemeDir::new("yima", YIMA);
    let bundling = source.0.parent().unwrap().join("pack");
    fs::create_dir(&bundling).unwrap();
    assert!(code_schemes::list(None, Some(&bundling)).is_empty());
    yima_dictionary::CodeTable::parse(STANDARD_CODES)
        .unwrap()
        .write_qj(&bundling.join("yima.qj"), &yima_format::Metadata::default())
        .unwrap();
    let entries = code_schemes::list(None, Some(&bundling));
    assert_eq!(entries.len(), 1);
    let packaged = entries[0].load().unwrap();
    assert!(packaged.standard_yima());
    assert_eq!(packaged.ding_rule.pattern, "AUB*");
}

#[test]
fn easy_and_grand_split_four_keys_without_losing_the_third() {
    let easy = include_str!("../../../data/schemes/yima_easy/scheme.toml");
    for (id, descriptor, keys, next, whole, first, remaining) in [
        ("yima_easy", easy, "nsj", 'd', "种", "和", "jd"),
        ("yima_yi", YIMA_YI, "kdu", 'v', "得", "大", "uv"),
    ] {
        let src = SchemeDir::new(id, descriptor);
        fs::write(
            src.0.join("table.tsv"),
            "和\tns\t9\n种\tnsj\t9\n他\tjd\t9\n大\tkd\t9\n得\tkdu\t9\n有\tuv\t9\n",
        )
        .unwrap();
        let scheme = code_schemes::from_dir(&src.0)
            .unwrap()
            .with_rules(CodeRules {
                auto_commit: Some(false),
                ..CodeRules::default()
            })
            .load()
            .unwrap();
        let mut e = Engine::new(Dictionary::parse("你\tni\t1000\n").unwrap());
        e.set_phonetic(false);
        e.set_code_scheme(Some(scheme));
        type_keys(&mut e, keys);
        assert!(e.commit_unique_code().is_none(), "42 顶留三码手选");
        assert_eq!(e.query().unwrap().candidates.items[0].text, whole);
        assert!(e.commit_ding_42(';').is_none(), "分号不是第四个字母");
        assert_eq!(e.commit_ding_42(next).as_deref(), Some(first));
        assert_eq!(e.composition().text(), remaining);
        e.clear();
        if id == "yima_yi" {
            assert!(e.toggle_ding_42_fixed3().is_some());
            type_keys(&mut e, keys);
            assert!(e.commit_unique_code().is_none(), "禁用时三定不抢先上屏");
            assert!(e.commit_ding_42(next).is_none());
            assert!(e.code_tops(next));
            let exact = e.query().unwrap().candidates.items[0].clone();
            assert!(e.code_accepts_highlighted_top(&exact));
            assert_eq!(e.commit(&exact), whole);
            e.push(next);
            assert_eq!(e.composition().text(), "v");
        } else {
            assert!(e.toggle_ding_42_fixed3().is_none());
        }
    }
}

#[test]
fn delayed_top_does_not_guess_between_two_exact_words() {
    let src = SchemeDir::new("yima_yi", YIMA_YI);
    fs::write(
        src.0.join("table.tsv"),
        "大\tkd\t9\n甲\tkd\t8\n得\tkdu\t9\n",
    )
    .unwrap();
    let mut e = Engine::new(Dictionary::parse("你\tni\t1000\n").unwrap());
    e.set_code_scheme(Some(
        code_schemes::from_dir(&src.0).unwrap().load().unwrap(),
    ));
    e.set_phonetic(false);
    type_keys(&mut e, "kdu");
    assert!(e.commit_ding_42('v').is_none());
    assert_eq!(e.composition().text(), "kdu");
}

#[test]
fn grand_session_returns_to_toggled_mode_without_rewriting_config() {
    let src = SchemeDir::new("yima_yi", YIMA_YI);
    let bundle = src.0.parent().unwrap();
    let config_path = bundle.join("config.toml");
    fs::write(&config_path, "").unwrap();
    let grand = yima_platform::Config::set_scheme_pair(&config_path, "none", "yima_yi").unwrap();
    let pinyin = yima_platform::Config::set_scheme_pair(&config_path, "pinyin", "off").unwrap();
    let expected_file = fs::read(&config_path).unwrap();
    let mut e = Engine::new(Dictionary::parse("你\tni\t1000\n").unwrap());
    let mut slot = yima_platform::SchemeSlot::default();
    slot.apply(&mut e, &grand, None, Some(bundle));
    assert_eq!(e.code_scheme().unwrap().input_mode, CodeInputMode::DingSet);
    assert!(e.toggle_ding_42_fixed3().is_some());
    assert_eq!(e.code_scheme().unwrap().input_mode, CodeInputMode::Fixed3);
    slot.apply(&mut e, &pinyin, None, Some(bundle));
    assert!(e.code_scheme().is_none());
    slot.apply(&mut e, &grand, None, Some(bundle));
    assert_eq!(e.code_scheme().unwrap().input_mode, CodeInputMode::Fixed3);
    assert!(e.toggle_ding_42_fixed3().is_some());
    assert_eq!(e.code_scheme().unwrap().input_mode, CodeInputMode::DingSet);
    assert_eq!(fs::read(&config_path).unwrap(), expected_file);
}

#[test]
fn delayed_top_revalidates_protected_two_key_candidate_and_consumes_fourth_once() {
    let src = SchemeDir::new("yima_yi", YIMA_YI);
    fs::write(
        src.0.join("table.tsv"),
        "大\tkd\t9\n甲\tkd\t8\n得\tkdu\t9\n",
    )
    .unwrap();
    let mut e = Engine::new(Dictionary::parse("你\tni\t1000\n").unwrap());
    let load = || code_schemes::from_dir(&src.0).unwrap().load().unwrap();
    e.set_code_scheme(Some(load()));
    e.set_phonetic(false);

    type_keys(&mut e, "kd");
    let displayed = e.query().unwrap().candidates.items;
    let chosen = displayed
        .iter()
        .find(|candidate| candidate.text == "甲")
        .unwrap();
    let prefix = displayed
        .iter()
        .find(|candidate| candidate.text == "得")
        .unwrap();
    e.protect_ding_42_selection('u', true, Some(chosen));
    e.push('u');
    assert_eq!(
        e.commit_protected_ding_42('v', false).as_deref(),
        Some("甲")
    );
    assert_eq!(e.composition().text(), "uv");

    for (selected, navigated_after_third) in [(prefix, false), (chosen, true)] {
        type_keys(&mut e, "kd");
        e.protect_ding_42_selection('u', true, Some(selected));
        e.push('u');
        assert!(
            e.commit_protected_ding_42('v', navigated_after_third)
                .is_none()
        );
        assert_eq!(e.composition().text(), "kdu");
    }

    type_keys(&mut e, "kd");
    e.protect_ding_42_selection('u', true, Some(chosen));
    e.push('u');
    let mut other = yima_core::EngineSession::default();
    e.swap_session(&mut other);
    e.swap_session(&mut other);
    assert!(
        e.commit_ding_42('v').is_none(),
        "切回旧窗口不能复用明示选择"
    );

    type_keys(&mut e, "kd");
    e.protect_ding_42_selection('u', true, Some(chosen));
    e.push('u');
    e.move_cursor_left();
    e.move_cursor_end();
    assert!(
        e.commit_ding_42('v').is_none(),
        "移动光标后不能复用明示选择"
    );

    type_keys(&mut e, "kd");
    e.protect_ding_42_selection('u', true, Some(chosen));
    e.push('u');
    e.set_code_scheme(Some(load()));
    assert!(
        e.commit_ding_42('v').is_none(),
        "重挂码表后不能复用明示选择"
    );
}

#[test]
fn easy_word_channel_is_off_without_a_validated_separate_table() {
    let easy = include_str!("../../../data/schemes/yima_easy/scheme.toml");
    let src = SchemeDir::new("yima_easy", easy);
    fs::write(
        src.0.join("table.tsv"),
        "甲乙\tabc;d\t9\n和\tab\t8\n丙\tabc\t7\n",
    )
    .unwrap();
    let mut e = Engine::new(Dictionary::parse("你\tni\t1000\n").unwrap());
    e.set_phonetic(false);
    let easy = code_schemes::from_dir(&src.0).unwrap();
    for rules in [
        CodeRules::default(),
        CodeRules {
            mode: Some("fixed_3".to_owned()),
            ..CodeRules::default()
        },
    ] {
        e.set_code_scheme(Some(easy.clone().with_rules(rules).load().unwrap()));
        assert!(e.code_scheme().unwrap().table.has_extra_key(';'));
        type_keys(&mut e, "abc");
        assert!(!e.code_accepts_extra_key(';'));
        assert!(e.commit_ding_42(';').is_none());
        assert_eq!(e.composition().text(), "abc");
        e.clear();
    }
}

#[test]
fn shape_list_and_loader_share_visibility_alias_order_and_user_override() {
    let scratch = SchemeDir::new("fixture-shape", "type = \"code\"");
    let root = scratch.0.parent().unwrap();
    let bundled = root.join("bundled");
    let user = root.join("user");
    let schemes = user.join("schemes");
    fs::create_dir_all(&bundled).unwrap();
    fs::create_dir_all(&schemes).unwrap();
    for (base, id, label) in [
        (&bundled, "second", "随包二"),
        (&schemes, "second", "用户二"),
        (&schemes, "real", "实际目录"),
        (&schemes, "hidden", "不显示"),
    ] {
        let dir = base.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("scheme.toml"),
            format!("type = \"code\"\nname = \"{label}\""),
        )
        .unwrap();
        fs::write(dir.join("table.tsv"), "字\tabc\t1\n").unwrap();
    }
    fs::write(
        schemes.join("schemes.toml"),
        r#"
[[scheme]]
id = "missing"
name = "无表"
type = "code"
order = -10

[[scheme]]
id = "alias"
path = "real"
name = "显示别名"
type = "code"
order = 1

[[scheme]]
id = "second"
type = "code"
order = 2

[[scheme]]
id = "hidden"
type = "code"
visible = false
"#,
    )
    .unwrap();
    let available = code_schemes::list(Some(&user), Some(&bundled));
    assert_eq!(
        available
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        ["alias", "second", "real"]
    );
    assert_eq!(available[0].label, "显示别名");
    assert_eq!(available[0].table, schemes.join("real/table.tsv"));
    assert_eq!(available[1].label, "用户二");
    assert_eq!(available[1].table, schemes.join("second/table.tsv"));
    for id in ["hidden", "missing"] {
        assert!(code_schemes::find(id, Some(&user), Some(&bundled)).is_none());
    }
    assert_eq!(
        code_schemes::find("alias", Some(&user), Some(&bundled)).unwrap(),
        available[0]
    );
}

/// 只供源码评估：输入经 tools/eval/check_topup_source.py 核对的本地作者站试打快照。
#[test]
#[ignore = "requires the local checksum-verified V20 trial snapshot (not shipped)"]
fn author_v20_trial_all_unique_four_key_prefixes_continue_in_core() {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fmt::Write;

    let path = std::env::var_os("YIMA_V20_TRIAL_JSON").expect("set YIMA_V20_TRIAL_JSON");
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(rows.len(), 8_248);
    let mut four = BTreeMap::<&str, BTreeSet<&str>>::new();
    let mut long = BTreeMap::<&str, Vec<(&str, &str)>>::new();
    let mut tsv = String::new();
    for row in &rows {
        let code = row["key"].as_str().unwrap();
        let text = row["name"].as_str().unwrap();
        assert!(code.bytes().all(|b| b.is_ascii_lowercase()));
        assert!(!text.chars().any(char::is_control));
        writeln!(tsv, "{text}\t{code}\t1").unwrap();
        match code.len() {
            4 => {
                four.entry(code).or_default().insert(text);
            }
            5 | 6 => {
                long.entry(&code[..4]).or_default().push((code, text));
            }
            2 | 3 => {}
            _ => panic!("unexpected code length: {code}"),
        }
    }
    assert_eq!(long.values().map(Vec::len).sum::<usize>(), 2_390);
    let src = SchemeDir::new("yima", YIMA);
    fs::write(src.0.join("table.tsv"), tsv).unwrap();
    let table = code_schemes::from_dir(&src.0)
        .unwrap()
        .with_rules(CodeRules {
            auto_commit: Some(true),
            ..CodeRules::default()
        })
        .load()
        .unwrap();
    let mut engine = Engine::new(Dictionary::parse("你\tni\t1000\n").unwrap());
    engine.set_code_scheme(Some(table));
    engine.set_phonetic(false);
    let mut tested = 0;
    for (prefix, names) in four {
        let Some(suffixes) = long.get(prefix).filter(|_| names.len() == 1) else {
            continue;
        };
        tested += 1;
        for &(full, text) in suffixes {
            type_keys(&mut engine, prefix);
            assert!(
                engine.commit_unique_code().is_none(),
                "four-key exact code still has a continuation",
            );
            for key in full[4..].chars() {
                assert!(!engine.code_tops(key), "premature split: {full}");
                engine.push(key);
            }
            assert_eq!(engine.composition().text(), full);
            assert!(
                engine
                    .query()
                    .unwrap()
                    .candidates
                    .items
                    .iter()
                    .any(|candidate| candidate.text == text),
                "continuation candidate lost: {full}"
            );
        }
    }
    assert_eq!(tested, 1_314);
}
