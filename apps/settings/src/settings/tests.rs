//! 设置程序启动：配置文件写坏了也要打得开，下线的取值改写成现在的。

use yima_platform::{Config, LocalModel};

use super::Settings;

fn temp_config(name: &str, text: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("yima-settings-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn phrase_pager_edits_the_right_row_and_clamps_after_deletion() {
    use crate::message::Message;
    use bamboo_slip::App;
    use yima_core::CustomPhrase;

    let path = temp_config("phrase-pager", "");
    let rows: Vec<_> = (0..51)
        .map(|i| CustomPhrase::new("abc", &format!("synthetic {i}")))
        .collect();
    Config::set_custom_phrases(&path, &rows).unwrap();
    let mut settings = Settings::load(path.clone());
    settings.update(Message::PhrasePage(1));
    assert_eq!(settings.visible_phrases(), (1, 2, 50..51));
    settings.update(Message::TogglePhrase(50));
    assert!(settings.config.custom_phrases[0].enabled);
    assert!(!settings.config.custom_phrases[50].enabled);
    settings.update(Message::OpenPhrase(Some(50)));
    settings.update(Message::DeletePhrase);
    settings.update(Message::DeletePhrase);
    assert_eq!(settings.visible_phrases(), (0, 1, 0..50));
    assert_eq!(Config::load(&path).unwrap().custom_phrases, rows[..50]);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

/// 语法错、类型错都按缺省值打开并记下错误，文件原样不动；每页都建得出来（顶上多一条提示）。
#[test]
fn a_broken_config_still_opens_with_defaults() {
    for (name, text) in [
        ("syntax", "[general\npage_size = 5\n"),
        ("type", "[general]\npage_size = \"五\"\n"),
    ] {
        let path = temp_config(name, text);
        let settings = Settings::load(path.clone());
        assert!(settings.config_error.is_some(), "{name}");
        assert_eq!(settings.config, Config::default(), "{name}");
        let _ = crate::view::index(&settings);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "{name}");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}

#[test]
fn retired_zhiwei_is_rewritten_on_start() {
    let path = temp_config("zhiwei", "[model]\nenabled = true\nname = \"zhiwei\"\n");
    let settings = Settings::load(path.clone());
    assert!(settings.config_error.is_none());
    assert_eq!(settings.config.model.name, LocalModel::Tongbian);
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("name = \"tongbian\"")
    );
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn auto_phrase_controls_write_shared_settings_and_are_searchable() {
    use crate::message::Message;
    use bamboo_slip::App;

    let path = temp_config("auto-phrase", "");
    let mut settings = Settings::load(path.clone());
    settings.update(Message::set("auto_phrase", "enabled", false));
    settings.update(Message::set("auto_phrase", "max_chars", 10_i64));
    assert!(!settings.config.auto_phrase.enabled);
    assert_eq!(settings.config.auto_phrase.max_chars, 10);
    assert_eq!(
        Config::load(&path).unwrap().auto_phrase,
        settings.config.auto_phrase
    );
    let index = crate::view::index(&settings);
    assert_eq!(
        index
            .iter()
            .any(|entry| entry.title == crate::i18n::tr("input.auto_phrase")),
        crate::support::Feature::Schemes.here()
    );
    assert_eq!(
        index
            .iter()
            .any(|entry| entry.title == crate::i18n::tr("input.auto_phrase_length")),
        crate::support::Feature::Schemes.here()
    );
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

/// 设置开着时候选右键往配置里加的屏蔽词，在设置页再加、再删一条之后还在。
#[test]
fn blocked_words_keep_entries_added_outside_the_settings_page() {
    use crate::message::Message;
    use bamboo_slip::App;

    let path = temp_config("blocked", "[dictionaries]\nblocked = [\"优惠券\"]\n");
    let mut settings = Settings::load(path.clone());
    let added_by_menu = ["优惠券".to_owned(), "代金券".to_owned()];
    Config::set_array(&path, "dictionaries", "blocked", &added_by_menu).unwrap();
    settings.update(Message::BlockWord("优惠券".to_owned(), false));
    assert_eq!(
        Config::load(&path).unwrap().dictionaries.blocked,
        ["代金券"]
    );
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

/// 切主题时把旧版 `[general] font` 迁到原主题名下，新主题回到「跟随主题」，切回原主题仍记住原字体。
#[test]
fn per_theme_font_migrates_legacy_and_remembers_each_theme() {
    use crate::message::Message;
    use bamboo_slip::App;

    let path = temp_config(
        "per-theme-font",
        "[general]\ntheme = \"yima\"\nfont = \"Maple Mono NF CN\"\n",
    );
    let mut settings = Settings::load(path.clone());
    assert_eq!(settings.config.active_font(), "Maple Mono NF CN");

    // 切去像素主题：旧全局 font 迁到 yima，像素主题回到「跟随主题」
    settings.update(Message::set("general", "theme", "retro-pixel"));
    assert_eq!(settings.config.general.font, "");
    assert_eq!(settings.config.active_font(), "");
    assert_eq!(settings.config.font_for_theme("yima"), "Maple Mono NF CN");

    // 像素主题单独选一款字体，再切回 yima 与樱花各自独立记忆
    settings.update(Message::SetThemeFont("Helvetica".to_owned()));
    assert_eq!(settings.config.active_font(), "Helvetica");

    settings.update(Message::set("general", "theme", "yima"));
    assert_eq!(settings.config.active_font(), "Maple Mono NF CN");

    settings.update(Message::set("general", "theme", "sakura"));
    assert_eq!(settings.config.active_font(), "");

    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn spelling_switch_saves_empty_then_uses_saved_rules_with_pinyin_and_aux() {
    use std::sync::Arc;

    use bamboo_slip::{App, Edit, TextInput};
    use yima_core::Engine;
    use yima_dictionary::{AuxCodeTable, Dictionary};
    use yima_platform::apply_spelling_rules;

    use crate::message::Message;

    let path = temp_config(
        "spelling-switch-aux",
        "[general]\nscheme = \"pinyin\"\nspelling_correction = true\n[aux_code]\nenabled = true\n",
    );
    let mut settings = Settings::load(path.clone());
    assert!(!settings.config.spelling_rules.enabled);

    settings.update(Message::EnableSpellingRules(true));
    let saved = Config::load(&path).unwrap();
    assert!(saved.spelling_rules.enabled);
    assert_eq!(settings.config.spelling_rules, saved.spelling_rules);
    assert!(saved.spelling_rules.effective().is_empty());

    let rule = "qqqxx = nihao";
    settings.update(Message::EditSpellingRules(Edit::Text(TextInput::Insert(
        rule.to_owned(),
    ))));
    settings.update(Message::SaveSpellingRules);
    let saved = Config::load(&path).unwrap();
    assert!(saved.spelling_rules.enabled);
    assert_eq!(saved.spelling_rules.rules, rule);
    assert!(saved.aux_code.enabled);

    let main = Dictionary::parse("你\tni\t80\n好\thao\t50\n你好\tni hao\t300\n").unwrap();
    let aux = AuxCodeTable::parse("你\tab\n好\tcd\n").unwrap();
    let mut engine = Engine::new(main).with_aux_codes(vec![Arc::new(aux)]);
    engine.set_aux_enabled(saved.aux_code.enabled);
    engine.set_spelling_correction(saved.general.spelling_correction);
    apply_spelling_rules(&mut engine, &saved);
    engine.set_input("ni");
    assert!(engine.aux_trigger(';'), "real aux table should be active");
    engine.set_input("qqqxx");
    let corrected = engine.query().unwrap();
    assert!(engine.offers_custom_spelling());
    assert_eq!(corrected.candidates.items[0].text, "你好");

    settings.update(Message::EnableSpellingRules(false));
    let saved = Config::load(&path).unwrap();
    assert!(!saved.spelling_rules.enabled);
    assert_eq!(saved.spelling_rules.rules, rule);
    apply_spelling_rules(&mut engine, &saved);
    let _ = engine.query();
    assert!(!engine.offers_custom_spelling());
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn spelling_preferences_persist_when_pinyin_is_off() {
    use bamboo_slip::App;

    use crate::message::Message;

    let path = temp_config(
        "spelling-options-shape",
        "[general]\nscheme = \"none\"\ncode = \"wubi86\"\n",
    );
    let mut settings = Settings::load(path.clone());
    for (key, value) in [
        ("super_abbreviation", false),
        ("uv_equivalence", false),
        ("tolerant_spelling", true),
        ("zero_initial_abbreviation", true),
        ("spelling_correction", false),
    ] {
        settings.update(Message::set("general", key, value));
    }
    let general = Config::load(&path).unwrap().general;
    assert_eq!(general.scheme(), yima_platform::Scheme::Off);
    assert!(!general.super_abbreviation);
    assert!(!general.uv_equivalence);
    assert!(general.tolerant_spelling);
    assert!(general.zero_initial_abbreviation);
    assert!(!general.spelling_correction);
    settings.update(Message::set("general", "scheme", "pinyin"));
    let general = Config::load(&path).unwrap().general;
    assert_eq!(general.scheme(), yima_platform::Scheme::Pinyin);
    assert!(!general.super_abbreviation);
    assert!(!general.uv_equivalence);
    assert!(general.tolerant_spelling);
    assert!(general.zero_initial_abbreviation);
    assert!(!general.spelling_correction);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

/// 主机离屏诊断：搜索索引经过真实设置视图构建，不测 Windows 输入延迟。
#[test]
#[ignore = "manual headless settings benchmark"]
fn settings_index_perf_probe() {
    use std::hint::black_box;
    use std::time::Instant;
    use yima_core::CustomPhrase;

    let path = temp_config("settings-perf", "");
    let mut settings = Settings::load(path.clone());
    for count in [0, 1_000, 10_000] {
        settings.config.custom_phrases = (0..count)
            .map(|i| CustomPhrase::new("abc", &format!("synthetic phrase {i}")))
            .collect();
        black_box(crate::view::index(&settings));
        let mut times = Vec::new();
        for _ in 0..9 {
            let t = Instant::now();
            let index = crate::view::index(&settings);
            times.push(t.elapsed().as_micros());
            black_box(index);
        }
        times.sort_unstable();
        println!(
            "SETTINGS_PERF phrases={count} p50_us={} max_us={}",
            times[4], times[8]
        );
    }
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn saves_and_toggles_tolerant_rules_separately_from_correction() {
    use crate::message::Message;
    use bamboo_slip::{App, Edit, TextInput};
    let path = temp_config("tolerant-spelling-custom", "");
    let mut settings = Settings::load(path.clone());
    let source = "- derive/^dang$/dagn/";
    settings.update(Message::EditTolerantSpellingRules(Edit::Text(
        TextInput::Insert(source.to_owned()),
    )));
    settings.update(Message::SaveTolerantSpellingRules);
    settings.update(Message::EnableTolerantSpellingRules(true));
    let config = Config::load(&settings.path).unwrap();
    assert_eq!(config.tolerant_spelling_rules.rules, source);
    assert_eq!(
        config.tolerant_spelling_rules.effective_tolerant()[0].to,
        "dang"
    );
    assert!(!config.spelling_rules.enabled);
    assert!(config.spelling_rules.rules.is_empty());
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}
