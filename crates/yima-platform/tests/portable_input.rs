//! 用户目录、导入、方案切换和候选排序应当使用同一份生效配置。
use std::{fs, path::PathBuf};
use yima_core::{Engine, ShortcodeTable as Table};
use yima_dictionary::Dictionary;
use yima_platform::Config;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "yima-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}
fn query(e: &mut Engine, keys: &str) -> Vec<String> {
    e.clear();
    for c in keys.chars() {
        e.push(c);
    }
    e.query()
        .unwrap()
        .candidates
        .items
        .into_iter()
        .map(|v| v.text)
        .collect()
}
fn engine() -> Engine {
    Engine::new(Dictionary::parse("你\tni\t1000\n泥\tni\t10\n").unwrap())
}
#[test]
fn scope_order_and_hard_filters() {
    let user = scratch("scope");
    let root = user.join("schemes");
    let cfg = user.join("config.toml");
    fs::create_dir_all(root.join("shortcodes")).unwrap();
    fs::write(root.join("shortcodes/global.tsv"), "ni\t全局\n").unwrap();
    fs::write(root.join("shortcodes/pinyin.tsv"), "ni\t原有\n").unwrap();
    let mut e = engine();
    fs::write(
        &cfg,
        "[general]\nscheme = \"pinyin\"\ncode = \"off\"\n# keep\n",
    )
    .unwrap();
    let config = Config::load(&cfg).unwrap();
    config.apply_shortcodes(&mut e, &user);
    let initial = query(&mut e, "ni");
    assert_eq!(initial[0], "原有");
    assert!(!initial.contains(&"全局".to_string()));
    let table = "\u{feff}ni\t仅本方案\nni\t屏蔽测试\n泥\tni\nni\t仅本方案\n";
    assert_eq!(Table::import_for_scheme(&root, "pinyin", table).unwrap(), 3);
    e.set_blocked_words(vec!["屏蔽".into()]);
    config.apply_shortcodes(&mut e, &user);
    let words = query(&mut e, "ni");
    assert_eq!(&words[..2], ["仅本方案", "泥"]);
    assert_eq!(words.iter().filter(|x| *x == "泥").count(), 1);
    assert!(!words.iter().any(|x| x.contains("屏蔽")));
    Config::set_bool(&cfg, "shortcode_priority", "pinyin", false).unwrap();
    let config = Config::load(&cfg).unwrap();
    assert!(!config.shortcode_pinned());
    for top in [false, true] {
        e.set_user_word_priority_top(top);
        config.apply_shortcodes(&mut e, &user);
        let words = query(&mut e, "ni");
        assert_eq!(words[0], "你");
        assert!(words.iter().any(|x| x == "仅本方案"));
        assert!(!words.iter().any(|x| x.contains("屏蔽")));
    }
    let other = Config::set_scheme_pair(&cfg, "none", "wubi86").unwrap();
    assert_eq!(other.shortcode_scope(), "wubi86");
    assert!(other.shortcode_pinned());
    other.apply_shortcodes(&mut e, &user);
    assert!(!query(&mut e, "ni").iter().any(|x| x == "仅本方案"));
    let back = Config::set_scheme_pair(&cfg, "pinyin", "off").unwrap();
    assert!(!back.shortcode_pinned());
    assert!(fs::read_to_string(&cfg).unwrap().contains("# keep"));
    fs::remove_dir_all(user).unwrap();
}
#[test]
fn cache_backup_and_invalid_import() {
    let root = scratch("cache");
    for id in ["Global", "..", "../wubi86", "a\\b", "off", ""] {
        assert!(Table::import_for_scheme(&root, id, "ni\t你\n").is_err());
    }
    Table::import_for_scheme(&root, "wubi86", "ni\t甲\n").unwrap();
    let file = root.join("wubi86/build/shortcodes.ymsc");
    let a = fs::read(&file).unwrap();
    assert!(a.starts_with(b"YMSC0001"));
    fs::write(&file, "bad").unwrap();
    assert_eq!(Table::for_scheme(&root, "wubi86").lookup("ni"), ["甲"]);
    assert_eq!(fs::read(&file).unwrap(), a);
    Table::import_for_scheme(&root, "wubi86", "ni\t乙\n").unwrap();
    assert_eq!(
        fs::read_to_string(root.join("wubi86/shortcodes.previous")).unwrap(),
        "ni\t甲\n"
    );
    fs::write(&file, &a).unwrap();
    assert!(Table::import_for_scheme(&root, "wubi86", "").is_err());
    assert_eq!(Table::for_scheme(&root, "wubi86").lookup("ni"), ["乙"]);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn symbols_fallback_and_custom_trigger() {
    let root = scratch("symbols");
    let mut e = engine().with_symbols_dir(&root);
    assert_eq!(query(&mut e, "/jt"), ["→", "←", "↑", "↓"]);
    e.set_symbol_guide_key(Some('!'));
    let yaml = root.join("symbols.yaml");
    fs::write(&yaml, "\u{feff}'/ab': ['⇒']\n").unwrap();
    yima_core::compile_symbols_to_bin(&yaml, &root.join(yima_core::SYMBOLS_BIN_FILE)).unwrap();
    e.reload_symbols_dir(&root);
    assert_eq!(query(&mut e, "!ab"), ["⇒"]);
    e.set_symbol_guide_key(None);
    e.reload_symbols_dir(&root);
    assert!(!e.has_symbol_guide());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn direct_aux_filters_plain_pinyin_words_without_rebuilding_the_dictionary() {
    use std::sync::Arc;
    use yima_core::{AuxCodeMode, ShuangpinScheme};
    use yima_dictionary::AuxCodeTable;
    let dict = Dictionary::parse(
        "权力\tquan li\t1000\n权利\tquan li\t500\n权\tquan\t100\n利\tli\t90\n力\tli\t100\n",
    )
    .unwrap();
    let mut e = Engine::new(dict);
    e.set_shuangpin(Some(ShuangpinScheme::Xiaohe));
    e.set_aux_enabled(true);
    e.set_aux_mode(AuxCodeMode::Direct);
    let table = AuxCodeTable::parse("权\th\n利\tp\n力\tz\n").unwrap();
    e.set_aux_codes(vec![Arc::new(table)]);
    assert!(e.direct_aux_active());
    assert_eq!(query(&mut e, "qrli")[0], "权力");
    assert_eq!(query(&mut e, "qrlip")[0], "权利");
    assert_eq!(query(&mut e, "qrliz")[0], "权力");
    let alternate = AuxCodeTable::parse("权\tm\n利\td\n力\tl\n").unwrap();
    e.set_aux_codes(vec![Arc::new(alternate)]);
    assert_eq!(query(&mut e, "qrlid")[0], "权利");
    assert_eq!(query(&mut e, "qrlil")[0], "权力");
}

#[test]
fn failed_switch_does_not_rewrite_invalid_configuration() {
    let root = scratch("failed-switch");
    let cfg = root.join("config.toml");
    let old = "[general]\nscheme = \"pinyin\"\n[shortcode_priority]\npinyin = 123\n";
    fs::write(&cfg, old).unwrap();
    assert!(Config::set_scheme_pair(&cfg, "none", "wubi86").is_err());
    assert_eq!(fs::read_to_string(&cfg).unwrap(), old);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn preview_merge_replace_undo_and_revision_do_not_touch_other_schemes() {
    use yima_core::ShortcodeColumns;

    let root = scratch("shortcode-import");
    fs::create_dir_all(root.join("shortcodes")).unwrap();
    let global = root.join("shortcodes/global.tsv");
    fs::write(&global, "ni\t全局\n").unwrap();
    let legacy = root.join("shortcodes/pinyin.tsv");
    fs::write(&legacy, "ni\t甲\n").unwrap();
    assert_eq!(Table::existing_count(&root, "pinyin"), 1);
    assert!(!root.join("pinyin").exists());
    let parse = |text| Table::preview_import(text, ShortcodeColumns::Auto).table;
    Table::import_previewed(&root, "wubi86", parse("ab\t五笔\n"), false).unwrap();
    Table::import_previewed(&root, "pinyin", parse("ni\t乙\n"), true).unwrap();
    assert_eq!(
        Table::for_scheme(&root, "pinyin").lookup("ni"),
        ["甲", "乙"]
    );
    Table::undo_import(&root, "pinyin").unwrap();
    assert_eq!(Table::for_scheme(&root, "pinyin").lookup("ni"), ["甲"]);
    let old = Table::source_stamp(&root, "pinyin").unwrap().unwrap();
    Table::import_previewed(&root, "pinyin", parse("ni\t乙\n"), false).unwrap();
    let new = Table::source_stamp(&root, "pinyin").unwrap().unwrap();
    assert_eq!(old.1, new.1);
    assert_ne!(old.2, new.2);
    Table::undo_import(&root, "wubi86").unwrap();
    assert!(Table::for_scheme(&root, "wubi86").is_empty());
    assert_eq!(Table::for_scheme(&root, "pinyin").lookup("ni"), ["乙"]);
    assert_eq!(fs::read_to_string(legacy).unwrap(), "ni\t甲\n");
    assert_eq!(fs::read_to_string(global).unwrap(), "ni\t全局\n");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn input_log_is_opt_in_without_rewriting_existing_config() {
    let user = scratch("private-default");
    let path = user.join("config.toml");
    assert!(!Config::default().general.input_log);
    fs::write(&path, "[general]\nappearance = \"system\"\n").unwrap();
    assert!(!Config::load(&path).unwrap().general.input_log);
    let explicit = "# user choice\n[general]\ninput_log = true\n";
    fs::write(&path, explicit).unwrap();
    assert!(Config::load(&path).unwrap().general.input_log);
    assert_eq!(fs::read_to_string(&path).unwrap(), explicit);
    fs::remove_dir_all(user).unwrap();
}

#[test]
fn shortcode_undo_checks_source_and_backup_and_cannot_be_used_across_schemes() {
    let root = scratch("shortcode-stale-undo");
    let active = root.join("pinyin/shortcodes.source");
    let backup = root.join("pinyin/shortcodes.previous");
    let cache = root.join("pinyin/build/shortcodes.ymsc");
    assert!(Table::undo_generation(&root, "pinyin").unwrap().is_none());

    for id in ["pinyin", "wubi86"] {
        Table::import_for_scheme(&root, id, "ni\t甲\n").unwrap();
        Table::import_for_scheme(&root, id, "ni\t乙\n").unwrap();
    }
    let expected = Table::undo_generation(&root, "pinyin").unwrap().unwrap();
    let same_content_root = scratch("shortcode-other-path");
    Table::import_for_scheme(&same_content_root, "pinyin", "ni\t甲\n").unwrap();
    Table::import_for_scheme(&same_content_root, "pinyin", "ni\t乙\n").unwrap();
    assert_eq!(
        Table::undo_if_unchanged(&same_content_root, "pinyin", &expected).unwrap(),
        None
    );
    assert_eq!(
        Table::undo_if_unchanged(&root, "wubi86", &expected).unwrap(),
        None
    );
    assert_eq!(Table::for_scheme(&root, "wubi86").lookup("ni"), ["乙"]);
    let cache_bytes = fs::read(&cache).unwrap();

    // 同长度修改当前源表，过期确认不能恢复旧表，也不能写缓存或动备份。
    fs::write(&active, "ni\t丙\n").unwrap();
    assert_eq!(
        Table::undo_if_unchanged(&root, "pinyin", &expected).unwrap(),
        None
    );
    assert_eq!(fs::read_to_string(&active).unwrap(), "ni\t丙\n");
    assert_eq!(fs::read_to_string(&backup).unwrap(), "ni\t甲\n");
    assert_eq!(fs::read(&cache).unwrap(), cache_bytes);

    // 当前表一致，但确认后的备份被替换，同样不恢复。
    fs::write(&active, "ni\t乙\n").unwrap();
    fs::write(&backup, "ni\t丁\n").unwrap();
    assert_eq!(
        Table::undo_if_unchanged(&root, "pinyin", &expected).unwrap(),
        None
    );
    assert_eq!(fs::read_to_string(&active).unwrap(), "ni\t乙\n");
    assert_eq!(fs::read_to_string(&backup).unwrap(), "ni\t丁\n");
    assert_eq!(fs::read(&cache).unwrap(), cache_bytes);

    let refreshed = Table::undo_generation(&root, "pinyin").unwrap().unwrap();
    assert_eq!(
        Table::undo_if_unchanged(&root, "pinyin", &refreshed).unwrap(),
        Some(1)
    );
    assert_eq!(Table::for_scheme(&root, "pinyin").lookup("ni"), ["丁"]);
    assert_eq!(fs::read_to_string(&backup).unwrap(), "ni\t乙\n");
    fs::remove_dir_all(root).unwrap();
    fs::remove_dir_all(same_content_root).unwrap();
}

#[test]
fn scheme_switch_prepares_usable_table_before_writing_and_rejects_late_edit() {
    let user = scratch("scheme-switch-preflight");
    let scheme = user.join("schemes/bad-shape");
    fs::create_dir_all(&scheme).unwrap();
    fs::write(
        scheme.join("scheme.toml"),
        "type = \"code\"\nname = \"测试码表\"\n",
    )
    .unwrap();
    let table = scheme.join("table.tsv");
    let path = user.join("config.toml");
    let original = "# retain comment\n[general]\nscheme = \"pinyin\"\ncode = \"off\"\n";
    fs::write(&path, original).unwrap();
    let slot = yima_platform::SchemeSlot::default();
    let prepare = |cfg: &Config| {
        let prepared = slot.prepare(cfg, Some(&user), None, false);
        prepared.has_usable_code().then_some(prepared)
    };

    for text in ["半条词条\n", "# empty table\n"] {
        fs::write(&table, text).unwrap();
        let failed = Config::set_scheme_pair_if_prepared(&path, "none", "bad-shape", prepare);
        assert!(failed.unwrap().is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }

    fs::write(&table, "新\tabc\t100\n").unwrap();
    let edited = original.replace("retain comment", "external edit");
    let failed = Config::set_scheme_pair_if_prepared(&path, "none", "bad-shape", |cfg| {
        let prepared = prepare(cfg)?;
        fs::write(&path, &edited).unwrap();
        Some(prepared)
    });
    assert!(failed.unwrap().is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), edited);

    let (new, prepared) = Config::set_scheme_pair_if_prepared(&path, "none", "bad-shape", prepare)
        .unwrap()
        .unwrap();
    assert_eq!(new.general.code().as_deref(), Some("bad-shape"));
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .starts_with("# external edit")
    );
    let mut engine = engine();
    let mut slot = slot;
    // 预备时已装入码表：文件随后不可用也无需重读已经验证的这一版。
    fs::remove_file(&table).unwrap();
    slot.apply_prepared(&mut engine, prepared);
    assert_eq!(query(&mut engine, "abc"), ["新"]);
    fs::remove_dir_all(user).unwrap();
}
