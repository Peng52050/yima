use std::fs;
use std::io::{Cursor, Write};
use std::path::PathBuf;

use yima_render::ThemeLibrary;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::error::ImportError;
use super::{ImportedTheme, import_theme_archive};

/// 按 `(文件名, 内容, 是否 deflate)` 拼一个标准 ZIP。
fn build_zip(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for &(name, content, deflate) in files {
        let method = if deflate {
            CompressionMethod::Deflated
        } else {
            CompressionMethod::Stored
        };
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(method),
        )
        .unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn theme_json(id: &str, name: &str) -> Vec<u8> {
    format!(r#"{{ "extends": "yima", "meta": {{ "id": "{id}", "name": "{name}" }} }}"#).into_bytes()
}

fn test_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("yima-qjt-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// 套一层文件夹与平铺两种打包都能导入；同 id 再导入时整个换掉，旧文件不残留。
#[test]
fn imports_wrapped_and_flat_packages_and_replaces_existing() {
    let root = test_root("valid");
    let themes_dir = root.join("themes");

    let wrapped = root.join("peach.qjt");
    fs::write(
        &wrapped,
        build_zip(&[
            ("peach/theme.json", &theme_json("peach", "蜜桃"), true),
            ("peach/status.json", br#"{ "radius": 4 }"#, false),
            ("__MACOSX/peach/._theme.json", b"junk", false),
        ]),
    )
    .unwrap();
    let imported = import_theme_archive(&wrapped, &themes_dir).unwrap();
    assert_eq!(
        imported,
        ImportedTheme {
            id: "peach".into(),
            changed_ids: vec!["peach".into()],
            name: "蜜桃".into(),
        }
    );
    assert!(themes_dir.join("peach/status.json").is_file());
    let library = ThemeLibrary::load(Some(&themes_dir));
    assert!(library.themes().iter().any(|theme| theme.id() == "peach"));

    let flat = root.join("peach-v2.qjt");
    fs::write(
        &flat,
        build_zip(&[("theme.json", &theme_json("peach", "蜜桃 v2"), true)]),
    )
    .unwrap();
    assert_eq!(
        import_theme_archive(&flat, &themes_dir).unwrap().name,
        "蜜桃 v2"
    );
    assert!(!themes_dir.join("peach/status.json").exists());

    let _ = fs::remove_dir_all(&root);
}

/// 路径穿越、内置主题与外观词重名、损坏的归档都拒收，主题目录里不留下临时目录。
#[test]
fn rejects_unsafe_reserved_and_corrupt_packages() {
    let root = test_root("reject");
    let themes_dir = root.join("themes");
    let import = |file: &str, zip: Vec<u8>| {
        let path = root.join(file);
        fs::write(&path, zip).unwrap();
        import_theme_archive(&path, &themes_dir)
    };

    let traversal = import(
        "bad-path.qjt",
        build_zip(&[
            ("../evil.txt", b"x", false),
            ("theme.json", &theme_json("good", "Good"), false),
        ]),
    );
    assert!(matches!(traversal, Err(ImportError::UnsafePath(_))));

    let builtin = import(
        "system-blue.qjt",
        build_zip(&[(
            "system-blue/theme.json",
            &theme_json("system-blue", "Fake"),
            true,
        )]),
    );
    assert!(matches!(builtin, Err(ImportError::Id(_))));

    let reserved = import(
        "dark.qjt",
        build_zip(&[("dark/theme.json", &theme_json("dark", "Dark"), true)]),
    );
    assert!(matches!(reserved, Err(ImportError::Id(_))));

    let missing = import(
        "no-theme.qjt",
        build_zip(&[
            ("a/status.json", b"{}", false),
            ("b/panel.json", b"{}", false),
        ]),
    );
    assert!(matches!(missing, Err(ImportError::NoThemeJson)));

    let corrupt = import("corrupt.qjt", b"not a zip archive".to_vec());
    assert!(matches!(corrupt, Err(ImportError::Invalid(_))));

    let leftovers = fs::read_dir(&themes_dir)
        .map(|dir| dir.count())
        .unwrap_or(0);
    assert_eq!(leftovers, 0);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn missing_image_invalid_font_and_active_replacement_are_not_installed() {
    let root = test_root("assets");
    let themes = root.join("themes");
    let source = root.join("example.qjt");
    let prior = root.join("prior.qjt");
    fs::write(
        &prior,
        build_zip(&[("theme.json", &theme_json("peach", "Prior"), true)]),
    )
    .unwrap();
    import_theme_archive(&prior, &themes).unwrap();

    let image = br#"{ "meta": { "id": "peach", "name": "Missing image" },
        "windows": { "vertical": { "fill": { "image": "images/not-there.png" } } } }"#;
    fs::write(&source, build_zip(&[("theme.json", image, true)])).unwrap();
    assert!(
        matches!(import_theme_archive(&source, &themes), Err(ImportError::ThemeJson(message))
        if message.contains("images/not-there.png"))
    );

    let font = br#"{ "meta": { "id": "peach", "name": "Invalid font" },
        "fonts": [{ "file": "fonts/invalid.ttf" }] }"#;
    fs::write(
        &source,
        build_zip(&[
            ("theme.json", font, true),
            ("fonts/invalid.ttf", b"not a font", true),
        ]),
    )
    .unwrap();
    assert!(
        matches!(import_theme_archive(&source, &themes), Err(ImportError::ThemeJson(message))
        if message.contains("invalid.ttf"))
    );

    let same_id = theme_json("peach", "Valid but not applied");
    fs::write(&source, build_zip(&[("theme.json", &same_id, true)])).unwrap();
    assert!(
        matches!(super::import_theme_archive_with_active(&source, &themes, Some("peach")),
        Err(ImportError::Active(id)) if id == "peach")
    );
    assert_eq!(
        ThemeLibrary::load(Some(&themes))
            .resolve("peach", false)
            .name(),
        "Prior"
    );
    assert_eq!(fs::read_dir(themes).unwrap().count(), 1);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn oversized_archives_and_invalid_pack_members_leave_no_installed_theme() {
    let root = test_root("limits");
    let themes = root.join("themes");
    let source = root.join("overflow.zip");
    let content = vec![b'x'; super::MAX_UNCOMPRESSED_BYTES];
    let new_theme = theme_json("new", "A new theme");
    fs::write(
        &source,
        build_zip(&[
            ("theme.json", &new_theme, true),
            ("extra.txt", &content, true),
        ]),
    )
    .unwrap();
    assert!(matches!(
        import_theme_archive(&source, &themes),
        Err(ImportError::Invalid(_))
    ));
    fs::write(
        &source,
        build_zip(&[
            ("good/theme.json", &theme_json("good", "Good"), true),
            (
                "wrong/theme.json",
                &theme_json("different", "Different"),
                true,
            ),
        ]),
    )
    .unwrap();
    assert!(matches!(
        import_theme_archive(&source, &themes),
        Err(ImportError::Id(_))
    ));
    assert_eq!(fs::read_dir(themes).unwrap().count(), 0);
    let _ = fs::remove_dir_all(root);
}
