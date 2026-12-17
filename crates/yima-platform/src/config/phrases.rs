//! `[[custom_phrases]]` 逐条读：写错的一条只丢它自己，其余短语与整份配置照常生效。
//! 读配置与偏好设置保存走同一套判定，保存时写错的条目原样留在文件里。

use std::path::Path;

use serde::Deserialize;
use toml_edit::DocumentMut;
use yima_core::CustomPhrase;
use yima_core::custom_phrase::{DEFAULT_WEIGHT, WEIGHTS, resolve_phrase_code, validate_phrases};

use super::{Config, TEMPLATE, write_file};
use crate::i18n::{tr, tr_args};

pub const MAX_PHRASE_IMPORT_BYTES: usize = 2 * 1024 * 1024;
const MAX_PHRASE_IMPORT_ROWS: usize = 4096;

impl Config {
    /// 保存自定义短语列表，冲突时不修改文件。
    pub fn set_custom_phrases(
        path: &Path,
        phrases: &[yima_core::CustomPhrase],
    ) -> Result<(), String> {
        yima_core::custom_phrase::validate_phrases(phrases)?;
        let source = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => TEMPLATE.to_owned(),
            Err(e) => return Err(e.to_string()),
        };
        let mut document: DocumentMut = source.parse::<DocumentMut>().map_err(|e| e.to_string())?;
        let existing = document
            .get("custom_phrases")
            .and_then(toml_edit::Item::as_array_of_tables)
            .cloned()
            .unwrap_or_default();
        // 读配置时跳过的条目界面上看不到，保存时原样留在文件里，等用户自己改
        let checked = check(existing.iter().map(|table| {
            toml::from_str::<yima_core::CustomPhrase>(&table.to_string())
                .map_err(|e| e.message().to_owned())
        }));
        let mut old = toml_edit::ArrayOfTables::new();
        let mut skipped = Vec::new();
        for (table, item) in existing.iter().zip(&checked) {
            if item.is_ok() {
                old.push(table.clone());
            } else {
                skipped.push(table.clone());
            }
        }
        let mut used = std::collections::BTreeSet::new();
        // 先按输入码和文本匹配，重排或删除时注释跟随原规则。
        let mut matches: Vec<_> = phrases
            .iter()
            .map(|p| {
                let found = old
                    .iter()
                    .enumerate()
                    .find(|(_, t)| {
                        t.get("code").and_then(toml_edit::Item::as_str) == Some(p.code.as_str())
                            && t.get("text").and_then(toml_edit::Item::as_str)
                                == Some(p.text.as_str())
                    })
                    .map(|(i, _)| i);
                if let Some(i) = found {
                    used.insert(i);
                }
                found
            })
            .collect();
        // 等长列表中修改了输入码或文本的条目，沿用其未被占用的原表。
        if old.len() == phrases.len() {
            for (i, matched) in matches.iter_mut().enumerate() {
                if matched.is_none() && used.insert(i) {
                    *matched = Some(i);
                }
            }
        }
        let mut tables = toml_edit::ArrayOfTables::new();
        for (p, matched) in phrases.iter().zip(matches) {
            let mut t = matched
                .and_then(|i| old.get(i))
                .cloned()
                .unwrap_or_default();
            if t.contains_key("position") {
                t = position_to_weight(&t);
            }
            for (key, mut value) in [
                ("code", toml_edit::Value::from(p.code.as_str())),
                ("text", toml_edit::Value::from(p.text.as_str())),
                ("weight", toml_edit::Value::from(i64::from(p.weight))),
                ("enabled", toml_edit::Value::from(p.enabled)),
            ] {
                if let Some(previous) = t.get(key).and_then(toml_edit::Item::as_value) {
                    if previous.to_string() == value.to_string() {
                        continue;
                    }
                    *value.decor_mut() = previous.decor().clone();
                }
                t[key] = toml_edit::Item::Value(value);
            }
            if let Some(scope) = p.scheme.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                t["scheme"] = toml_edit::Item::Value(toml_edit::Value::from(scope));
            } else {
                t.remove("scheme");
            }
            // 序列化按文档位置排序；统一锚点后，同组条目使用本次列表顺序。
            t.set_position(old.iter().filter_map(toml_edit::Table::position).min());
            tables.push(t);
        }
        for table in skipped {
            tables.push(table);
        }
        document["custom_phrases"] = toml_edit::Item::ArrayOfTables(tables);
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

/// 0.3 之前的条目写的是固定位置：`position` 那一行原地换成 `weight`（值随后照常写入），注释跟着留下；
/// 已经有 `weight` 的只去掉 `position`。
pub(super) fn position_to_weight(table: &toml_edit::Table) -> toml_edit::Table {
    let mut renamed = toml_edit::Table::new();
    *renamed.decor_mut() = table.decor().clone();
    renamed.set_position(table.position());
    let has_weight = table.contains_key("weight");
    for (key, item) in table.iter() {
        let Some(formatted) = table.key(key) else {
            continue;
        };
        if key != "position" {
            renamed.insert_formatted(formatted, item.clone());
        } else if !has_weight {
            let weight =
                toml_edit::Key::new("weight").with_leaf_decor(formatted.leaf_decor().clone());
            renamed.insert_formatted(&weight, item.clone());
        }
    }
    renamed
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
}
