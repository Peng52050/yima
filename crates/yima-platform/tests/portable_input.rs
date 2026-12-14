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
