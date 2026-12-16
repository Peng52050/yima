//! 导入形码词库：用户自己的五笔词条（`词\t编码\t词频`，或第二列是编码的 Rime `.dict.yaml`），
//! 规整成 TSV 存进形码词库目录，载入方案时跟随包码表合在一起。
//!
//! 文件第一行记着是给哪套形码方案的（`# scheme: wubi86`）：别的方案编码对不上，不往里合。

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{Imported, rime, strip_extensions};
use crate::code_table::CodeTable;
use crate::error::DictionaryError;
use crate::{CodeBoundaries, check_code_boundaries};

const SCHEME_HEADER: &str = "# scheme:";
static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

/// 把 `source` 导入到 `dest_dir`，记成方案 `scheme` 的词；仅同方案的同名词库可覆盖。
pub fn import_code_words(
    source: &Path,
    dest_dir: &Path,
    scheme: &str,
) -> Result<Imported, DictionaryError> {
    import_impl(source, dest_dir, scheme, false).map(|(file, _)| file)
}

/// 静态检查本次导入的编码集合，与同码重词分开报告。
#[derive(Debug, Clone)]
pub struct CodeWordsDiagnostics {
    pub same_code_groups: usize,
    pub boundaries: CodeBoundaries,
    pub backup: Option<PathBuf>,
}

pub fn import_code_words_with_diagnostics(
    source: &Path,
    dest_dir: &Path,
    scheme: &str,
) -> Result<(Imported, CodeWordsDiagnostics), DictionaryError> {
    import_impl(source, dest_dir, scheme, true)
        .map(|(file, report)| (file, report.expect("请求诊断时会返回报告")))
}

fn import_impl(
    source: &Path,
    dest_dir: &Path,
    scheme: &str,
    diagnose: bool,
) -> Result<(Imported, Option<CodeWordsDiagnostics>), DictionaryError> {
    let stem = source
        .file_name()
        .and_then(|n| n.to_str())
        .map(strip_extensions)
        .filter(|s| !s.is_empty())
        .ok_or(DictionaryError::Corrupt("source has no usable file name"))?;
    let text = std::fs::read_to_string(source)?;
    let body = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let (tsv, name) = if rime::looks_like_rime(body) {
        let parsed = rime::to_tsv(body);
        (std::borrow::Cow::Owned(parsed.tsv), parsed.name)
    } else {
        (std::borrow::Cow::Borrowed(body), None)
    };
    // 拼音多音节用空格分开；显式形码入口不能略过这些行后只导入单字。
    if tsv
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split('\t').nth(1))
        .any(|code| code.trim().contains(char::is_whitespace))
    {
        return Err(DictionaryError::SpacedShapeCode);
    }
    let table = CodeTable::parse(&tsv)?;
    if table.is_empty() {
        return Err(DictionaryError::NoCodeEntries);
    }
    let mut out = format!("{SCHEME_HEADER} {scheme}\n");
    for line in tsv.lines().map(str::trim) {
        if !line.is_empty() && !line.starts_with('#') {
            out.push_str(line);
            out.push('\n');
        }
    }
    std::fs::create_dir_all(dest_dir)?;
    let target = dest_dir.join(format!("{stem}.tsv"));
    let mut backup = None;
    if target.is_file() {
        if code_words_scheme(&target).as_deref() != Some(scheme) {
            return Err(DictionaryError::ShapeDictionaryScopeConflict);
        }
        let previous = target.with_extension("tsv.previous");
        let bytes = std::fs::read(&target)?;
        replace_file(&previous, &bytes)?;
        backup = Some(previous);
    }
    replace_file(&target, out.as_bytes())?;
    let report = diagnose.then(|| {
        let mut previous = "";
        let mut last_group_counted = false;
        let mut same_code_groups = 0;
        // CodeTable 按码排序，并且已去重同词同码。
        for (_, code) in table.codes_with_lines() {
            if code == previous {
                if !last_group_counted {
                    same_code_groups += 1;
                    last_group_counted = true;
                }
            } else {
                previous = code;
                last_group_counted = false;
            }
        }
        CodeWordsDiagnostics {
            same_code_groups,
            boundaries: check_code_boundaries(table.codes_with_lines().map(|(_, code)| code)),
            backup,
        }
    });
    Ok((
        Imported {
            path: target,
            name: name.unwrap_or(stem),
            entries: table.len(),
        },
        report,
    ))
}

fn replace_file(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    let name = format!(
        ".yima-code-{}-{}.tmp",
        std::process::id(),
        NEXT_FILE.fetch_add(1, Ordering::Relaxed)
    );
    let temp = path.with_file_name(name);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        let mut file = file;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// 形码词库是给哪套方案的：读第一行；没写的是 86 五笔（手放进目录的）。
pub fn code_words_scheme(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut first = String::new();
    BufReader::new(file).read_line(&mut first).ok()?;
    Some(
        first
            .trim()
            .strip_prefix(SCHEME_HEADER)
            .map_or("wubi86", str::trim)
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_wubi_words_with_the_scheme_header() {
        let dir = std::env::temp_dir().join(format!("yima-code-words-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("wubi-test.tsv");
        std::fs::write(&source, "# 形码码表\r\n拉混\truji\t1\r\n逸码\tgetu\t1\r\n").unwrap();
        let imported = import_code_words(&source, &dir.join("code_dicts"), "wubi86").unwrap();
        assert_eq!(imported.path.file_name().unwrap(), "wubi-test.tsv");
        assert_eq!(imported.entries, 2);
        assert_eq!(code_words_scheme(&imported.path).as_deref(), Some("wubi86"));
        let table = CodeTable::from_path(&imported.path).unwrap();
        assert_eq!(table.lookup("getu", 10)[0].text, "逸码");

        let bare = dir.join("bare.tsv");
        std::fs::write(&bare, "逸码\tgetu\t1\n").unwrap();
        assert_eq!(code_words_scheme(&bare).as_deref(), Some("wubi86"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn rejects_spaced_pinyin_without_importing_single_character_subset() {
        let dir = std::env::temp_dir().join(format!("yima-code-pinyin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("words.tsv");
        let destination = dir.join("code_dicts");
        std::fs::write(&source, "开发\tkai fa\t100\n的\tde\t100\n").unwrap();

        assert!(matches!(
            import_code_words(&source, &destination, "wubi86"),
            Err(DictionaryError::SpacedShapeCode)
        ));
        assert!(!destination.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cannot_reassign_existing_dictionary_by_importing_same_name() {
        let dir = std::env::temp_dir().join(format!("yima-code-scope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("mine.tsv");
        let destination = dir.join("code_dicts");
        std::fs::write(&source, "开发\tgant\t100\n").unwrap();
        let original = import_code_words(&source, &destination, "wubi86").unwrap();
        let before = std::fs::read(&original.path).unwrap();

        std::fs::write(&source, "开发\tqwer\t100\n").unwrap();
        assert!(matches!(
            import_code_words(&source, &destination, "yima"),
            Err(DictionaryError::ShapeDictionaryScopeConflict)
        ));
        assert_eq!(std::fs::read(&original.path).unwrap(), before);
        assert!(!original.path.with_extension("tsv.previous").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reports_same_code_separately_and_backs_up_previous_bytes() {
        let dir = std::env::temp_dir().join(format!("yima-code-audit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("audit.tsv");
        let destination = dir.join("code_dicts");
        std::fs::write(
            &source,
            "前	za	9
",
        )
        .unwrap();
        let first = import_code_words(&source, &destination, "yima").unwrap();
        let before = std::fs::read(&first.path).unwrap();
        std::fs::write(
            &source,
            "甲	aab	9
乙	aab	8
丙	aaba	7
丁	ab	6
",
        )
        .unwrap();
        let (after, report) =
            import_code_words_with_diagnostics(&source, &destination, "yima").unwrap();
        assert_eq!(after.entries, 4);
        assert_eq!(report.same_code_groups, 1);
        assert!(
            matches!(report.boundaries, CodeBoundaries::Ambiguous { ref keys, .. } if keys == "aabaab")
        );
        assert_eq!(std::fs::read(report.backup.unwrap()).unwrap(), before);
        assert_ne!(std::fs::read(after.path).unwrap(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
