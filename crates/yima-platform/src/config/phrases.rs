//! `[[custom_phrases]]` 逐条读：写错的一条只丢它自己，其余短语与整份配置照常生效。
//! 读配置与偏好设置保存走同一套判定，保存时写错的条目原样留在文件里。

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use toml_edit::DocumentMut;
use yima_core::CustomPhrase;
use yima_core::custom_phrase::{DEFAULT_WEIGHT, WEIGHTS, resolve_phrase_code, validate_phrases};

use super::{Config, write_file};
use crate::i18n::{tr, tr_args};

pub const MAX_PHRASE_IMPORT_BYTES: usize = 2 * 1024 * 1024;
const MAX_PHRASE_IMPORT_ROWS: usize = 4096;
pub const USE_PHRASE_BIN_FILE: &str = "use_phrase.ymphr";
const PHRASE_BIN_MAGIC: &[u8; 8] = b"YMPHR001";
const MAX_PHRASE_BIN_BYTES: u64 = 16 * 1024 * 1024;

pub fn custom_phrases_bin_path(config_path: &Path) -> Option<PathBuf> {
    config_path.parent().map(|dir| {
        dir.join("schemes")
            .join(yima_core::SYMBOLS_SHARED_DIR)
            .join(USE_PHRASE_BIN_FILE)
    })
}

fn encode_phrases_bin(phrases: &[CustomPhrase]) -> Result<Vec<u8>, String> {
    validate_phrases(phrases)?;
    let mut buf = Vec::with_capacity(64 + phrases.len() * 32);
    buf.extend_from_slice(PHRASE_BIN_MAGIC);
    buf.extend_from_slice(&(phrases.len() as u32).to_le_bytes());
    for phrase in phrases {
        let code_len =
            u16::try_from(phrase.code.len()).map_err(|_| "自定义短语编码过长".to_owned())?;
        let text_len =
            u32::try_from(phrase.text.len()).map_err(|_| "自定义短语正文过长".to_owned())?;
        let scheme = phrase.scheme.as_deref().unwrap_or("");
        let scheme_len =
            u16::try_from(scheme.len()).map_err(|_| "自定义短语方案名过长".to_owned())?;
        buf.extend_from_slice(&code_len.to_le_bytes());
        buf.extend_from_slice(phrase.code.as_bytes());
        buf.extend_from_slice(&text_len.to_le_bytes());
        buf.extend_from_slice(phrase.text.as_bytes());
        buf.extend_from_slice(&phrase.weight.to_le_bytes());
        buf.push(u8::from(phrase.enabled));
        buf.extend_from_slice(&scheme_len.to_le_bytes());
        buf.extend_from_slice(scheme.as_bytes());
    }
    Ok(buf)
}

fn decode_phrases_bin(bytes: &[u8]) -> Option<Vec<CustomPhrase>> {
    if bytes.len() < 12 || &bytes[..8] != PHRASE_BIN_MAGIC {
        return None;
    }
    let mut pos = 8usize;
    let count = u32::from_le_bytes(bytes[pos..pos + 4].try_into().ok()?) as usize;
    if count > MAX_PHRASE_IMPORT_ROWS * 4 {
        return None;
    }
    pos += 4;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let code_len = u16::from_le_bytes(bytes.get(pos..pos + 2)?.try_into().ok()?) as usize;
        pos += 2;
        let code = std::str::from_utf8(bytes.get(pos..pos + code_len)?).ok()?.to_owned();
        pos += code_len;
        let text_len = u32::from_le_bytes(bytes.get(pos..pos + 4)?.try_into().ok()?) as usize;
        pos += 4;
        let text = std::str::from_utf8(bytes.get(pos..pos + text_len)?).ok()?.to_owned();
        pos += text_len;
        let weight = u32::from_le_bytes(bytes.get(pos..pos + 4)?.try_into().ok()?);
        pos += 4;
        let enabled = match *bytes.get(pos)? {
            0 => false,
            1 => true,
            _ => return None,
        };
        pos += 1;
        let scheme_len = u16::from_le_bytes(bytes.get(pos..pos + 2)?.try_into().ok()?) as usize;
        pos += 2;
        let scheme_raw = std::str::from_utf8(bytes.get(pos..pos + scheme_len)?).ok()?;
        pos += scheme_len;
        let scheme = (!scheme_raw.trim().is_empty()).then(|| scheme_raw.to_owned());
        out.push(CustomPhrase {
            code,
            text,
            weight,
            enabled,
            scheme,
        });
    }
    if pos != bytes.len() || validate_phrases(&out).is_err() {
        return None;
    }
    Some(out)
}

fn write_phrases_bin(bin_path: &Path, phrases: &[CustomPhrase]) -> Result<(), String> {
    let bytes = encode_phrases_bin(phrases)?;
    if bytes.len() as u64 > MAX_PHRASE_BIN_BYTES {
        return Err("自定义短语二进制缓存超过大小上限".to_owned());
    }
    if let Some(dir) = bin_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    yima_core::storage::write_atomic_strict(bin_path, |writer| writer.write_all(&bytes))
        .map_err(|e| e.to_string())
}

impl Config {
    pub(super) fn load_or_migrate_phrase_bin(&mut self, config_path: &Path) {
        let Some(bin_path) = custom_phrases_bin_path(config_path) else {
            return;
        };
        if let Ok(meta) = std::fs::metadata(&bin_path)
            && meta.is_file()
            && meta.len() <= MAX_PHRASE_BIN_BYTES
            && let Ok(bytes) = std::fs::read(&bin_path)
            && let Some(decoded) = decode_phrases_bin(&bytes)
        {
            self.custom_phrases = decoded;
            return;
        }
        if !self.custom_phrases.is_empty() {
            let _ = write_phrases_bin(&bin_path, &self.custom_phrases);
        }
    }

    /// 保存自定义短语列表到 `schemes/public/use_phrase.ymphr`，冲突时不修改文件。
    pub fn set_custom_phrases(
        path: &Path,
        phrases: &[yima_core::CustomPhrase],
    ) -> Result<(), String> {
        validate_phrases(phrases)?;
        if let Some(bin_path) = custom_phrases_bin_path(path) {
            write_phrases_bin(&bin_path, phrases)?;
        }
        let source = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        let mut document: DocumentMut = source.parse::<DocumentMut>().map_err(|e| e.to_string())?;
        let existing = document
            .get("custom_phrases")
            .and_then(toml_edit::Item::as_array_of_tables)
            .cloned()
            .unwrap_or_default();
        if existing.is_empty() {
            return Ok(());
        }
        // 读配置时跳过的条目界面上看不到，保存时原样留在 config.toml，其余有效项统一由 use_phrase.ymphr 托管。
        let checked = check(existing.iter().map(|table| {
            toml::from_str::<yima_core::CustomPhrase>(&table.to_string())
                .map_err(|e| e.message().to_owned())
        }));
        let mut skipped = toml_edit::ArrayOfTables::new();
        for (table, item) in existing.iter().zip(&checked) {
            if item.is_err() {
                skipped.push(table.clone());
            }
        }
        if skipped.is_empty() {
            document.remove("custom_phrases");
        } else {
            document["custom_phrases"] = toml_edit::Item::ArrayOfTables(skipped);
        }
        write_file(path, &document.to_string()).map_err(|e| e.to_string())
    }
}

/// 按顺序判定每一条：读不成短语、输入码或权重不合法、与前面的条目同码同文本的，给出原因（界面语言写的）。
pub(super) fn check(
    items: impl IntoIterator<Item = Result<CustomPhrase, String>>,
) -> Vec<Result<CustomPhrase, String>> {
    let mut seen = std::collections::BTreeSet::new();
    items
        .into_iter()
        .map(|item| {
            let phrase = item?;
            validate_phrases(std::slice::from_ref(&phrase))?;
            if !seen.insert((phrase.code.clone(), phrase.text.clone())) {
                // 沿用共享校验的重复提示。
                return validate_phrases(&[phrase.clone(), phrase.clone()]).map(|()| phrase);
            }
            Ok(phrase)
        })
        .collect()
}

/// 读配置用：写错的条目记一条警告后跳过（第几条从 1 数，与文件里的顺序一致）。
pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<CustomPhrase>, D::Error> {
    let items = Vec::<toml::Value>::deserialize(deserializer)?;
    let checked = check(items.into_iter().map(|item| {
        item.try_into::<CustomPhrase>()
            .map_err(|e| e.message().to_owned())
    }));
    Ok(checked
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            item.map_err(|reason| {
                tracing::warn!(entry = index + 1, %reason, "自定义短语有一条写错，已跳过，其余设置照常生效");
            })
            .ok()
        })
        .collect())
}

/// 导出的文件：只有 `[[custom_phrases]]` 的一份 TOML，与配置文件里的写法相同（能存多行短语，TSV 存不了），
/// 用文本编辑器打开也能改；[`import_phrases`] 读回。
pub fn export_phrases(phrases: &[CustomPhrase]) -> String {
    let mut tables = toml_edit::ArrayOfTables::new();
    for phrase in phrases {
        let mut table = toml_edit::Table::new();
        table["code"] = toml_edit::value(phrase.code.as_str());
        table["text"] = toml_edit::value(phrase.text.as_str());
        table["weight"] = toml_edit::value(i64::from(phrase.weight));
        table["enabled"] = toml_edit::value(phrase.enabled);
        tables.push(table);
    }
    let mut document = toml_edit::DocumentMut::new();
    document["custom_phrases"] = toml_edit::Item::ArrayOfTables(tables);
    format!(
        "# 逸码自定义短语，在设置程序「自定义短语」页导入；写法与配置文件里的 [[custom_phrases]] 相同\n\n{document}"
    )
}
/// 读导出的短语文件里的 `[[custom_phrases]]`：返回读得出的短语，与写错跳过的每一条在哪、为什么（按文件顺序，界面语言写的，
/// 用户照着改文件：码里带数字这类错不说原因就只知道「几条写错」，#857）。
/// 读不成 TOML 的按「文字、Tab、输入码、Tab、权重」一行一条读（Rime `custom_phrase.txt` 的写法，方便从别的输入法搬）。
/// 整份配置文件不收：设置与短语各自导入，免得用户以为导了短语、设置也跟着变了。
pub fn import_phrases(source: &str) -> Result<(Vec<CustomPhrase>, Vec<String>), String> {
    if source.len() > MAX_PHRASE_IMPORT_BYTES {
        return Err(tr("phrase_file.limit").to_owned());
    }
    // 「UTF-8 带 BOM」存的短语文件：不去掉，第一条短语的文字就带着看不见的 U+FEFF
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let Ok(mut table) = source.parse::<toml::Table>() else {
        return import_tsv(source);
    };
    let items = match table.remove("custom_phrases") {
        Some(toml::Value::Array(items)) => items,
        _ if table.is_empty() => return import_tsv(source),
        _ => return Err(tr("phrase_file.empty").to_owned()),
    };
    if !table.is_empty() {
        return Err(tr("phrase_file.is_config").to_owned());
    }
    if items.len() > MAX_PHRASE_IMPORT_ROWS {
        return Err(tr("phrase_file.limit").to_owned());
    }
    let checked = check(items.into_iter().map(|item| {
        item.try_into::<CustomPhrase>()
            .map_err(|e| e.message().to_owned())
    }));
    Ok(split(checked.into_iter().enumerate().map(
        |(index, item)| {
            item.map_err(|reason| {
                tr_args(
                    "phrase_file.skipped_entry",
                    &[("entry", &(index + 1)), ("reason", &reason)],
                )
            })
        },
    )))
}

/// 读出来的短语与跳过的说明分开。
fn split(
    items: impl Iterator<Item = Result<CustomPhrase, String>>,
) -> (Vec<CustomPhrase>, Vec<String>) {
    let mut phrases = Vec::new();
    let mut skipped = Vec::new();
    for item in items {
        match item {
            Ok(phrase) => phrases.push(phrase),
            Err(reason) => skipped.push(reason),
        }
    }
    (phrases, skipped)
}

/// 「文字、Tab、输入码、Tab、权重」一行一条，权重可省；`#` 开头的行与 Rime 文件头（`---` 到 `...`）跳过。
/// 权重夹到 [`WEIGHTS`] 里（Rime 的权重常上千），没写用缺省；一行里换行写不进去，多行短语请用导出的 TOML。
fn import_tsv(source: &str) -> Result<(Vec<CustomPhrase>, Vec<String>), String> {
    let mut header = false;
    let mut reading_columns = false;
    let mut columns = Vec::new();
    let mut items = Vec::new();
    let mut places = Vec::new();
    for (number, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed == "---" && items.is_empty() && !header {
            header = true;
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if header {
            if trimmed == "..." {
                header = false;
                reading_columns = false;
                if !columns.is_empty() && !valid_columns(&columns) {
                    return Err(tr("phrase_file.columns").to_owned());
                }
            } else if let Some(declared) = trimmed.strip_prefix("columns:") {
                let declared = declared.split('#').next().unwrap_or_default().trim();
                if declared.is_empty() {
                    reading_columns = true;
                } else {
                    let inline = declared
                        .strip_prefix('[')
                        .and_then(|row| row.strip_suffix(']'))
                        .ok_or_else(|| tr("phrase_file.columns").to_owned())?;
                    columns.extend(inline.split(',').map(column_name));
                    reading_columns = false;
                }
            } else if reading_columns {
                if let Some(name) = trimmed.strip_prefix('-') {
                    columns.push(column_name(name));
                } else {
                    reading_columns = false;
                }
            }
            continue;
        }
        if items.len() >= MAX_PHRASE_IMPORT_ROWS {
            return Err(tr("phrase_file.limit").to_owned());
        }
        let fields: Vec<_> = line.splitn(9, '\t').collect();
        let get = |name: &str, default: usize| {
            if columns.is_empty() {
                fields.get(default).copied()
            } else {
                columns
                    .iter()
                    .position(|column| column == name)
                    .and_then(|index| fields.get(index).copied())
            }
        };
        let text = get("text", 0).unwrap_or_default();
        places.push((number + 1, text.to_owned()));
        items.push(import_row(text, get("code", 1), get("weight", 2)));
    }
    if header {
        return Err(tr("phrase_file.columns").to_owned());
    }
    if items.is_empty() {
        return Err(tr("phrase_file.unreadable").to_owned());
    }
    let checked = check(items);
    Ok(split(checked.into_iter().zip(places).map(
        |(item, (line, text))| {
            item.map_err(|reason| {
                tr_args(
                    "phrase_file.skipped_line",
                    &[
                        ("line", &line),
                        ("text", &shortened(&text)),
                        ("reason", &reason),
                    ],
                )
            })
        },
    )))
}

/// 跳过的说明里引用那行文字：长的只留开头几个字。
fn shortened(text: &str) -> String {
    const SHOWN: usize = 10;
    match text.char_indices().nth(SHOWN) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn column_name(raw: &str) -> String {
    raw.split('#')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_matches(['\'', '"'])
        .to_owned()
}

fn valid_columns(columns: &[String]) -> bool {
    let unique: std::collections::HashSet<_> = columns.iter().collect();
    columns.len() <= 4
        && unique.len() == columns.len()
        && columns.iter().any(|name| name == "text")
        && columns
            .iter()
            .all(|name| matches!(name.as_str(), "text" | "code" | "weight" | "stem"))
}

fn import_row(
    text: &str,
    raw_code: Option<&str>,
    raw_weight: Option<&str>,
) -> Result<CustomPhrase, String> {
    let raw_code = raw_code.map(str::trim).unwrap_or_default();
    let mut pieces = raw_code.split_ascii_whitespace();
    let code = if pieces.clone().count() > 1 {
        if !pieces.all(yima_core::parser::is_syllable) {
            return Err(tr("phrase_file.columns").to_owned());
        }
        raw_code.split_ascii_whitespace().collect::<String>()
    } else {
        raw_code.to_owned()
    };
    let code = resolve_phrase_code(&code, text)?;
    Ok(CustomPhrase {
        weight: raw_weight
            .and_then(|weight| weight.trim().trim_end_matches('%').parse::<u64>().ok())
            .map_or(DEFAULT_WEIGHT, |weight| {
                weight.clamp(u64::from(*WEIGHTS.start()), u64::from(*WEIGHTS.end())) as u32
            }),
        ..CustomPhrase::new(&code, text)
    })
}

#[cfg(test)]
mod rime_tests {
    use super::*;

    #[test]
    fn reads_rime_headers_and_explicit_or_derived_codes() {
        let source =
            "\u{feff}# custom_phrase.txt\n你好\tni hao\t2000\n中国\t\t12\n世界\n同码\tABC\n";
        let (phrases, skipped) = import_phrases(source).unwrap();
        assert_eq!(phrases.len(), 3);
        assert_eq!(
            phrases.iter().map(|p| p.code.as_str()).collect::<Vec<_>>(),
            ["nihao", "zhongguo", "shijie"]
        );
        assert_eq!(phrases[0].weight, 999);
        assert_eq!(phrases[1].weight, 12);
        assert_eq!(skipped.len(), 1);

        let (phrases, skipped) = import_phrases(
            "---\nname: test\ncolumns: [code, text, weight, stem]\n...\nni hao\t您好\t77\t\n",
        )
        .unwrap();
        assert!(skipped.is_empty());
        assert_eq!(phrases[0].code, "nihao");
        assert_eq!(phrases[0].text, "您好");
        assert_eq!(phrases[0].weight, 77);

        let (phrases, skipped) =
            import_phrases("---\nname: test\ncolumns:\n  - text\n  - code\n...\n您好\tni hao\n")
                .unwrap();
        assert!(skipped.is_empty());
        assert_eq!(phrases[0].code, "nihao");
        assert!(import_phrases("---\ncolumns: [weight, code]\n...\n99\tnihao").is_err());
    }

    #[test]
    fn ordinary_tsv_punctuation_text_survives_settings_write_and_engine_reload() {
        let (phrases, skipped) = import_phrases("e.g.\teg\n").unwrap();
        assert!(skipped.is_empty());
        assert_eq!(phrases, [CustomPhrase::new("eg", "e.g.")]);

        let temp = std::env::temp_dir().join(format!(
            "yima-rime-eg-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir(&temp).unwrap();
        let config_file = temp.join("config.toml");
        Config::set_custom_phrases(&config_file, &phrases).unwrap();
        let loaded = Config::load(&config_file).unwrap();
        assert_eq!(loaded.custom_phrases, phrases);

        let base = yima_dictionary::Dictionary::parse("饿\te\t900000\n哥\tge\t900000\n").unwrap();
        let mut engine = yima_core::Engine::new(base);
        engine.set_input("eg");
        assert!(
            !engine
                .query()
                .unwrap()
                .candidates
                .items
                .iter()
                .any(|item| item.text == "e.g.")
        );
        engine.set_custom_phrases(loaded.custom_phrases).unwrap();
        for english in [false, true] {
            engine.set_english_mode(english);
            engine.set_input("eg");
            let candidate = engine.query().unwrap().candidates.items.remove(0);
            assert_eq!(candidate.text, "e.g.");
            assert_eq!(candidate.kind, yima_core::CandidateKind::Custom(1));
            assert_eq!(engine.commit(&candidate), "e.g.");
            assert!(engine.composition().is_empty());
        }
        std::fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn toml_missing_code_is_derived_and_import_is_bounded() {
        let (phrases, skipped) = import_phrases("[[custom_phrases]]\ntext = \"你好\"\n").unwrap();
        assert!(skipped.is_empty());
        assert_eq!(phrases[0].code, "nihao");
        let exported = export_phrases(&phrases);
        assert_eq!(import_phrases(&exported).unwrap().0, phrases);
        assert!(import_phrases(&"x".repeat(MAX_PHRASE_IMPORT_BYTES + 1)).is_err());
        assert!(import_phrases(&"甲\tab\n".repeat(MAX_PHRASE_IMPORT_ROWS + 1)).is_err());
    }

    #[test]
    fn writes_use_phrase_bin_and_migrates_legacy_toml() {
        let temp = std::env::temp_dir().join(format!(
            "yima-use-phrase-bin-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(&temp).unwrap();
        let cfg = temp.join("config.toml");
        std::fs::write(
            &cfg,
            "[[custom_phrases]]\ncode = \"yw\"\ntext = \"逸码词库\"\nweight = 1\nenabled = true\n",
        )
        .unwrap();

        let loaded = Config::load(&cfg).unwrap();
        assert_eq!(loaded.custom_phrases.len(), 1);
        assert_eq!(loaded.custom_phrases[0].text, "逸码词库");
        let bin = custom_phrases_bin_path(&cfg).unwrap();
        assert!(bin.is_file());
        assert!(std::fs::read(&bin).unwrap().starts_with(b"YMPHR001"));

        let next = vec![CustomPhrase::new("cs", "二进制短语")];
        Config::set_custom_phrases(&cfg, &next).unwrap();
        let toml_text = std::fs::read_to_string(&cfg).unwrap();
        assert!(!toml_text.contains("custom_phrases"));
        assert_eq!(Config::load(&cfg).unwrap().custom_phrases, next);
        let _ = std::fs::remove_dir_all(&temp);
    }
}
