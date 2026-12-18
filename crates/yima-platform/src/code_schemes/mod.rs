//! 形码方案：随包的（如 86 五笔）与用户数据目录 `schemes/<id>/` 下自己放进去的，同一种格式、同一套找法。
//!
//! 一套方案一个目录，目录名就是 id：`scheme.toml` 写名字、元信息与按键规则（见 `Descriptor`，必须有），码表是 `词\t编码\t词频` 的 TSV。
//! 随包的方案也可以是单个 `<id>.qj`（词库仓库发的码表，`Kind::CodeTable`）：名字、作者、许可、版本、简介取文件头的元数据，按键规则用缺省。
//! 其中随包 `wubi86.qj` 使用 86 五笔组词规则；用户方案仍须在描述中显式声明。
//! 用户目录里与随包同 id 的方案盖过随包那套；老位置 `wubi/wubi86.tsv` 仍认，只换随包五笔的码表。
//! 用户导入的形码词库在用户目录 `code_dicts/` 下（见 [`yima_dictionary::import::import_code_words`]），按文件头记的方案 id
//! 跟那套方案的码表合在一起，不用整份换掉码表。
//! 随包 `schemes.toml` 可声明显示顺序；用户清单仍可覆盖。
//! 随包的 `schemes` 目录在哪由壳给（macOS 在 `Resources/`，其他平台在随包根的 `data/generated/`）。

mod descriptor;
mod entry;
mod single;
pub use single::{SingleTable, single_table_snapshot};

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use yima_dictionary::import::code_words_scheme;
use yima_format::{Container, Kind, is_dict_ext};

use self::descriptor::Descriptor;
pub use self::entry::CodeSchemeEntry;
use crate::{Scheme, SchemeMeta};

/// `scheme.toml` 里 `type` 写这个（或不写）就是形码方案。
pub const KIND: &str = "code";

/// 随包的 86 五笔。
pub const WUBI86: &str = "wubi86";

/// 方案目录名，随包与用户数据目录下都叫这个。
pub const DIR: &str = "schemes";

pub(crate) const DESCRIPTOR: &str = "scheme.toml";

/// 导入的形码词库的目录名，在用户数据目录下。
const WORDS_DIR: &str = "code_dicts";

/// 老位置：用户自己换的五笔码表（2026-09 起就认这里）。
const LEGACY_WUBI_TABLE: &str = "wubi/wubi86.tsv";

/// 能当方案 id 的写法：全面支持中英文文件夹/文件名、空格、`+`、`[]`、括号及常见标点；
/// 仅禁止路径分隔符与系统保留字符（`/ \ : * ? " < > |`）、控制字符、首尾空格、`.`/`..`、`public`/`build`/`removed`、`wubi` 及内置拼音键名。
pub fn is_valid_id(id: &str) -> bool {
    if id == WUBI86 {
        return true;
    }
    !id.is_empty()
        && id.trim() == id
        && id != "."
        && id != ".."
        && !id.eq_ignore_ascii_case("public")
        && !id.eq_ignore_ascii_case("build")
        && !id.eq_ignore_ascii_case("removed")
        && !id.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        && !id.eq_ignore_ascii_case("wubi")
        && id.to_ascii_lowercase().parse::<Scheme>().is_err()
}

pub(crate) const TEMPLATE_PLACEHOLDER_NAME: &str = "自定义方案范例";

pub(crate) fn is_rime_marker(dir: &Path) -> bool {
    if dir.join("dicts").is_dir() || dir.join("cn_dicts").is_dir() {
        return true;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    rd.filter_map(Result::ok).any(|e| {
        let p = e.path();
        p.is_file()
            && p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".schema.yaml") || n.ends_with(".dict.yaml"))
    })
}

fn has_any_scheme_marker(dir: &Path) -> bool {
    if dir.join(DESCRIPTOR).is_file()
        || dir.join("plugin.toml").is_file()
        || dir.join("table.tsv").is_file()
        || dir.join("yong.ini").is_file()
        || is_rime_marker(dir)
    {
        return true;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    rd.filter_map(Result::ok).any(|e| {
        let p = e.path();
        p.is_file()
            && p.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "tsv" | "txt" | "ym" | "qj"
                    )
                })
    })
}

/// 若文件夹自身没有方案文件但里面恰好只有一个包含方案文件的子目录（常见于解压多套了一层），自动穿透一层返回该子目录。
pub fn unwrap_single_scheme_dir(dir: &Path) -> PathBuf {
    if has_any_scheme_marker(dir) {
        return dir.to_path_buf();
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return dir.to_path_buf();
    };
    let children: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    !n.starts_with('.')
                        && !n.eq_ignore_ascii_case("__MACOSX")
                        && !n.eq_ignore_ascii_case("build")
                        && !n.eq_ignore_ascii_case("removed")
                })
        })
        .collect();
    if children.len() == 1 && has_any_scheme_marker(&children[0]) {
        children.into_iter().next().unwrap()
    } else {
        dir.to_path_buf()
    }
}

/// 判断用户选择的 `schemes_dir` 本身是否直接就是单个方案目录（防止选错层级扫不到方案）；
/// 默认 `user/schemes` 根目录下自带 `scheme.toml` 模板，永不当作单方案根目录。
pub fn is_single_scheme_root(dir: &Path, local_default_schemes: Option<&Path>) -> bool {
    if let Some(default_dir) = local_default_schemes
        && crate::user_dirs::UserDirs::same_path(dir, default_dir)
    {
        return false;
    }
    if is_rime_marker(dir)
        || dir.join("table.tsv").is_file()
        || dir.join("plugin.toml").is_file()
        || dir.join("yong.ini").is_file()
    {
        return true;
    }
    let toml_path = dir.join(DESCRIPTOR);
    if toml_path.is_file()
        && let Ok(raw) = std::fs::read_to_string(&toml_path)
    {
        #[derive(serde::Deserialize, Default)]
        #[serde(default)]
        struct Probe {
            id: String,
            name: String,
        }
        if let Ok(p) = toml::from_str::<Probe>(&raw) {
            return p.id.trim() != "custom" && p.name.trim() != TEMPLATE_PLACEHOLDER_NAME;
        }
        return true;
    }
    false
}

/// 枚举 `schemes_dir` 下的候选方案目录 `(id, content_dir)`（支持外部单方案根目录与单层解压套娃穿透）。
pub fn collect_candidate_dirs(
    schemes_dir: &Path,
    local_default_schemes: Option<&Path>,
) -> Vec<(String, PathBuf)> {
    if is_single_scheme_root(schemes_dir, local_default_schemes) {
        let Some(id) = schemes_dir.file_name().and_then(|n| n.to_str()) else {
            return Vec::new();
        };
        return vec![(id.to_owned(), unwrap_single_scheme_dir(schemes_dir))];
    }
    let Ok(children) = std::fs::read_dir(schemes_dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<(String, PathBuf)> = children
        .filter_map(Result::ok)
        .map(|child| child.path())
        .filter(|path| path.is_dir())
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?.to_owned();
            if name.starts_with('.')
                || name.eq_ignore_ascii_case("public")
                || name.eq_ignore_ascii_case("build")
                || name.eq_ignore_ascii_case("removed")
            {
                return None;
            }
            Some((name, unwrap_single_scheme_dir(&path)))
        })
        .collect();
    dirs.sort_by(|a, b| a.0.cmp(&b.0));
    dirs
}

/// 全部可用的方案：默认随包的在前、用户的在后；清单可以改排序、显示名和显隐。
/// `bundled` 是随包的 `schemes` 目录。
pub fn list(user_dir: Option<&Path>, bundled: Option<&Path>) -> Vec<CodeSchemeEntry> {
    list_in(user_dir, None, bundled)
}

/// 支持自定义 `schemes_dir_override`（留空则沿用 `user_dir/schemes`），并将外部清单与本地 `user_dir/schemes` 的局部覆写合并。
pub fn list_in(
    user_dir: Option<&Path>,
    schemes_dir_override: Option<&Path>,
    bundled: Option<&Path>,
) -> Vec<CodeSchemeEntry> {
    let mut entries = bundled.map_or_else(Vec::new, |dir| {
        let mut entries = scan(dir, true);
        let catalog = crate::scheme_manifest::SchemeManifest::load(dir);
        catalog.apply(&mut entries, KIND, |e| &e.id, |e| &mut e.label);
        entries
    });
    if let Some(user_dir) = user_dir {
        let legacy = user_dir.join(LEGACY_WUBI_TABLE);
        if legacy.is_file()
            && let Some(wubi) = entries.iter_mut().find(|entry| entry.id == WUBI86)
        {
            wubi.table = legacy;
        }
        let local_schemes_dir = user_dir.join(DIR);
        let schemes_dir = schemes_dir_override
            .map(Path::to_path_buf)
            .unwrap_or_else(|| local_schemes_dir.clone());
        let local_opt = Some(local_schemes_dir.as_path());
        let manifest = crate::scheme_manifest::SchemeManifest::load_with_local_overrides(
            &schemes_dir,
            local_opt,
        );
        for entry in scan_with_root(&schemes_dir, false, local_opt) {
            match entries.iter_mut().find(|bundled| bundled.id == entry.id) {
                Some(slot) => *slot = entry,
                None => entries.push(entry),
            }
        }
        for m in &manifest.schemes {
            if !m.visible || !m.matches_kind(KIND) {
                continue;
            }
            let id = m.id.trim();
            if !is_valid_id(id) || entries.iter().any(|e| e.id == id) {
                continue;
            }
            if let Some(target) = m.resolve_path(&schemes_dir) {
                let loaded = if target.is_dir() {
                    read(&target, false)
                } else if target
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(is_dict_ext)
                {
                    read_packed(&target, false)
                } else {
                    None
                };
                if let Some(mut entry) = loaded {
                    entry.id = id.to_owned();
                    if !m.name.trim().is_empty() {
                        entry.label = m.name.trim().to_owned();
                    }
                    entries.push(entry);
                }
            }
        }
        manifest.apply(&mut entries, KIND, |e| &e.id, |e| &mut e.label);
        // 形码方案：按 `schemes.toml` 中 `dicts` 的声明顺序追加分码表（保序合并 + `extra_keys` 位图并集）
        for entry in &mut entries {
            if let Some(m) = manifest.find(&entry.id, KIND) {
                for dict_path in m.resolve_dict_paths(&schemes_dir) {
                    if !entry.words.contains(&dict_path) {
                        entry.words.push(dict_path);
                    }
                }
            }
        }
        for entry in &mut entries {
            if entry.bundled && SingleTable::supports(&entry.id) {
                for variant in [SingleTable::Primary, SingleTable::Fixed3] {
                    if let Some(path) = variant.user_path(user_dir, &entry.id)
                        && path.is_file()
                    {
                        match variant {
                            SingleTable::Primary => entry.table_override = Some(path),
                            SingleTable::Fixed3 if entry.fixed3_table.is_some() => {
                                entry.fixed3_override = Some(path);
                            }
                            SingleTable::Fixed3 => {}
                        }
                    }
                }
            }
        }
        for words in list_words(&user_words_dir(user_dir)) {
            if let Some(entry) = entries.iter_mut().find(|entry| entry.id == words.scheme) {
                entry.words.push(words.path);
            }
        }
    }
    entries
}

/// 用户导入的一本形码词库。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeWords {
    /// 文件名（不含扩展名），`[dictionaries] disabled` 按它开关。
    pub stem: String,

    pub path: PathBuf,

    /// 给哪套方案的。
    pub scheme: String,
}

/// 形码词库目录（`dir`，见 [`user_words_dir`]）的逐文件快照（路径、mtime、长度）：壳每秒比一次，设置页刚导入、移除就重装方案，不等配置改动。
pub fn words_snapshot(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    word_files(dir)
        .into_iter()
        .filter_map(|path| {
            let metadata = std::fs::metadata(&path).ok()?;
            Some((path, metadata.modified().ok(), metadata.len()))
        })
        .collect()
}

/// 形码词库目录里的词库，按文件名排。
pub fn list_words(dir: &Path) -> Vec<CodeWords> {
    word_files(dir)
        .into_iter()
        .filter_map(|path| {
            Some(CodeWords {
                stem: path.file_stem()?.to_str()?.to_owned(),
                scheme: code_words_scheme(&path)?,
                path,
            })
        })
        .collect()
}

/// 目录里的 `.tsv`，按路径排；以 `.` 开头的（访达拷出来的 `._*`）跳过。
fn word_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(children) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = children
        .filter_map(Result::ok)
        .map(|child| child.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| !name.starts_with('.') && name.ends_with(".tsv"))
        })
        .collect();
    files.sort();
    files
}

/// 按 id 找一套方案；找不到为 `None`。
pub fn find(id: &str, user_dir: Option<&Path>, bundled: Option<&Path>) -> Option<CodeSchemeEntry> {
    find_in(id, user_dir, None, bundled)
}

/// 在指定 `schemes_dir_override`（或默认 `user_dir/schemes`）中按 id 找一套形码方案。
pub fn find_in(
    id: &str,
    user_dir: Option<&Path>,
    schemes_dir_override: Option<&Path>,
    bundled: Option<&Path>,
) -> Option<CodeSchemeEntry> {
    list_in(user_dir, schemes_dir_override, bundled)
        .into_iter()
        .find(|entry| entry.id == id)
}

/// 用户方案的目录：`<用户数据目录>/schemes`，不负责创建。
pub fn user_schemes_dir(user_dir: &Path) -> PathBuf {
    user_dir.join(DIR)
}

/// 导入的形码词库的目录：`<用户数据目录>/code_dicts`，不负责创建。
pub fn user_words_dir(user_dir: &Path) -> PathBuf {
    user_dir.join(WORDS_DIR)
}

/// 一个 `schemes` 目录下的方案，按 id 排。不能用的跳过并记日志：一套方案坏了不能拖垮别的。
fn scan(dir: &Path, bundled: bool) -> Vec<CodeSchemeEntry> {
    scan_with_root(dir, bundled, None)
}

fn scan_with_root(
    dir: &Path,
    bundled: bool,
    local_default_schemes: Option<&Path>,
) -> Vec<CodeSchemeEntry> {
    let mut entries: Vec<CodeSchemeEntry> = if is_single_scheme_root(dir, local_default_schemes) {
        if let Some(id) = dir.file_name().and_then(|n| n.to_str())
            && let Some(entry) = read_named(id, &unwrap_single_scheme_dir(dir), bundled)
        {
            vec![entry]
        } else {
            Vec::new()
        }
    } else {
        let Ok(children) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        children
            .filter_map(Result::ok)
            .map(|child| child.path())
            .filter_map(|path| {
                if path.is_dir() {
                    read(&path, bundled)
                } else if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(is_dict_ext)
                {
                    read_packed(&path, bundled)
                } else {
                    None
                }
            })
            .collect()
    };
    entries.sort_by(|a, b| {
        a.id.cmp(&b.id).then_with(|| {
            let priority = |entry: &CodeSchemeEntry| match entry.table.parent() {
                Some(parent) if parent != dir => 0,
                _ if entry
                    .table
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(yima_format::DICT_EXTENSION)) =>
                {
                    1
                }
                _ => 2,
            };
            priority(a)
                .cmp(&priority(b))
                .then_with(|| a.table.cmp(&b.table))
        })
    });
    entries.dedup_by(|a, b| a.id == b.id);
    entries
}

/// 读一个用户方案目录（目录名就是 id）；不能用时记日志、返回 `None`。
pub fn from_dir(dir: &Path) -> Option<CodeSchemeEntry> {
    read(dir, false)
}

fn read(dir: &Path, bundled: bool) -> Option<CodeSchemeEntry> {
    let id = dir.file_name()?.to_str()?.to_owned();
    let content_dir = unwrap_single_scheme_dir(dir);
    read_named(&id, &content_dir, bundled)
}

fn find_unique_tsv(dir: &Path) -> Option<PathBuf> {
    let tsvs: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("tsv"))
        })
        .collect();
    (tsvs.len() == 1).then(|| tsvs.into_iter().next().unwrap())
}

fn read_named(id: &str, dir: &Path, bundled: bool) -> Option<CodeSchemeEntry> {
    let id = id.to_owned();
    if !is_valid_id(&id) {
        tracing::warn!(dir = %dir.display(), "code scheme directory name is not a valid id, skipped");
        return None;
    }
    let path = dir.join(DESCRIPTOR);
    let descriptor: Descriptor = match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str(&text) {
            Ok(descriptor) => descriptor,
            Err(error) => {
                tracing::warn!(file = %path.display(), %error, "failed to parse scheme.toml, skipped");
                return None;
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if !is_rime_marker(dir)
                && !dir.join("plugin.toml").is_file()
                && (dir.join("table.tsv").is_file() || find_unique_tsv(dir).is_some())
            {
                Descriptor::default()
            } else {
                if !id.eq_ignore_ascii_case("public") {
                    tracing::warn!(dir = %dir.display(), "scheme.toml missing from code scheme directory, skipped");
                }
                return None;
            }
        }
        Err(error) => {
            tracing::warn!(file = %path.display(), %error, "failed to read scheme.toml, skipped");
            return None;
        }
    };
    match descriptor.kind.as_str() {
        "" | KIND => {}
        crate::shuangpin_schemes::KIND | crate::aux_schemes::KIND => return None,
        kind => {
            tracing::warn!(file = %path.display(), kind, "unknown scheme kind, skipped");
            return None;
        }
    }
    let declared = dir.join(&descriptor.table);
    let table = if declared.is_file() {
        declared
    } else if descriptor.table == "table.tsv"
        && !is_rime_marker(dir)
        && let Some(unique) = find_unique_tsv(dir)
    {
        unique
    } else {
        tracing::warn!(file = %declared.display(), "code scheme table missing, skipped");
        return None;
    };
    let fixed3_table = descriptor
        .fixed3_table
        .as_deref()
        .and_then(|name| {
            let path = Path::new(name);
            (path.components().count() == 1 && path.file_name().is_some()).then(|| dir.join(path))
        })
        .filter(|path| path.is_file());
    let label = match descriptor.name.trim() {
        "" | TEMPLATE_PLACEHOLDER_NAME => id.clone(),
        name => name.to_owned(),
    };
    Some(
        CodeSchemeEntry {
            id,
            label,
            meta: descriptor.meta,
            table,
            missing_declared_fixed3: descriptor.fixed3_table.is_some() && fixed3_table.is_none(),
            fixed3_table,
            table_override: None,
            fixed3_override: None,
            words: Vec::new(),
            auto_commit: descriptor.auto_commit,
            top: descriptor.top,
            mixed_auto_commit: false,
            mixed_top: false,
            show_code: false,
            clear_on_empty: false,
            code_length: descriptor.code_length,
            phrase_rule: descriptor.phrase_rule,
            input_mode: Default::default(),
            ding_rule: Default::default(),
            empty_action: Default::default(),
            bundled,
            toggle_ding_mode: descriptor.toggle_ding_mode,
            ding_42: descriptor.ding_42,
        }
        .with_rules(descriptor.rules),
    )
}

/// 读一个打包成 `.ym` 或旧 `.qj` 的形码方案（文件主干就是 id）。
fn read_packed(path: &Path, bundled: bool) -> Option<CodeSchemeEntry> {
    let id = path.file_stem()?.to_str()?.to_owned();
    if !is_valid_id(&id) {
        tracing::warn!(file = %path.display(), "code scheme file name is not a valid id, skipped");
        return None;
    }
    let metadata = match Container::open(path, Kind::CodeTable) {
        Ok(container) => container.metadata().clone(),
        Err(error) => {
            tracing::warn!(file = %path.display(), %error, "code scheme table unreadable, skipped");
            return None;
        }
    };
    let descriptor = descriptor::packed_defaults(&id, bundled);
    let phrase_rule = if !descriptor.phrase_rule.is_empty() {
        descriptor.phrase_rule
    } else if id == WUBI86 {
        WUBI86.to_owned()
    } else {
        String::new()
    };
    Some(
        CodeSchemeEntry {
            label: if !descriptor.name.trim().is_empty() {
                descriptor.name
            } else if metadata.name.trim().is_empty() {
                id.clone()
            } else {
                metadata.name
            },
            id,
            meta: SchemeMeta {
                author: metadata.attribution,
                version: metadata.version,
                description: metadata.description,
                license: metadata.license,
            },
            table: path.to_path_buf(),
            fixed3_table: None,
            missing_declared_fixed3: false,
            table_override: None,
            fixed3_override: None,
            words: Vec::new(),
            auto_commit: descriptor.auto_commit,
            top: descriptor.top,
            mixed_auto_commit: false,
            mixed_top: false,
            show_code: false,
            clear_on_empty: false,
            code_length: descriptor.code_length,
            phrase_rule,
            input_mode: Default::default(),
            ding_rule: Default::default(),
            empty_action: Default::default(),
            bundled,
            toggle_ding_mode: descriptor.toggle_ding_mode,
            ding_42: descriptor.ding_42,
        }
        .with_rules(descriptor.rules),
    )
}

#[cfg(test)]
mod tests;
