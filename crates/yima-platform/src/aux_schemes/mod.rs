//! 辅码方案：`schemes/<id>/scheme.toml` 里写 `type = "aux"` 的那些，随包的与用户数据目录下的同一种格式。
//!
//! 与形码、双拼方案共用 `schemes/` 目录与 id 规则；与老位置 `codes/` 里导入的 `.qj` 一起叠加生效
//! （见 [`crate::code_tables::AuxCodeSources`]）。方案比单张码表多一样东西：词码规则，
//! 码表只收单字时按它给词拼出码。写法见用户文档「辅码」一节。

mod descriptor;
mod entry;

use std::path::Path;

use yima_dictionary::AuxWordRules;

use self::descriptor::Descriptor;
pub use self::entry::AuxSchemeEntry;
use crate::code_schemes::{DESCRIPTOR, DIR, is_valid_id};

/// `scheme.toml` 里 `type` 写这个就是辅码方案。
pub const KIND: &str = "aux";

/// 全部辅码方案：随包的在前，用户的在后，各自按 id 排；同 id 时用户的占随包那个位置。
/// 若存在 `user/schemes/schemes.toml`，按清单映射路径并覆盖中文显示名、显隐与排序。
pub fn list(user_dir: Option<&Path>, bundled: Option<&Path>) -> Vec<AuxSchemeEntry> {
    let mut entries = bundled.map_or_else(Vec::new, |dir| scan(dir, true));
    if let Some(user_dir) = user_dir {
        let schemes_dir = user_dir.join(DIR);
        let manifest = crate::scheme_manifest::SchemeManifest::load(&schemes_dir);
        for entry in scan(&schemes_dir, false) {
            match entries.iter_mut().find(|bundled| bundled.id == entry.id) {
                Some(slot) => *slot = entry,
                None => entries.push(entry),
            }
        }
        // 清单中通过 `path` 映射到不同目录名的条目（如 id = "my_aux", path = "pinyin_simp"）
        for m in &manifest.schemes {
            if !m.visible || !m.matches_kind(KIND) {
                continue;
            }
            let id = m.id.trim();
            if entries.iter().any(|e| e.id == id) {
                continue;
            }
            if let Some(target) = m.resolve_path(&schemes_dir)
                && target.is_dir()
                && let Some(mut entry) = read(&target, false)
            {
                entry.id = id.to_owned();
                if !m.name.trim().is_empty() {
                    entry.label = m.name.trim().to_owned();
                }
                entries.push(entry);
            }
        }
        manifest.apply(&mut entries, KIND, |e| &e.id, |e| &mut e.label);
    }
    entries
}

/// 读一个用户方案目录（目录名就是 id）；不是辅码方案或写错了为 `None`（写错了记日志）。
pub fn from_dir(dir: &Path) -> Option<AuxSchemeEntry> {
    read(dir, false)
}

fn scan(dir: &Path, bundled: bool) -> Vec<AuxSchemeEntry> {
    let Ok(children) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<AuxSchemeEntry> = children
        .filter_map(Result::ok)
        .map(|child| child.path())
        .filter(|path| path.is_dir())
        .filter_map(|path| read(&path, bundled))
        .collect();
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    entries
}

/// 识别水杉社区辅助码插件目录（`plugin.toml` 含 `kind = "helpcode"`）。
fn read_msime_plugin(dir: &Path, id: &str, bundled: bool) -> Option<AuxSchemeEntry> {
    let raw = std::fs::read_to_string(dir.join("plugin.toml")).ok()?;
    let val: toml::Value = toml::from_str(&raw).ok()?;
    let kind = val
        .get("kind")
        .or_else(|| val.get("plugin").and_then(|p| p.get("kind")))
        .and_then(|v| v.as_str())?;
    if !kind.eq_ignore_ascii_case("helpcode") {
        return None;
    }
    let name = val
        .get("name")
        .or_else(|| val.get("plugin").and_then(|p| p.get("name")))
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(id);
    let table_rel = val
        .get("table")
        .or_else(|| val.get("entry"))
        .or_else(|| val.get("helpcode").and_then(|h| h.get("table")))
        .and_then(|v| v.as_str());
    let table = table_rel
        .map(|rel| dir.join(rel))
        .filter(|p| p.is_file())
        .or_else(|| {
            std::fs::read_dir(dir)
                .ok()?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| {
                    p.is_file()
                        && matches!(
                            p.extension().and_then(|s| s.to_str()),
                            Some("tsv" | "txt" | "yaml" | "yml" | "qj")
                        )
                })
        })?;
    Some(AuxSchemeEntry {
        id: id.to_owned(),
        label: name.to_owned(),
        meta: Default::default(),
        table,
        words: AuxWordRules::default(),
        bundled,
    })
}

/// 读一个方案目录；不是辅码方案时静默跳过，是但写错了记日志跳过。
/// 除标准 `scheme.toml`（`type = "aux"`）外，也直接识别无 `scheme.toml` 的 Rime 直接辅码目录（如 `user/schemes/pinyin_simp/pinyin_simp.dict.yaml`）。
fn read(dir: &Path, bundled: bool) -> Option<AuxSchemeEntry> {
    let id = dir.file_name()?.to_str()?.to_owned();
    let path = dir.join(DESCRIPTOR);
    let Ok(text) = std::fs::read_to_string(&path) else {
        if !is_valid_id(&id) {
            return None;
        }
        // 兼容水杉社区插件 `plugin.toml`（`kind = "helpcode"`）
        if let Some(entry) = read_msime_plugin(dir, &id, bundled) {
            return Some(entry);
        }
        // shortcut: direct Rime dict folder uses standard word rules (AaBa / AaBaCa / AaBaCaZa);
        // 解耦目录名与内部词库文件名：目录改名为中文（如 `简体四角辅码`）后仍可自动找到 `dicts/*/zi.dict.yaml` 或 `*.dict.yaml`。
        let table = find_rime_table(dir, &id)?;
        let label = extract_rime_display_name(dir, &table, &id);
        let words =
            AuxWordRules::parse([(2, "AaBa"), (3, "AaBaCa"), (4, "AaBaCaZa")]).unwrap_or_default();
        return Some(AuxSchemeEntry {
            label,
            id,
            meta: Default::default(),
            table,
            words,
            bundled,
        });
    };
    let Ok(descriptor) = toml::from_str::<Descriptor>(&text) else {
        // 别的方案的 scheme.toml 也会走到这里，解析不了的交给形码那边报
        return None;
    };
    if descriptor.kind != KIND {
        return None;
    }
    if !is_valid_id(&id) {
        tracing::warn!(dir = %dir.display(), "辅码方案的目录名不能当 id，跳过");
        return None;
    }
    let table = dir.join(&descriptor.table);
    if !table.is_file() {
        tracing::warn!(file = %table.display(), "辅码方案的码表不在，跳过");
        return None;
    }
    let words = match word_rules(&descriptor) {
        Ok(words) => words,
        Err(error) => {
            tracing::warn!(file = %path.display(), %error, "辅码方案的词码规则写得不对，跳过");
            return None;
        }
    };
    let label = match descriptor.name.trim() {
        "" => id.clone(),
        name => name.to_owned(),
    };
    Some(AuxSchemeEntry {
        id,
        label,
        meta: descriptor.meta,
        table,
        words,
        bundled,
    })
}

fn word_rules(descriptor: &Descriptor) -> Result<AuxWordRules, String> {
    let rules = descriptor
        .words
        .iter()
        .map(|(length, formula)| {
            length
                .trim()
                .parse::<usize>()
                .map(|length| (length, formula.as_str()))
                .map_err(|_| format!("{length:?} 不是词长"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    AuxWordRules::parse(rules).map_err(|error| error.to_string())
}

/// 解耦目录名与内部词库文件名：优先 `dicts/<id>/zi.dict.yaml`，其次任意 `dicts/*/zi.dict.yaml`，再回退 `*.dict.yaml` / `*.qj`。
fn find_rime_table(dir: &Path, id: &str) -> Option<std::path::PathBuf> {
    let exact_zi = dir.join("dicts").join(id).join("zi.dict.yaml");
    if exact_zi.is_file() {
        return Some(exact_zi);
    }
    if let Ok(entries) = std::fs::read_dir(dir.join("dicts")) {
        let mut sub_dirs: Vec<std::path::PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        sub_dirs.sort();
        for sub in sub_dirs {
            let zi = sub.join("zi.dict.yaml");
            if zi.is_file() {
                return Some(zi);
            }
        }
    }
    let exact_yaml = dir.join(format!("{id}.dict.yaml"));
    if exact_yaml.is_file() {
        return Some(exact_yaml);
    }
    let exact = dir.join(format!("{id}.qj"));
    if let Some(packed) = yima_format::find_compatible_file(&exact) {
        return Some(packed);
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut files: Vec<std::path::PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        files.sort();
        if let Some(p) = files.iter().find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".dict.yaml"))
        }) {
            return Some(p.clone());
        }
        if let Some(p) = files
            .iter()
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(yima_format::is_dict_ext)
            })
            .find_map(|path| yima_format::find_compatible_file(path))
        {
            return Some(p);
        }
    }
    None
}

/// 四级中文显示名提取：1) `*.schema.yaml` 的 `schema.name`；2) `.dict.yaml` 含中文的 `name:`；3) 目录名 `id`。
fn extract_rime_display_name(dir: &Path, table: &Path, id: &str) -> String {
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut schemas: Vec<std::path::PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.ends_with(".schema.yaml"))
            })
            .collect();
        schemas.sort();
        for schema in schemas {
            if let Ok(text) = std::fs::read_to_string(&schema) {
                let mut in_schema = false;
                for raw in text.lines() {
                    let trimmed = raw.trim();
                    if trimmed == "schema:" {
                        in_schema = true;
                        continue;
                    }
                    if in_schema
                        && !raw.starts_with(' ')
                        && !raw.starts_with('\t')
                        && !trimmed.is_empty()
                    {
                        in_schema = false;
                    }
                    if in_schema && let Some(rest) = trimmed.strip_prefix("name:") {
                        let val = rest
                            .split('#')
                            .next()
                            .unwrap_or("")
                            .trim()
                            .trim_matches(|c| c == '"' || c == '\'');
                        if !val.is_empty() {
                            return val.to_owned();
                        }
                    }
                }
            }
        }
    }
    if let Ok(text) = std::fs::read_to_string(table) {
        for raw in text.lines().take(32) {
            let trimmed = raw.trim();
            if trimmed == "..." {
                break;
            }
            if let Some(rest) = trimmed.strip_prefix("name:") {
                let val = rest
                    .split('#')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'');
                if !val.is_empty() && !val.is_ascii() {
                    return val.to_owned();
                }
            }
        }
    }
    id.to_owned()
}

#[cfg(test)]
mod tests;
