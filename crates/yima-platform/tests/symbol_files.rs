//! 检查符号文件诊断、热加载指纹和上一版恢复。

use std::fs::{self, File, FileTimes};
use std::path::PathBuf;

use yima_core::{
    Engine, SYMBOLS_BIN_FILE, SymbolFileIssueKind, compile_symbols_to_bin, restore_symbols_backup,
    symbol_file_issues, symbol_file_snapshot, symbol_shortcut_conflicts,
};
use yima_dictionary::Dictionary;

fn scratch(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("yima-symbol-{name}-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn snapshot_changes_when_length_and_mtime_do_not() {
    let root = scratch("snapshot");
    let yaml = root.join("symbols.yaml");
    fs::write(&yaml, "'/xx': ['甲']\n").unwrap();
    let first = symbol_file_snapshot(&root);
    let meta = fs::metadata(&yaml).unwrap();
    fs::write(&yaml, "'/xx': ['乙']\n").unwrap();
    File::options()
        .write(true)
        .open(&yaml)
        .unwrap()
        .set_times(FileTimes::new().set_modified(meta.modified().unwrap()))
        .unwrap();
    let later = fs::metadata(&yaml).unwrap();
    assert_eq!(later.modified().unwrap(), meta.modified().unwrap());
    assert_eq!(later.len(), meta.len());
    assert_ne!(first, symbol_file_snapshot(&root));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn diagnostics_and_restore_preserve_last_valid_table() {
    let root = scratch("restore");
    let source = root.join("import.txt");
    let dest = root.join(SYMBOLS_BIN_FILE);
    fs::write(&source, "甲\t/xx\n").unwrap();
    compile_symbols_to_bin(&source, &dest).unwrap();
    let original = fs::read(&dest).unwrap();
    fs::write(&source, "乙\t/xx\n").unwrap();
    compile_symbols_to_bin(&source, &dest).unwrap();
    assert_ne!(fs::read(&dest).unwrap(), original);
    fs::write(&source, "").unwrap();
    assert!(compile_symbols_to_bin(&source, &dest).is_err());
    fs::write(&dest, b"").unwrap();
    assert_eq!(
        symbol_file_issues(&root)[0].kind,
        SymbolFileIssueKind::Empty
    );
    fs::write(&dest, b"bad").unwrap();
    let issues = symbol_file_issues(&root);
    assert_eq!(issues[0].path, dest);
    assert_eq!(issues[0].kind, SymbolFileIssueKind::Invalid);
    fs::remove_file(&dest).unwrap();
    fs::create_dir(&dest).unwrap();
    assert_eq!(
        symbol_file_issues(&root)[0].kind,
        SymbolFileIssueKind::Unreadable
    );
    assert!(restore_symbols_backup(&root).is_err());
    fs::remove_dir(&dest).unwrap();
    restore_symbols_backup(&root).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), original);
    assert!(symbol_file_issues(&root).is_empty());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn only_loaded_semicolon_entries_and_enabled_keys_conflict() {
    let root = scratch("conflict");
    let table = root.join("pinyin_phrase.txt");
    fs::write(&table, "甲\tjia\n").unwrap();
    assert_eq!(
        symbol_shortcut_conflicts(&root, Some(';'), Some(';')),
        (true, false)
    );
    fs::write(&table, "@\t;a\n").unwrap();
    assert_eq!(
        symbol_shortcut_conflicts(&root, Some(';'), Some(';')),
        (true, true)
    );
    assert_eq!(
        symbol_shortcut_conflicts(&root, Some('/'), Some(';')),
        (false, false)
    );
    assert_eq!(symbol_shortcut_conflicts(&root, None, None), (false, false));
    fs::remove_dir_all(&root).unwrap();
}

fn first_symbol(engine: &mut Engine, keys: &str) -> String {
    engine.clear();
    for key in keys.chars() {
        engine.push(key);
    }
    engine.query().unwrap().candidates.items[0].text.clone()
}

#[test]
fn lookup_falls_back_to_yaml_then_backup_then_builtin_after_removal() {
    let root = scratch("fallback");
    let yaml = root.join("symbols.yaml");
    let source = root.join("import.txt");
    let dest = root.join(SYMBOLS_BIN_FILE);
    fs::write(&yaml, "'/xx': ['旧']\n").unwrap();
    fs::write(&source, "新\t/xx\n").unwrap();
    compile_symbols_to_bin(&source, &dest).unwrap();
    let dict = Dictionary::parse("你\tni\t100\n").unwrap();
    let mut engine = Engine::new(dict).with_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/xx"), "新");
    fs::write(&dest, "bad").unwrap();
    engine.reload_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/xx"), "旧");
    fs::remove_file(yaml).unwrap();
    engine.reload_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/xx"), "旧");
    fs::remove_file(dest).unwrap();
    engine.reload_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/jt"), "→");
    fs::remove_dir_all(root).unwrap();
}
