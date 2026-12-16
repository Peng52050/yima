//! Owner-provided built-ins exercised through the same data loader and core used by the desktop IME.

use std::fs;
use std::path::PathBuf;

use yima_core::{CodeInputMode, Engine};
use yima_dictionary::{CodeTable, Dictionary};
use yima_platform::{
    CodeRules,
    code_schemes::{self, SingleTable},
};

#[path = "../src/test_support.rs"]
mod scratch;
use scratch::Scratch;

fn shipped() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/schemes")
}

fn exact(table: &CodeTable, code: &str) -> Vec<String> {
    table
        .lookup(code, 64)
        .into_iter()
        .filter(|hit| hit.exact)
        .map(|hit| hit.text.to_owned())
        .collect()
}

#[test]
fn all_five_owner_tables_load_and_keep_counts_and_layouts() {
    let root = shipped();
    for (id, count) in [
        ("yima", 8248),
        ("yima_easy", 8781),
        ("yima_easy_fixed3", 8781),
        ("yima_yi", 8906),
    ] {
        let entry = code_schemes::find(id, None, Some(&root)).unwrap();
        let scheme = entry.load().unwrap();
        assert_eq!(scheme.table.codes_with_lines().count(), count, "{id}");
    }
    let v20 = code_schemes::find("yima", None, Some(&root))
        .unwrap()
        .load()
        .unwrap();
    for (code, word) in [
        ("wj", "时"),
        ("wji", "显"),
        ("wjii", "申"),
        ("wjiii", "丫"),
        ("hkouuu", "悦"),
    ] {
        assert!(exact(&v20.table, code).contains(&word.to_owned()));
    }
    assert!(exact(&v20.table, "a").is_empty());
    assert!(!v20.table.has_extra_key('_'));
    let easy = code_schemes::find("yima_easy", None, Some(&root))
        .unwrap()
        .load()
        .unwrap();
    let fixed = code_schemes::find("yima_easy_fixed3", None, Some(&root))
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(fixed.input_mode, CodeInputMode::Fixed3);
    for code in ["ns", "nsj", "jd"] {
        assert_eq!(exact(&easy.table, code), exact(&fixed.table, code));
    }
    let codes = easy
        .table
        .codes_with_lines()
        .map(|(_, code)| code)
        .collect::<std::collections::BTreeSet<_>>();
    assert!(
        codes
            .into_iter()
            .any(|key| exact(&easy.table, key) != exact(&fixed.table, key))
    );
    let grand = code_schemes::find("yima_yi", None, Some(&root))
        .unwrap()
        .with_rules(CodeRules {
            mode: Some("fixed_3".to_owned()),
            ..Default::default()
        })
        .load()
        .unwrap();
    assert_eq!(grand.input_mode, CodeInputMode::Fixed3);
    assert_eq!(grand.table.codes_with_lines().count(), 8932);
    assert_eq!(
        grand
            .table
            .codes_with_lines()
            .filter(|(_, key)| key.len() == 1)
            .count(),
        26
    );
    assert_eq!(exact(&grand.table, "a"), ["去"]);
}

#[test]
fn replacement_validation_mode_switch_reload_and_factory_restore() {
    let scratch = Scratch::new("owner-single-tables");
    let root = shipped();
    let user = &scratch.0;
    let table = user.join("pick.txt");
    fs::write(&table, "大\tkd\n脚\tva\n").unwrap();
    let mode = SingleTable::Primary;
    let (replacement, count) = mode.preview("yima_yi", &table).unwrap();
    assert_eq!(count, 2);
    mode.install(user, "yima_yi", &replacement).unwrap();
    let (text, count) = {
        fs::write(&table, "a 去\r\nkd 大\r\nkdv 筲\r\n").unwrap();
        SingleTable::Fixed3.preview("yima_yi", &table).unwrap()
    };
    assert_eq!(count, 3);
    SingleTable::Fixed3.install(user, "yima_yi", &text).unwrap();
    let before = code_schemes::single_table_snapshot(user);
    assert_eq!(before.len(), 2);
    assert!(mode.install(user, "yima_yi", "坏词\txyz\n").is_err());
    assert!(mode.install(user, "yima_yi", "坏\ta\n").is_err());
    assert_eq!(before, code_schemes::single_table_snapshot(user));
    let load = || {
        code_schemes::find("yima_yi", Some(user), Some(&root))
            .unwrap()
            .load()
            .unwrap()
    };
    let mut engine = Engine::new(Dictionary::parse("你\tni\t1\n").unwrap());
    engine.set_code_scheme(Some(load()));
    engine.set_phonetic(false);
    assert!(exact(engine.code_table().unwrap(), "a").is_empty());
    for c in "kdv".chars() {
        engine.push(c);
    }
    assert_eq!(engine.commit_ding_42('a').as_deref(), Some("大"));
    assert_eq!(engine.composition().text(), "va");
    engine.clear();
    engine.toggle_ding_42_fixed3().unwrap();
    assert_eq!(exact(engine.code_table().unwrap(), "a"), ["去"]);
    assert_eq!(exact(engine.code_table().unwrap(), "kdv"), ["筲"]);
    engine.toggle_ding_42_fixed3().unwrap();
    assert!(exact(engine.code_table().unwrap(), "kdv").is_empty());

    mode.restore_factory(user, "yima_yi").unwrap();
    assert_eq!(load().table.codes_with_lines().count(), 8906);
    let after = code_schemes::single_table_snapshot(user);
    assert_eq!(after.len(), 1);
    assert!(user.join("single-codes/yima_yi.previous").is_file());
    assert!(after[0].0.ends_with("yima_yi-fixed3.tsv"));
    fs::write(&after[0].0, "invalid file").unwrap();
    engine.set_code_scheme(Some(load()));
    engine.toggle_ding_42_fixed3().unwrap();
    assert_eq!(
        engine.code_table().unwrap().codes_with_lines().count(),
        8932
    );
    assert_eq!(exact(engine.code_table().unwrap(), "uv"), ["散"]);
}

#[test]
fn preserves_owner_row_order_and_excludes_v20_words_on_reimport() {
    let scratch = Scratch::new("owner-single-import");
    let input = scratch.0.join("input.txt");
    fs::write(&input, "所以\ta_\r\n显\twji\r\n时\twj\r\n").unwrap();
    let (rows, count) = SingleTable::Primary.preview("yima", &input).unwrap();
    assert_eq!(count, 2);
    assert!(!rows.contains("所以"));
    fs::write(&input, "乙\tdki\tdk\n甲\tdki\tdk\n").unwrap();
    let (rows, count) = SingleTable::Primary.preview("yima_easy", &input).unwrap();
    assert_eq!(count, 4);
    assert_eq!(
        exact(&CodeTable::parse(&rows).unwrap(), "dki"),
        ["乙", "甲"]
    );
}

#[test]
fn platform_slot_activates_a_new_default_and_invalidates_cached_tables() {
    let scratch = Scratch::new("owner-single-slot");
    let config_path = scratch.0.join("config.toml");
    fs::write(&config_path, "").unwrap();
    let config = yima_platform::Config::set_scheme_pair(&config_path, "none", "yima_yi")
        .expect("default shape");
    let root = shipped();
    let mut slot = yima_platform::SchemeSlot::default();
    let mut engine = Engine::new(Dictionary::parse("你\tni\t1\n").unwrap());
    let user = &scratch.0;
    slot.apply(&mut engine, &config, Some(user), Some(&root));
    assert_eq!(exact(engine.code_table().unwrap(), "kd"), ["大"]);
    SingleTable::Primary
        .install(user, "yima_yi", "甲\tkd\n")
        .unwrap();
    slot.apply(&mut engine, &config, Some(user), Some(&root));
    assert_eq!(exact(engine.code_table().unwrap(), "kd"), ["甲"]);
    SingleTable::Fixed3
        .install(user, "yima_yi", "乙\ta\n")
        .unwrap();
    slot.apply(&mut engine, &config, Some(user), Some(&root));
    engine.toggle_ding_42_fixed3().unwrap();
    assert_eq!(exact(engine.code_table().unwrap(), "a"), ["乙"]);
    engine.toggle_ding_42_fixed3().unwrap();
    assert_eq!(exact(engine.code_table().unwrap(), "kd"), ["甲"]);
    SingleTable::Primary
        .restore_factory(user, "yima_yi")
        .unwrap();
    slot.apply(&mut engine, &config, Some(user), Some(&root));
    assert_eq!(exact(engine.code_table().unwrap(), "kd"), ["大"]);
}

#[test]
fn official_grand_examples_use_the_attachment_not_the_site_tryout() {
    let root = shipped();
    let grand = code_schemes::find("yima_yi", None, Some(&root))
        .unwrap()
        .with_rules(CodeRules {
            auto_commit: Some(false),
            ..Default::default()
        });
    let mut engine = Engine::new(Dictionary::parse("你\tni\t1\n").unwrap());
    engine.set_code_scheme(Some(grand.load().unwrap()));
    engine.set_phonetic(false);
    for key in "kdv".chars() {
        engine.push(key);
    }
    assert_eq!(engine.commit_ding_42('a').as_deref(), Some("大"));
    assert_eq!(engine.composition().text(), "va");
    assert_eq!(exact(engine.code_table().unwrap(), "va"), ["脚"]);

    engine.clear();
    engine.toggle_ding_42_fixed3().unwrap();
    for key in "kdv".chars() {
        engine.push(key);
    }
    assert!(engine.code_tops('a'));
    let selected = engine.query().unwrap().candidates.items[0].clone();
    assert!(engine.code_accepts_highlighted_top(&selected));
    assert_eq!(engine.commit(&selected), "筲");
    engine.push('a');
    assert_eq!(engine.composition().text(), "a");
    assert_eq!(exact(engine.code_table().unwrap(), "a"), ["去"]);
}

#[test]
fn owner_v20_does_not_commit_a_unique_four_key_prefix_of_a_longer_code() {
    use std::collections::{BTreeMap, BTreeSet};
    let root = shipped();
    let entry = code_schemes::find("yima", None, Some(&root))
        .unwrap()
        .with_rules(CodeRules {
            auto_commit: Some(true),
            ..Default::default()
        });
    let source = fs::read_to_string(&entry.table).unwrap();
    let mut by_code = BTreeMap::<&str, Vec<&str>>::new();
    for line in source.lines() {
        let mut fields = line.split('\t');
        let word = fields.next().unwrap();
        let code = fields.next().unwrap();
        by_code.entry(code).or_default().push(word);
    }
    let mut engine = Engine::new(Dictionary::parse("你\tni\t1\n").unwrap());
    engine.set_code_scheme(Some(entry.load().unwrap()));
    engine.set_phonetic(false);
    let mut checked = BTreeSet::new();
    let mut long_codes = 0;
    let mut long_mappings = 0;
    for (&code, choices) in &by_code {
        if code.len() < 5
            || !by_code
                .get(&code[..4])
                .is_some_and(|words| words.len() == 1)
        {
            continue;
        }
        checked.insert(&code[..4]);
        long_codes += 1;
        long_mappings += choices.len();
        engine.clear();
        for key in code[..4].chars() {
            engine.push(key);
        }
        assert!(engine.commit_unique_code().is_none(), "{code}");
        for key in code[4..].chars() {
            assert!(!engine.code_tops(key), "{code}");
            engine.push(key);
        }
        assert_eq!(engine.composition().text(), code);
        let hit = engine.query().unwrap();
        for word in choices {
            assert!(
                hit.candidates
                    .items
                    .iter()
                    .any(|candidate| candidate.text == *word),
                "{code}"
            );
        }
    }
    assert_eq!(checked.len(), 1308);
    assert_eq!(long_codes, 2238);
    assert_eq!(long_mappings, 2384);
}

#[test]
fn shipped_catalog_orders_defaults_but_user_manifest_can_rename_and_hide() {
    let root = shipped();
    let ids = code_schemes::list(None, Some(&root))
        .into_iter()
        .map(|entry| entry.id)
        .collect::<Vec<_>>();
    assert_eq!(ids, ["yima", "yima_easy", "yima_easy_fixed3", "yima_yi"]);

    let scratch = Scratch::new("owner-schemes-catalog");
    let schemes = scratch.0.join("schemes");
    fs::create_dir(&schemes).unwrap();
    fs::write(
        schemes.join("schemes.toml"),
        "[[scheme]]\nid = \"yima_yi\"\nname = \"我的奕码\"\n\n[[scheme]]\nid = \"yima_easy\"\nvisible = false\n",
    )
    .unwrap();
    let entries = code_schemes::list(Some(&scratch.0), Some(&root));
    assert_eq!(
        (entries[0].id.as_str(), entries[0].label.as_str()),
        ("yima_yi", "我的奕码")
    );
    assert!(entries.iter().all(|entry| entry.id != "yima_easy"));
}
