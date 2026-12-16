//! 验证后台导入使用明确的词库类型与方案，不替用户默认改存。

use super::{CodeTarget, ImportedDictionary, Kind, PathBuf, dictionary_line, run};
use std::time::{SystemTime, UNIX_EPOCH};
use yima_dictionary::import::{Imported, Report, code_words_scheme};

#[test]
fn shape_source_rejected_from_pinyin_import_and_uses_explicit_target() {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let dir = std::env::temp_dir().join(format!(
        "yima-import-scope-{}-{}",
        std::process::id(),
        now.as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("test.tsv");
    std::fs::write(&source, "开发\tgant\t100\n").unwrap();
    let sources = [source];

    let pinyin = dir.join("pinyin");
    let shape = dir.join("shape");
    let code = CodeTarget {
        id: "my-scheme".to_owned(),
        label: "My scheme".to_owned(),
    };
    let wrong = run(Kind::Dictionary, &sources, &pinyin, Some(&code));
    assert!(wrong.imported.is_empty());
    assert!(!pinyin.join("test.ym").exists());
    assert!(!pinyin.join("test.qj").exists());
    assert!(!shape.exists());

    let no_target = run(Kind::CodeWords, &sources, &shape, None);
    assert!(no_target.imported.is_empty());
    assert!(!shape.exists());

    let correct = run(Kind::CodeWords, &sources, &shape, Some(&code));
    assert_eq!(correct.imported, ["test"]);
    assert_eq!(
        code_words_scheme(&shape.join("test.tsv")).as_deref(),
        Some("my-scheme")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

fn done(report: Option<Report>) -> ImportedDictionary {
    ImportedDictionary {
        imported: Imported {
            path: PathBuf::from("dicts/names.ym"),
            name: "names".to_owned(),
            entries: 12,
        },
        report,
    }
}

#[test]
fn word_list_results_mention_the_skipped_words() {
    bamboo_slip_i18n::pin_locale("zh-Hans");
    assert_eq!(dictionary_line(&done(None)), "已导入「names」，12 条");
    let known = Report {
        words: 12,
        unknown: Vec::new(),
    };
    assert_eq!(
        dictionary_line(&done(Some(known))),
        "已导入「names」，12 条"
    );
    let unknown = ["囧一", "囧二", "囧三", "囧四", "囧五", "囧六"]
        .map(str::to_owned)
        .to_vec();
    assert_eq!(
        dictionary_line(&done(Some(Report { words: 12, unknown }))),
        "已导入「names」，12 条；6 条跳过（字不在随包词库）：囧一、囧二、囧三、囧四、囧五…"
    );
}

#[test]
fn import_links_reveal_the_labelled_setting_row() {
    use bamboo_slip::{App, Key};

    use crate::i18n::tr;
    use crate::message::Message;
    use crate::page_id::PageId;
    use crate::settings::Settings;
    use crate::support::Feature;
    use crate::view;

    bamboo_slip_i18n::pin_locale("zh-Hans");
    let dir = std::env::temp_dir().join(format!("yima-import-links-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("config.toml");
    std::fs::write(&config, "").unwrap();
    let mut settings = Settings::load(config);
    let index = view::index(&settings);
    let mut targets = vec![(PageId::Phrases, "phrases.transfer")];
    if Feature::SchemeShortcodes.here() {
        targets.push((PageId::Input, "shortcodes.title"));
    }
    if Feature::AuxCode.here() {
        targets.push((PageId::Input, "input.import_code_table"));
    }
    for (page, title) in targets {
        let anchor = Key::ROOT.child(("row", tr(title)));
        assert!(
            index
                .iter()
                .any(|entry| entry.page == page && entry.key == Some(anchor))
        );
        settings.update(Message::PageAtRow(page, title));
        assert_eq!(settings.page, page);
        assert_eq!(settings.spotlight(), Some(anchor));
    }
    std::fs::remove_dir_all(dir).unwrap();
}
