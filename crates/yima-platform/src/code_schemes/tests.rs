//! 形码扫描认有效目录、种类和实际存在的码表。
use super::{from_dir, is_valid_id};
use std::fs;

use crate::test_support::Scratch;

#[test]
fn id_validation_rejects_reserved_and_path_like_values() {
    for id in [
        "",
        ".",
        "..",
        "../custom",
        "x/y",
        "x\\y",
        "x+y",
        "Pinyin",
        "wubi",
        "a b",
    ] {
        assert!(!is_valid_id(id), "{id:?}");
    }
    for id in ["自定义（四码）", "Demo-86", "wubi86"] {
        assert!(is_valid_id(id), "{id:?}");
    }
}

#[test]
fn only_shape_descriptors_with_existing_table_are_scanned() {
    let dirs = Scratch::new("code-schemes");
    let scheme = dirs.0.join("demo-shape");
    fs::create_dir(&scheme).unwrap();
    let descriptor = scheme.join("scheme.toml");
    fs::write(&descriptor, "name = \"  演示  \"\ncode_length = 4\n").unwrap();
    assert!(from_dir(&scheme).is_none());
    fs::write(scheme.join("table.tsv"), "甲\tabcd\t1\n").unwrap();
    let entry = from_dir(&scheme).unwrap();
    assert_eq!(entry.label, "演示");
    assert_eq!(entry.code_length, Some(4));
    fs::write(descriptor, "type = \"aux\"\n").unwrap();
    assert!(from_dir(&scheme).is_none());
}

#[test]
fn discovers_legacy_and_unified_packed_schemes_and_prefers_valid_ym() {
    let dirs = Scratch::new("code-schemes-unified-extension");
    let table = yima_dictionary::CodeTable::parse("甲\tabcd\t1\n").unwrap();
    for (filename, name) in [
        ("demo.ym", "新方案"),
        ("demo.qj", "旧方案"),
        ("old.qj", "旧版专用"),
        ("new.ym", "新版专用"),
    ] {
        table
            .write_qj(
                &dirs.0.join(filename),
                &yima_format::Metadata {
                    name: name.to_owned(),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let names: Vec<_> = super::list(None, Some(&dirs.0))
        .into_iter()
        .map(|e| (e.id, e.label))
        .collect();
    assert_eq!(
        names,
        vec![
            ("demo".to_owned(), "新方案".to_owned()),
            ("new".to_owned(), "新版专用".to_owned()),
            ("old".to_owned(), "旧版专用".to_owned()),
        ]
    );
    fs::write(dirs.0.join("demo.ym"), b"broken").unwrap();
    assert_eq!(
        super::find("demo", None, Some(&dirs.0)).unwrap().label,
        "旧方案"
    );
}
