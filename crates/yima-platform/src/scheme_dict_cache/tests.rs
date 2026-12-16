//! 方案附加词库缓存的真实导入、同名隔离与故障回退。

use std::fs::{self, File, FileTimes};

use super::{CacheState, Source, content_fingerprint};
use crate::test_support::Scratch;

fn source(root: &std::path::Path, name: &str, text: &str) -> Source {
    let source = root.join(name).join("shared.tsv");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, text).unwrap();
    Source {
        source,
        scheme_name: "小鹤・双拼".to_owned(),
        scheme_dir: root.to_owned(),
    }
}

#[test]
fn equal_size_equal_mtime_uses_new_cache_without_touching_old_mapping() {
    let root = Scratch::new("scheme-content-cache");
    let a = source(&root.0, "a", "甲\tjia\t100\n");
    let b = source(&root.0, "b", "乙\tyi\t100\n");
    assert_eq!(a.name(), b.name());
    assert_eq!(a.status(), CacheState::Missing);
    let keep_a = a.load().unwrap();
    let keep_b = b.load().unwrap();
    let original = a
        .managed()
        .versions(content_fingerprint(&a.source).ok())
        .remove(0);
    let original_b = b
        .managed()
        .versions(content_fingerprint(&b.source).ok())
        .remove(0);
    let old_stamp = content_fingerprint(&a.source).unwrap();
    assert_ne!(original, original_b);
    assert_eq!(original.parent(), Some(root.0.join("build").as_path()));
    assert_eq!(original_b.parent(), original.parent());
    assert!(
        original_b
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("小鹤・双拼 [dict-")
    );
    assert_eq!(original.file_name().unwrap(), "小鹤・双拼.ym");
    assert_eq!(original.extension().unwrap(), "ym");
    let mtime = fs::metadata(&a.source).unwrap().modified().unwrap();
    fs::write(&a.source, "假\tjia\t100\n").unwrap();
    File::options()
        .write(true)
        .open(&a.source)
        .unwrap()
        .set_times(FileTimes::new().set_modified(mtime))
        .unwrap();
    assert_eq!(fs::metadata(&a.source).unwrap().modified().unwrap(), mtime);
    assert_ne!(content_fingerprint(&a.source).unwrap(), old_stamp);
    assert_eq!(a.status(), CacheState::Previous);
    assert_eq!(a.load().unwrap().lookup(&["jia"], false)[0].text, "假");
    assert_eq!(keep_a.lookup(&["jia"], false)[0].text, "甲");
    assert_eq!(keep_b.lookup(&["yi"], false)[0].text, "乙");
    assert!(original.is_file());
    assert!(original_b.is_file());
    assert_eq!(a.status(), CacheState::Ready);
    // 手工重建必须能和正在映射的相同内容版本并存。
    let mapped_current = a.load().unwrap();
    a.rebuild().unwrap();
    let versions = a.managed().versions(content_fingerprint(&a.source).ok());
    #[cfg(unix)]
    assert_eq!(versions.len(), 1);
    #[cfg(windows)]
    assert!((1..=2).contains(&versions.len()));
    assert_eq!(mapped_current.lookup(&["jia"], false)[0].text, "假");
    drop(mapped_current);
    drop((keep_a, keep_b));
}

#[test]
fn broken_source_or_cache_preserves_last_known_good_and_legacy_files() {
    let root = Scratch::new("scheme-content-fallback");
    let a = source(&root.0, "a", "甲\tjia\t100\n");
    a.rebuild().unwrap();
    let cached = a
        .managed()
        .versions(content_fingerprint(&a.source).ok())
        .remove(0);
    let unrelated = root.0.join("build/shared-0000000000000000.ym");
    fs::write(&unrelated, b"unrecognized file").unwrap();
    fs::write(&cached, b"damaged container").unwrap();
    assert_eq!(a.status(), CacheState::Missing);
    a.rebuild().unwrap();
    assert_eq!(a.load().unwrap().lookup(&["jia"], false)[0].text, "甲");
    fs::write(&a.source, b"\xff\xff\xff").unwrap();
    assert!(a.rebuild().is_err());
    assert_eq!(a.status(), CacheState::Previous);
    assert_eq!(a.load().unwrap().lookup(&["jia"], false)[0].text, "甲");
    assert_eq!(fs::read(&unrelated).unwrap(), b"unrecognized file");
}

#[test]
fn reserved_and_hostile_display_names_are_single_portable_path_components() {
    let root = Scratch::new("scheme-cache-portable-name");
    let mut a = source(&root.0, "a", "甲\tjia\t100\n");
    for (display, prefix) in [
        ("CON.txt", "_CON.txt.ym"),
        ("LPT¹", "_LPT¹.ym"),
        (" ..\\自然码/<测试>?\u{202e}  ", "_自然码__测试___.ym"),
        ("...", "yima-scheme-cache-portable-name-"),
    ] {
        a.scheme_name = display.to_owned();
        a.rebuild().unwrap();
        let file = a
            .managed()
            .versions(content_fingerprint(&a.source).ok())
            .remove(0);
        assert!(file.starts_with(root.0.join("build")));
        assert!(
            file.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(prefix),
            "{file:?}"
        );
        assert_eq!(a.status(), CacheState::Ready);
    }
    assert_eq!(a.managed().versions(None).len(), 1);
}

#[test]
fn failed_publication_never_prunes_valid_cache_or_unmanaged_files() {
    let root = Scratch::new("scheme-cache-rollback");
    let a = source(&root.0, "a", "甲\tjia\t100\n");
    a.rebuild().unwrap();
    let old_stamp = content_fingerprint(&a.source).unwrap();
    let first = a.managed().versions(None).remove(0);
    let sibling = first.parent().unwrap().join("我的手工词库.ym");
    fs::copy(&first, &sibling).unwrap();
    let legacy = a.legacy_directory().join("src-0123456789abcdef-1234.qj");
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    fs::copy(&first, &legacy).unwrap();
    let attempt = a.managed().publish(
        5,
        |stage| {
            let partial = stage.join("partial.ym");
            fs::write(&partial, b"partial container")?;
            Ok(partial)
        },
        super::open_nonempty,
    );
    assert!(attempt.is_err());
    assert_eq!(a.managed().versions(None), vec![first.clone()]);
    for word in ["假", "家", "佳", "加"] {
        fs::write(&a.source, format!("{word}\tjia\t100\n")).unwrap();
        a.rebuild().unwrap();
    }
    let live = a.managed().versions(None);
    assert_eq!(live.len(), 3);
    assert_eq!(
        live.iter()
            .filter(|path| path.file_name().unwrap() == "小鹤・双拼.ym")
            .count(),
        1
    );
    for backup in live
        .iter()
        .filter(|path| path.file_name().unwrap() != "小鹤・双拼.ym")
    {
        let stem = backup.file_stem().unwrap().to_str().unwrap();
        let date = stem
            .strip_prefix("小鹤・双拼-")
            .unwrap()
            .split('-')
            .next()
            .unwrap();
        assert_eq!(date.len(), 10);
        assert!(date.bytes().all(|byte| byte.is_ascii_digit()));
    }
    let retained = live
        .iter()
        .map(|path| {
            super::open_nonempty(path).unwrap().lookup(&["jia"], false)[0]
                .text
                .to_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(retained, ["加", "佳", "家"]);
    assert!(first.exists());
    assert!(a.managed().versions(Some(old_stamp)).is_empty());
    assert!(sibling.is_file() && legacy.is_file());
    let newest = a.load().unwrap();
    assert_eq!(newest.lookup(&["jia"], false)[0].text, "加");
    drop(newest);
    fs::remove_file(&a.source).unwrap();
    assert_eq!(a.status(), CacheState::Previous);
    assert_eq!(a.load().unwrap().lookup(&["jia"], false)[0].text, "加");
}

#[cfg(unix)]
#[test]
fn never_follows_user_symlink_at_generated_build_directory() {
    let root = Scratch::new("scheme-cache-no-link");
    let a = source(&root.0, "a", "甲\tjia\t100\n");
    let elsewhere = root.0.join("keep");
    fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.0.join("build")).unwrap();
    assert!(a.rebuild().is_err());
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[test]
fn removes_exact_owned_legacy_qj_only_after_matching_replacement() {
    let root = Scratch::new("scheme-cache-exact-migration");
    let a = source(&root.0, "a", "甲\tjia\t100\n");
    let content = content_fingerprint(&a.source).unwrap();
    let legacy = a.legacy_directory();
    fs::create_dir_all(&legacy).unwrap();
    let expected = legacy.join(format!("src-{content:016x}-{:030x}.qj", 1));
    let older = legacy.join(format!("src-{content:016x}-{:030x}.qj", 2));
    let user = legacy.join("用户词库.qj");
    let imported = yima_dictionary::import::import(&a.source, &root.0.join("test-stage")).unwrap();
    let mut bytes = fs::read(&imported.path).unwrap();
    bytes[..yima_format::MAGIC.len()].copy_from_slice(&yima_format::MAGIC_LEGACY);
    fs::write(&expected, bytes).unwrap();
    fs::copy(&expected, &user).unwrap();
    let different = yima_dictionary::Dictionary::parse("假\tjia\t100\n").unwrap();
    different
        .write_qj(&older, &yima_format::Metadata::default())
        .unwrap();

    // 旧文件和新发布版本的正文完全一致才能自动清理；仍不触碰同目录的用户文件。
    assert!(expected.is_file());
    assert_eq!(a.load().unwrap().lookup(&["jia"], false)[0].text, "甲");
    assert!(!expected.exists());
    assert!(older.is_file() && user.is_file() && a.source.is_file());
    assert_eq!(a.managed().versions(Some(content)).len(), 1);
}

#[test]
fn uses_scheme_descriptor_name_and_honors_catalog_rename() {
    let root = Scratch::new("scheme-cache-original-name");
    let dir = root.0.join("custom-id");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("scheme.toml"),
        "name = \"我的双拼\"\ntype = \"shuangpin\"\n",
    )
    .unwrap();
    fs::write(dir.join("words.tsv"), "甲\tjia\t100\n").unwrap();
    let manifest = root.0.join("schemes.toml");
    let base = "[[scheme]]\nid = \"custom-id\"\ntype = \"shuangpin\"\ndicts = [\"words.tsv\"]\n";
    fs::write(&manifest, base).unwrap();
    let one = super::list(&root.0).remove(0);
    assert_eq!(one.scheme_name, "我的双拼");
    assert_eq!(one.load().unwrap().lookup(&["jia"], false)[0].text, "甲");
    // Windows Server 可直接由清单构造请求，当清单未取名时结果应与设置一致。
    let direct = Source {
        scheme_name: String::new(),
        ..one.clone()
    };
    direct.load().unwrap();
    let first = one.managed().versions(None).remove(0);
    assert_eq!(direct.managed().versions(None), vec![first.clone()]);
    assert_eq!(first.file_name().unwrap(), "我的双拼.ym");

    fs::write(&manifest, format!("{base}name = \"改名\"\n")).unwrap();
    let renamed = super::list(&root.0).remove(0);
    renamed.load().unwrap();
    assert_eq!(
        renamed.managed().versions(None)[0].file_name().unwrap(),
        "改名.ym"
    );
}

#[test]
fn current_cache_hit_retries_pruning_leftover_older_versions() {
    let root = Scratch::new("scheme-cache-retry-cleanup");
    let a = source(&root.0, "a", "甲\tjia\t100\n");
    a.rebuild().unwrap();
    fs::write(&a.source, "加\tjia\t100\n").unwrap();
    a.rebuild().unwrap();
    let current = a.managed().versions(None).remove(0);
    let stale = a.managed().duplicate_backup_for_test(&current);
    fs::copy(&current, &stale).unwrap();
    let manual = current.with_file_name("我的文件.ym");
    fs::copy(&current, &manual).unwrap();
    assert_eq!(a.managed().versions(None).len(), 3);

    assert_eq!(a.load().unwrap().lookup(&["jia"], false)[0].text, "加");
    assert!(current.is_file() && manual.is_file());
    assert!(!stale.exists());
    assert_eq!(a.managed().versions(None).len(), 2);
}

#[test]
fn migrates_readable_legacy_folder_only_after_rebuilding_valid_current_cache() {
    let root = Scratch::new("scheme-cache-label-migration");
    let a = source(&root.0, "a", "甲\tjia\t100\n");
    let fingerprint = content_fingerprint(&a.source).unwrap();
    let legacy_file = a.managed().legacy_file_for_test(fingerprint);
    let legacy_dir = legacy_file.parent().unwrap();
    fs::create_dir_all(legacy_dir).unwrap();
    let imported = yima_dictionary::import::import(&a.source, legacy_dir).unwrap();
    fs::rename(imported.path, &legacy_file).unwrap();
    fs::write(&a.source, b"\xff").unwrap();
    assert_eq!(a.load().unwrap().lookup(&["jia"], false)[0].text, "甲");
    assert!(legacy_file.is_file());
    fs::write(&a.source, "甲\tjia\t100\n").unwrap();
    assert_eq!(a.load().unwrap().lookup(&["jia"], false)[0].text, "甲");
    assert!(!legacy_file.exists());
    let new_path = a.managed().versions(None).remove(0);
    assert_eq!(new_path, a.scheme_dir.join("build").join("小鹤・双拼.ym"));
}

#[cfg(windows)]
#[test]
fn windows_locked_current_reads_dated_generation_then_promotes_after_unlock() {
    use std::os::windows::fs::OpenOptionsExt;
    let root = Scratch::new("scheme-cache-locked-flat");
    let a = source(&root.0, "a", "甲\tjia\t100\n");
    a.rebuild().unwrap();
    let current = root.0.join("build/小鹤・双拼.ym");
    // Deny delete sharing even if the memory-mapping backend permits rename.
    let deny_delete = File::options()
        .read(true)
        .share_mode(3)
        .open(&current)
        .unwrap();
    fs::write(&a.source, "加\tjia\t100\n").unwrap();
    let next = a.load().unwrap();
    assert_eq!(next.lookup(&["jia"], false)[0].text, "加");
    assert_eq!(
        yima_dictionary::Dictionary::open_qj(&current)
            .unwrap()
            .lookup(&["jia"], false)[0]
            .text,
        "甲"
    );
    drop((next, deny_delete));
    assert_eq!(a.load().unwrap().lookup(&["jia"], false)[0].text, "加");
    assert_eq!(
        yima_dictionary::Dictionary::open_qj(&current)
            .unwrap()
            .lookup(&["jia"], false)[0]
            .text,
        "加"
    );
}
