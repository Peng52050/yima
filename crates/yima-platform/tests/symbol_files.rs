//! 检查符号文件诊断、热加载指纹和上一版恢复。

use std::fs::{self, File, FileTimes};
use std::path::PathBuf;

use yima_core::{
    Engine, PreparedSymbolGuide, SYMBOLS_BIN_FILE, SYMBOLS_SHARED_DIR, SharedSymbolRecompiler,
    SymbolFileIssueKind, compile_symbols_to_bin, import_shared_symbols, restore_symbols_backup,
    symbol_file_issues, symbol_file_snapshot, symbol_shortcut_conflicts,
};
use yima_dictionary::Dictionary;

fn scratch(name: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "yima-symbol-{name}-{}-{nonce:x}",
        std::process::id()
    ));
    fs::create_dir(&path).unwrap();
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
    let shared = root.join(SYMBOLS_SHARED_DIR).join(SYMBOLS_BIN_FILE);
    fs::create_dir_all(&shared).unwrap();
    assert!(restore_symbols_backup(&root).is_err());
    fs::remove_dir(&shared).unwrap();
    fs::remove_dir(&dest).unwrap();
    restore_symbols_backup(&root).unwrap();
    assert_eq!(fs::read(&shared).unwrap(), original);
    assert!(!dest.exists());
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

#[test]
fn shared_import_reuses_last_effective_table_without_touching_legacy_files() {
    let root = scratch("shared-import");
    let yaml = root.join("symbols.yaml");
    let source = root.join("import.txt");
    let legacy = root.join(SYMBOLS_BIN_FILE);
    let shared = root.join(SYMBOLS_SHARED_DIR);
    let active = shared.join(SYMBOLS_BIN_FILE);
    let backup = active.with_extension("ymsym.previous");
    fs::write(&yaml, "'/xx': ['源']\n").unwrap();
    fs::write(&source, "旧\t/xx\n").unwrap();
    compile_symbols_to_bin(&source, &legacy).unwrap();
    let old_primary = fs::read(&legacy).unwrap();
    let old_backup = fs::read(legacy.with_extension("ymsym.previous")).unwrap();
    let old_snapshot = symbol_file_snapshot(&root);

    let dict = Dictionary::parse("你\tni\t100\n").unwrap();
    let mut engine = Engine::new(dict).with_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/xx"), "旧");

    fs::write(&source, "").unwrap();
    assert!(import_shared_symbols(&source, &root).is_err());
    assert!(!shared.exists());
    fs::write(&source, "新\t/xx\n").unwrap();
    assert_eq!(import_shared_symbols(&source, &root).unwrap(), 1);
    assert_ne!(old_snapshot, symbol_file_snapshot(&root));
    assert_eq!(fs::read(&backup).unwrap(), old_primary);
    engine.reload_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/xx"), "新");

    // 两次导入相同内容仍能恢复旧版。
    import_shared_symbols(&source, &root).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), old_primary);
    restore_symbols_backup(&root).unwrap();
    engine.reload_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/xx"), "旧");

    fs::write(&active, b"broken shared cache").unwrap();
    assert_eq!(symbol_file_issues(&root)[0].path, active);
    engine.reload_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/xx"), "旧");
    assert_eq!(
        fs::read(legacy.with_extension("ymsym.previous")).unwrap(),
        old_backup
    );
    assert_eq!(fs::read(&legacy).unwrap(), old_primary);
    assert_eq!(fs::read_to_string(&yaml).unwrap(), "'/xx': ['源']\n");
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn shared_import_does_not_follow_linked_public_directory() {
    let root = scratch("shared-no-link");
    let target = root.join("outside");
    fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, root.join(SYMBOLS_SHARED_DIR)).unwrap();
    let source = root.join("import.txt");
    fs::write(&source, "新\t/xx\n").unwrap();
    assert!(import_shared_symbols(&source, &root).is_err());
    assert!(restore_symbols_backup(&root).is_err());
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn shared_import_and_restore_reject_linked_bin_or_backup() {
    let root = scratch("shared-leaf-no-link");
    let public = root.join(SYMBOLS_SHARED_DIR);
    fs::create_dir_all(&public).unwrap();
    let source = root.join("import.txt");
    let outside = root.join("preserve.txt");
    fs::write(&source, "新\t/xx\n").unwrap();
    fs::write(&outside, b"preserve").unwrap();
    let current = public.join(SYMBOLS_BIN_FILE);
    for path in [current.clone(), current.with_extension("ymsym.previous")] {
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        assert!(import_shared_symbols(&source, &root).is_err());
        assert!(restore_symbols_backup(&root).is_err());
        assert_eq!(fs::read_link(&path).unwrap(), outside);
        assert_eq!(fs::read(&outside).unwrap(), b"preserve");
        fs::remove_file(path).unwrap();
    }
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn shared_yaml_is_verbatim_and_txt_replacement_does_not_use_it_as_fallback() {
    let root = scratch("shared-yaml");
    let public = root.join(SYMBOLS_SHARED_DIR);
    let yaml = root.join("input.yaml");
    let raw = b"\xef\xbb\xbf# retain the user's YAML\r\n'/xx': [old]\r\n";
    fs::write(&yaml, raw).unwrap();
    let saved_yaml = public.join("symbols.yaml");
    let archived_yaml = public.join("symbols.yaml.previous");
    let current = public.join(SYMBOLS_BIN_FILE);
    assert_eq!(import_shared_symbols(&yaml, &root).unwrap(), 1);
    assert_eq!(fs::read(&saved_yaml).unwrap(), raw);
    assert_eq!(fs::read(&yaml).unwrap(), raw);
    let dict = Dictionary::parse("你\tni\t100\n").unwrap();
    let mut engine = Engine::new(dict).with_symbols_dir(&root);
    fs::write(&current, b"invalid binary").unwrap();
    engine.reload_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/xx"), "old");

    let punctuation = root.join("punct.yaml");
    let punctuation_yaml = "punctuator:\n  full_shape:\n    '.': '。'\n";
    fs::write(&punctuation, punctuation_yaml).unwrap();
    assert_eq!(import_shared_symbols(&punctuation, &root).unwrap(), 0);
    assert_eq!(
        fs::read_to_string(public.join("punctuation.yaml")).unwrap(),
        punctuation_yaml
    );
    assert_eq!(fs::read(&saved_yaml).unwrap(), raw);
    assert_eq!(fs::read(&current).unwrap(), b"invalid binary");

    let text = root.join("input.txt");
    fs::write(&text, "new\t/xx\n").unwrap();
    assert_eq!(import_shared_symbols(&text, &root).unwrap(), 1);
    assert!(!saved_yaml.exists());
    assert_eq!(fs::read(&archived_yaml).unwrap(), raw);
    engine.reload_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/xx"), "new");
    restore_symbols_backup(&root).unwrap();
    assert_eq!(fs::read(&saved_yaml).unwrap(), raw);
    engine.reload_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/xx"), "old");
    assert_eq!(fs::read(&yaml).unwrap(), raw);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn watch_rebuilds_changed_content_at_identical_mtime_and_keeps_last_good() {
    let root = scratch("symbol-content-watch");
    let public = root.join(SYMBOLS_SHARED_DIR);
    let input = root.join("source.yaml");
    fs::write(&input, "'/xx': ['甲']\n").unwrap();
    import_shared_symbols(&input, &root).unwrap();
    let source = public.join("symbols.yaml");
    let binary = public.join(SYMBOLS_BIN_FILE);
    let backup = binary.with_extension("ymsym.previous");
    let mut watch = SharedSymbolRecompiler::default();
    let first = fs::read(&binary).unwrap();
    assert!(!watch.refresh(&root).unwrap());
    assert!(!backup.exists());

    let metadata = fs::metadata(&source).unwrap();
    fs::write(&source, "'/xx': ['乙']\n").unwrap();
    File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_times(FileTimes::new().set_modified(metadata.modified().unwrap()))
        .unwrap();
    assert_eq!(
        fs::metadata(&source).unwrap().modified().unwrap(),
        metadata.modified().unwrap()
    );
    assert_eq!(fs::metadata(&source).unwrap().len(), metadata.len());
    let before = symbol_file_snapshot(&root);
    assert!(watch.refresh(&root).unwrap());
    assert_ne!(before, symbol_file_snapshot(&root));
    assert_eq!(fs::read(&backup).unwrap(), first);
    let dict = Dictionary::parse("你\tni\t100\n").unwrap();
    let mut engine = Engine::new(dict).with_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/xx"), "乙");
    let valid = fs::read(&binary).unwrap();

    // 一条有效一条未写完，不得只编译第一条覆盖完整缓存。
    fs::write(&source, "'/xx': ['丙']\n'/yy': ['半").unwrap();
    assert!(watch.refresh(&root).is_err());
    assert!(!watch.refresh(&root).unwrap());
    assert!(!watch.refresh(&root).unwrap());
    assert_eq!(fs::read(&binary).unwrap(), valid);
    assert_eq!(fs::read(&backup).unwrap(), first);
    engine.reload_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/xx"), "乙");

    fs::write(&source, "'/xx': ['丙']\n'/yy': ['丁']\n").unwrap();
    assert!(watch.refresh(&root).unwrap());
    assert!(!watch.refresh(&root).unwrap());
    engine.reload_symbols_dir(&root);
    assert_eq!(first_symbol(&mut engine, "/yy"), "丁");
    let bytes = fs::read(&binary).unwrap();
    fs::remove_file(source).unwrap();
    assert!(!watch.refresh(&root).unwrap());
    assert_eq!(fs::read(&binary).unwrap(), bytes);
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn watch_defers_while_import_lock_is_held_and_retries_after_release() {
    let root = scratch("symbol-watch-lock");
    let public = root.join(SYMBOLS_SHARED_DIR);
    let input = root.join("source.yaml");
    fs::write(&input, "'/xx': ['甲']\n").unwrap();
    import_shared_symbols(&input, &root).unwrap();
    let prior = fs::read(public.join(SYMBOLS_BIN_FILE)).unwrap();
    let lock = File::options()
        .read(true)
        .write(true)
        .open(public.join(".symbols.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    fs::write(public.join("symbols.yaml"), "'/xx': ['新']\n").unwrap();
    let mut watch = SharedSymbolRecompiler::default();
    for _ in 0..4 {
        assert_eq!(
            watch.refresh(&root).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    assert_eq!(fs::read(public.join(SYMBOLS_BIN_FILE)).unwrap(), prior);
    drop(lock);
    assert!(watch.refresh(&root).unwrap());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn prepared_symbols_are_loaded_on_worker_and_swap_without_disk_or_trigger_changes() {
    let root = scratch("prepared-guide");
    fs::write(root.join("symbols.yaml"), "'/xx': ['符']\n").unwrap();
    let dir = root.clone();
    // Thread::spawn 的返回类型要求 PreparedSymbolGuide 为 Send。
    let prepared = std::thread::spawn(move || PreparedSymbolGuide::load(&dir))
        .join()
        .unwrap();
    fs::remove_dir_all(root).unwrap();
    let dict = Dictionary::parse("你\tni\t100\n").unwrap();
    let mut engine = Engine::new(dict);
    engine.set_symbol_guide_key(Some(';'));
    engine.apply_prepared_symbol_guide(prepared);
    assert_eq!(engine.symbol_guide_key(), Some(';'));
    assert_eq!(first_symbol(&mut engine, ";xx"), "符");
}

#[test]
fn watcher_caps_retries_for_an_unchanged_source() {
    let root = scratch("symbol-watch-bounded-retry");
    let public = root.join(SYMBOLS_SHARED_DIR);
    fs::create_dir_all(&public).unwrap();
    let source = public.join("symbols.yaml");
    let destination = public.join(SYMBOLS_BIN_FILE);
    fs::create_dir(&destination).unwrap();
    fs::write(&source, "'/xx': ['甲']\n").unwrap();
    let mut watch = SharedSymbolRecompiler::default();
    for _ in 0..3 {
        assert!(watch.refresh(&root).is_err());
    }
    fs::remove_dir(&destination).unwrap();
    assert!(!watch.refresh(&root).unwrap());
    assert!(!destination.exists());
    fs::write(&source, "'/xx': ['乙']\n").unwrap();
    assert!(watch.refresh(&root).unwrap());
    assert!(destination.is_file());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn semicolon_yaml_and_scheme_scopes_use_distinct_tables() {
    let root = scratch("semicolon-scopes");
    let file = root.join("guide.yaml");
    fs::write(&file, "symbols:\n  ';jt': ['→'] # global\n  ';fh': ['◇']\n").unwrap();
    assert_eq!(import_shared_symbols(&file, &root).unwrap(), 2);
    fs::write(&file, "symbols:\n  ';jt': ['←'] # scoped\n").unwrap();
    assert_eq!(
        yima_core::import_scheme_symbols(&file, &root, "my-scheme").unwrap(),
        1
    );
    assert!(yima_core::import_scheme_symbols(&file, &root, "../outside").is_err());
    assert!(!root.join("my-scheme/shortcodes.source").exists());
    let dict = Dictionary::parse("你\tni\t100\n").unwrap();
    let mut engine = Engine::new(dict);
    engine.set_symbol_guide_key(Some(';'));
    engine.apply_prepared_symbol_guide(PreparedSymbolGuide::load_for_scheme(&root, "my-scheme"));
    assert_eq!(first_symbol(&mut engine, ";jt"), "←");
    assert_eq!(first_symbol(&mut engine, ";fh"), "◇");
    engine.apply_prepared_symbol_guide(PreparedSymbolGuide::load_for_scheme(&root, "other"));
    assert_eq!(first_symbol(&mut engine, ";jt"), "→");

    let next = root.join("my-scheme/symbols.yaml");
    let mut watcher = SharedSymbolRecompiler::default();
    fs::write(
        &next,
        "half_shape:\n  ';': '；'\nsymbols:\n  ';jt': ['↑']\n",
    )
    .unwrap();
    assert!(watcher.refresh_for_scheme(&root, "my-scheme").unwrap());
    let stable = fs::read(root.join("my-scheme/symbols.ymsym")).unwrap();
    fs::write(&next, "';jt': ['↓").unwrap();
    assert!(watcher.refresh_for_scheme(&root, "my-scheme").is_err());
    assert_eq!(
        fs::read(root.join("my-scheme/symbols.ymsym")).unwrap(),
        stable
    );
    engine.apply_prepared_symbol_guide(PreparedSymbolGuide::load_for_scheme(&root, "my-scheme"));
    assert_eq!(first_symbol(&mut engine, ";jt"), "↑");
    fs::remove_dir_all(root).unwrap();
}
