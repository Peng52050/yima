//! 词库导入和普通拼音/形码查询不是自定义短语。

#[path = "../src/test_support.rs"]
mod test_support;

use std::fs;

use test_support::Scratch;
use yima_core::{Engine, parser};
use yima_dictionary::{Dictionary, DictionaryError, import};
use yima_platform::code_schemes;

#[test]
fn tab_separated_non_pinyin_mnemonics_belong_to_the_import_target_shape_scheme() {
    let scratch = Scratch::new("dictionary-shape-code");
    let root = &scratch.0;
    let dicts = root.join("dicts");
    let code_dicts = code_schemes::user_words_dir(root);
    let wubi = root.join("schemes/wubi86");
    let other = root.join("schemes/other");
    for path in [&wubi, &other] {
        fs::create_dir_all(path).unwrap();
        fs::write(path.join("scheme.toml"), "type = \"code\"\n").unwrap();
        fs::write(path.join("table.tsv"), "你\twqi\t100\n").unwrap();
    }
    let txt = root.join("shortcut.txt");
    fs::write(&txt, "\u{feff}e.g.\teg\r\n").unwrap();
    let rime = root.join("acronyms.dict.yaml");
    fs::write(
        &rime,
        "\u{feff}# Rime dictionary\r\n---\r\nname: acronyms\r\n...\r\ni.e.\tie\r\n",
    )
    .unwrap();
    for src in [&txt, &rime] {
        assert!(matches!(
            import::import_dictionary(src, &dicts, &[]),
            Err(DictionaryError::CodeWords)
        ));
        let (imported, _) =
            import::import_code_words_with_diagnostics(src, &code_dicts, "wubi86").unwrap();
        assert_eq!(imported.entries, 1);
        assert!(
            !fs::read_to_string(&imported.path)
                .unwrap()
                .contains('\u{feff}')
        );
    }
    assert!(!dicts.join("shortcut.qj").exists());

    // An externally built phonetic .qj may store this spelling, but binary import
    // validates the container, not whether this key is a usable pinyin syllable.
    assert!(!parser::is_syllable("eg"));
    let external = root.join("legacy.qj");
    Dictionary::parse("e.g.\teg\t100\n")
        .unwrap()
        .write_qj(&external, &Default::default())
        .unwrap();
    let imported = import::import_dictionary(&external, &dicts, &[]).unwrap();
    let mut engine = Engine::new(Dictionary::parse("你\tni\t100\n").unwrap());
    engine.set_extra_dictionaries(vec![Dictionary::open_qj(&imported.imported.path).unwrap()]);
    assert!(!has(&mut engine, "eg", "e.g."));

    for (id, expected) in [("wubi86", true), ("other", false)] {
        let scheme = code_schemes::find(id, Some(root), None).unwrap();
        assert_eq!(scheme.words.len(), if expected { 2 } else { 0 });
        engine.set_phonetic(false);
        engine.set_code_scheme(Some(scheme.load().unwrap()));
        assert_eq!(has(&mut engine, "eg", "e.g."), expected);
        assert_eq!(has(&mut engine, "ie", "i.e."), expected);
    }
}

fn has(engine: &mut Engine, keys: &str, expected: &str) -> bool {
    engine.clear();
    for key in keys.chars() {
        engine.push(key);
    }
    engine.query().is_ok_and(|query| {
        query
            .candidates
            .items
            .iter()
            .any(|candidate| candidate.text == expected)
    })
}
