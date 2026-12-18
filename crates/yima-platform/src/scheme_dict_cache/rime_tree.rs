//! Rime 自定义方案依赖树解析、图形勾选保存、`scheme.toml` 范例与单遍四路异构归并编译器（`WG.3` / `WG.4` / `WG.5`）：
//! 1. 由 `.schema.yaml`（`translator/dictionary`）自动定位主 `.dict.yaml`，完整解析 `import_tables:` 中的启用表与 `#-` 备选子表；
//! 2. 用户勾选与排序保存至 `<scheme_dir>/scheme.toml`，绝不污染原始 `.dict.yaml`；
//! 3. 一遍扫描选中 `.dict.yaml`，四路输出至 `<scheme_dir>/build/`：
//!    - `lexicon.ym`（标准词条按真实/行序词频去重取最大合并）
//!    - `aux.tsv` / `aux.ym`（`;辅码` 映射）
//!    - `<id>_simp.source` / `<id>_simp.ymsc`（无空格简码 & 中英混词）
//!    - `use_symbols.ymsym`（`;` 引导符号）
//!    - `deploy.manifest.json`（源文件 `(path, mtime, size)` 轻指纹，供启动/设置页零轮询部署检查）

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use toml_edit::{Array, DocumentMut, Item, Value};
use yima_core::{ShortcodeTable, import_semicolon_phrases};
use yima_dictionary::Dictionary;
use yima_format::Metadata;

pub const DEPLOY_MANIFEST_FILE: &str = "deploy.manifest.json";
pub const COMPILED_LEXICON_FILE: &str = "lexicon.ym";
pub const COMPILED_AUX_TSV: &str = "aux.tsv";
pub const COMPILED_GUIDE_BIN: &str = yima_core::USE_SYMBOLS_BIN_FILE;

/// 参考 `yima-scheme/yong.ini` 规范的自定义方案配置范例模板。
pub const YONG_SCHEME_TOML_TEMPLATE: &str = r#"# ==============================================================================
# 逸码自定义方案配置文件 scheme.toml（参考 yima-scheme/yong.ini 小小配置范例）
# 指导模板默认放置在：user/schemes/scheme.toml
# 启用方法：复制到 user/schemes/<你的方案目录>/scheme.toml，按需取消注释即可生效；
#           切到该方案时自动生效、切离时自动还原，无需修改 Rime 原始 .dict.yaml。
# ==============================================================================

id = "{id}"
name = "{name}"
description = "自定义 Rime 扩展方案（参考小小 yong.ini 规范配置范例）"

# type 可选: "aux"（拼音+辅码） | "code"（独立形码/顶功） | "shuangpin"（双拼） | ""（自动识别）
type = ""

# 参考小小 [IM] / [pinyin] 的词库叠加配置 dicts=
# 留空时默认遵循主 .dict.yaml 的 import_tables: 启用项；在设置页勾选词库后会自动写入此列表
# dicts = [
#   "cn_dicts/zi.dict.yaml",
#   "cn_dicts/base.dict.yaml",
#   "cn_dicts/others/abbrev.dict.yaml",
#   "cn_dicts/others/mixed.dict.yaml",
# ]

# 是否启用「独立主词库」：设为 true 时屏蔽系统内置 64 MB 通用大词库（general.ym），
# 仅使用本方案自带词库 + 个人自造词（彻底消除低频陌生词干扰与额外内存开销）。
independent_dict = false

# ------------------------------------------------------------------------------
# 方案局部覆盖 [overlay] —— 参考小小 yong.ini [IM] 与 [key] 映射
# ------------------------------------------------------------------------------
[overlay]
# 对应小小 [IM] cand=7（每页候选数，2-10）
# page_size = 7

# 对应小小 [key] select=LSHIFT RSHIFT（左右 Shift 二、三选快速上屏）
# 逸码中通过辅助键与候选选重策略控制；"" 表示保持全局设置
# select_second = ""
# select_third = ""

# 辅码引导键 / 聚拢键（对应小小 replace=Tab ' 或辅助码配置）
# aux_code_key = ";"
# aux_code_gather_key = "="
# aux_alphabet = "abcdefghijklmnopqrstuvwxyz"

# 形码 / 混输模式独有（仅 type = "code" 时使用）
# auto_commit = false
# top = true
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RimeImportItem {
    /// 相对于方案目录的规范化引用路径（例如 `cn_dicts/zi.dict.yaml`）。
    pub rel_path: String,
    /// 当前是否处于启用状态（已合并 `scheme.toml` 的覆盖）。
    pub enabled: bool,
    /// 在原 `.dict.yaml` 中是否为未注释的默认启用项（`#-` 为 `false`）。
    pub enabled_in_dict: bool,
    /// 行尾注释说明（例如 `字表`、`扩展词库`、`行政区划`）。
    pub comment: String,
    /// 所属分组注释标题（例如 `细胞词库 cn_dicts/others`）。
    pub group: String,
    /// 磁盘上是否实际存在该文件。
    pub exists: bool,
    /// 磁盘绝对路径。
    pub resolved_path: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct SchemeDictPlan {
    pub scheme_dir: PathBuf,
    pub schema_file: Option<PathBuf>,
    pub root_dict_file: Option<PathBuf>,
    pub items: Vec<RimeImportItem>,
    pub independent_dict: bool,
    pub has_scheme_toml_override: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeploySourceStamp {
    pub rel_path: String,
    pub modified_nanos: u128,
    pub size: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeployManifest {
    pub version: u32,
    pub scheme_id: String,
    pub sources: Vec<DeploySourceStamp>,
    pub lexicon_entries: usize,
    pub aux_entries: usize,
    pub shortcodes_entries: usize,
    pub semicolon_entries: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompiledBundleStats {
    pub lexicon_entries: usize,
    pub aux_entries: usize,
    pub shortcodes_entries: usize,
    pub semicolon_entries: usize,
    pub files_scanned: usize,
}

#[derive(Debug, Default, Deserialize)]
struct MinimalSchemeToml {
    #[serde(default)]
    dicts: Option<Vec<String>>,
    #[serde(default)]
    disabled_dicts: Vec<String>,
    #[serde(default)]
    independent_dict: bool,
}

fn safe_rel_path(scheme_dir: &Path, raw: &str) -> Option<PathBuf> {
    let normalized = raw.trim().replace('\\', "/");
    if normalized.is_empty() {
        return None;
    }
    let rel = Path::new(&normalized);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return None;
    }
    Some(scheme_dir.join(rel))
}

fn resolve_rime_table_file(base_dir: &Path, table_ref: &str) -> Option<(String, PathBuf)> {
    let cleaned = table_ref.trim().replace('\\', "/");
    let cleaned = cleaned.trim_matches(|c| c == '"' || c == '\'').trim();
    if cleaned.is_empty() {
        return None;
    }
    let mut candidates = Vec::new();
    if cleaned.ends_with(".dict.yaml")
        || cleaned.ends_with(".yaml")
        || cleaned.ends_with(".tsv")
        || cleaned.ends_with(".txt")
    {
        candidates.push(cleaned.to_owned());
    } else {
        candidates.push(format!("{cleaned}.dict.yaml"));
        candidates.push(format!("{cleaned}.tsv"));
        candidates.push(format!("{cleaned}.txt"));
    }
    for cand in &candidates {
        if let Some(p) = safe_rel_path(base_dir, cand)
            && p.is_file()
        {
            return Some((cand.clone(), p));
        }
    }
    let fallback_rel = candidates.into_iter().next()?;
    let fallback_abs = safe_rel_path(base_dir, &fallback_rel).unwrap_or_else(|| base_dir.join(&fallback_rel));
    Some((fallback_rel, fallback_abs))
}

/// 从 `*.schema.yaml` 读取 `translator/dictionary:` 字段并定位主 `.dict.yaml`。
fn find_root_schema_and_dict(scheme_dir: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let Ok(rd) = fs::read_dir(scheme_dir) else {
        return (None, None);
    };
    let mut schemas = Vec::new();
    let mut dicts = Vec::new();
    for entry in rd.filter_map(Result::ok) {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if name.ends_with(".schema.yaml") {
                schemas.push(p);
            } else if name.ends_with(".dict.yaml") {
                dicts.push(p);
            }
        }
    }
    schemas.sort();
    dicts.sort();

    let schema_file = schemas.first().cloned();
    if let Some(ref schema_path) = schema_file
        && let Ok(text) = fs::read_to_string(schema_path)
    {
        let mut in_translator = false;
        let mut trans_indent = 0usize;
        for raw in text.lines() {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent = raw.len().saturating_sub(raw.trim_start().len());
            if trimmed.starts_with("translator:") {
                in_translator = true;
                trans_indent = indent;
                continue;
            }
            if in_translator && indent <= trans_indent {
                in_translator = false;
            }
            if in_translator
                && let Some(val) = trimmed.strip_prefix("dictionary:")
            {
                let dict_name = val
                    .split('#')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'');
                if !dict_name.is_empty()
                    && let Some((_, resolved)) = resolve_rime_table_file(scheme_dir, dict_name)
                    && resolved.is_file()
                {
                    return (schema_file, Some(resolved));
                }
            }
        }
    }
    (schema_file, dicts.first().cloned())
}

fn parse_import_tables_recursive(
    scheme_dir: &Path,
    dict_path: &Path,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<RimeImportItem>,
    seen_rel: &mut HashSet<String>,
) {
    let canonical = dict_path.canonicalize().unwrap_or_else(|_| dict_path.to_path_buf());
    if !visited.insert(canonical) {
        return;
    }
    let Ok(text) = fs::read_to_string(dict_path) else {
        return;
    };
    let mut in_import_tables = false;
    let mut import_indent = 0usize;
    let mut current_group = String::new();
    let mut sub_dicts_to_recurse = Vec::new();

    for raw in text.trim_start_matches('\u{feff}').lines() {
        let trimmed = raw.trim();
        if trimmed == "..." {
            break;
        }
        let indent = raw.len().saturating_sub(raw.trim_start().len());
        if trimmed.starts_with("import_tables:") {
            in_import_tables = true;
            import_indent = indent;
            continue;
        }
        if !in_import_tables {
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        // 非列表行且非 `#` 注释且缩进退回到 header 层时离开 `import_tables:`
        if !trimmed.starts_with('#') && !trimmed.starts_with('-') && indent <= import_indent {
            in_import_tables = false;
            continue;
        }

        // 解析 `#- path # desc` / `# - path # desc` / `- path # desc` / `# group title`
        let (enabled_in_dict, after_bullet) = if let Some(rest) = trimmed.strip_prefix("- ") {
            (true, rest)
        } else if let Some(rest) = trimmed.strip_prefix('-') {
            (true, rest)
        } else if let Some(commented) = trimmed.strip_prefix('#') {
            let c_trim = commented.trim_start();
            if let Some(rest) = c_trim.strip_prefix("- ").or_else(|| c_trim.strip_prefix('-')) {
                (false, rest)
            } else {
                // 纯注释行：记作当前子分组标题（跳过纯分隔线或 URL）
                let grp = c_trim.trim();
                if !grp.is_empty() && !grp.starts_with("http") && !grp.chars().all(|c| c == '-' || c == '=') {
                    current_group = grp.to_owned();
                }
                continue;
            }
        } else {
            continue;
        };

        let (entry_raw, comment_raw) = after_bullet
            .split_once('#')
            .map_or((after_bullet, ""), |(a, b)| (a, b.trim()));
        let entry_ref = entry_raw.trim().trim_matches(|c| c == '"' || c == '\'');
        if entry_ref.is_empty() {
            continue;
        }
        if let Some((rel_path, resolved_path)) = resolve_rime_table_file(scheme_dir, entry_ref) {
            let exists = resolved_path.is_file();
            if seen_rel.insert(rel_path.clone()) {
                out.push(RimeImportItem {
                    rel_path: rel_path.clone(),
                    enabled: enabled_in_dict,
                    enabled_in_dict,
                    comment: comment_raw.to_owned(),
                    group: current_group.clone(),
                    exists,
                    resolved_path: resolved_path.clone(),
                });
            }
            if exists && resolved_path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("yaml")) {
                sub_dicts_to_recurse.push(resolved_path);
            }
        }
    }

    for sub in sub_dicts_to_recurse {
        parse_import_tables_recursive(scheme_dir, &sub, visited, out, seen_rel);
    }
}

/// 从 `*.schema.yaml` 读取 `translator/dictionary:` 定位主 `.dict.yaml`。
pub fn find_root_dict_from_schema(scheme_dir: &Path) -> Option<PathBuf> {
    find_root_schema_and_dict(scheme_dir).1
}

/// 发现并解析某方案目录下的 Rime `.schema.yaml` + `.dict.yaml` 依赖树，并叠加 `scheme.toml` 用户勾选状态。
pub fn discover_scheme_dict_plan(scheme_dir: &Path) -> SchemeDictPlan {
    discover_scheme_dict_plan_with_override(scheme_dir, None)
}

/// 发现并解析方案词库树，支持从独立的 `override_toml_dir`（如外部方案对应的本地 `user/schemes/<id>/`）读取 `scheme.toml`。
pub fn discover_scheme_dict_plan_with_override(
    scheme_dir: &Path,
    override_toml_dir: Option<&Path>,
) -> SchemeDictPlan {
    let (schema_file, root_dict_file) = find_root_schema_and_dict(scheme_dir);
    let mut items = Vec::new();
    let mut visited = HashSet::new();
    let mut seen_rel = HashSet::new();
    if let Some(ref root_dict) = root_dict_file {
        parse_import_tables_recursive(scheme_dir, root_dict, &mut visited, &mut items, &mut seen_rel);
    }

    // 优先读取本地 `override_toml_dir/scheme.toml`（针对外部只读目录），其次读 `<scheme_dir>/scheme.toml`
    let override_toml = override_toml_dir.map(|d| d.join("scheme.toml"));
    let toml_path = match override_toml {
        Some(p) if p.is_file() => p,
        _ => scheme_dir.join("scheme.toml"),
    };
    let parsed_toml: Option<MinimalSchemeToml> = fs::read_to_string(&toml_path)
        .ok()
        .and_then(|raw| toml::from_str(&raw).ok());
    let mut independent_dict = false;
    let mut has_override = false;

    if let Some(cfg) = parsed_toml {
        independent_dict = cfg.independent_dict;
        if let Some(explicit_dicts) = cfg.dicts {
            has_override = true;
            let enabled_set: HashSet<String> = explicit_dicts
                .iter()
                .map(|s| s.trim().replace('\\', "/"))
                .collect();
            for item in &mut items {
                item.enabled = enabled_set.contains(&item.rel_path);
            }
            // 按 explicit_dicts 顺序重排已勾选项，其余放后面
            let order_map: BTreeMap<String, usize> = explicit_dicts
                .iter()
                .enumerate()
                .map(|(i, s)| (s.trim().replace('\\', "/"), i))
                .collect();
            items.sort_by_key(|item| {
                if let Some(&idx) = order_map.get(&item.rel_path) {
                    (0usize, idx)
                } else {
                    (1usize, usize::MAX)
                }
            });
            // 允许用户在 scheme.toml 中添加未写在 import_tables 的自备子表
            for extra in explicit_dicts {
                let norm = extra.trim().replace('\\', "/");
                if !norm.is_empty() && !items.iter().any(|it| it.rel_path == norm)
                    && let Some(abs) = safe_rel_path(scheme_dir, &norm)
                {
                    items.push(RimeImportItem {
                        rel_path: norm,
                        enabled: true,
                        enabled_in_dict: false,
                        comment: "自定义附加词库".to_owned(),
                        group: String::new(),
                        exists: abs.is_file(),
                        resolved_path: abs,
                    });
                }
            }
        } else if !cfg.disabled_dicts.is_empty() {
            has_override = true;
            let dis: HashSet<String> = cfg
                .disabled_dicts
                .iter()
                .map(|s| s.trim().replace('\\', "/"))
                .collect();
            for item in &mut items {
                if dis.contains(&item.rel_path) {
                    item.enabled = false;
                }
            }
        }
    }

    SchemeDictPlan {
        scheme_dir: scheme_dir.to_owned(),
        schema_file,
        root_dict_file,
        items,
        independent_dict,
        has_scheme_toml_override: has_override,
    }
}

/// 将图形勾选与独立主词库开关保存至 `<scheme_dir>/scheme.toml`（不修改原 `.dict.yaml`）。
pub fn save_scheme_dict_selection(
    scheme_dir: &Path,
    selected_dicts: &[String],
    independent_dict: bool,
) -> io::Result<()> {
    let fallback_id = scheme_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("custom");
    save_scheme_dict_selection_in(scheme_dir, fallback_id, selected_dicts, independent_dict)
}

/// 将图形勾选与独立主词库开关保存至指定 `toml_dir/scheme.toml`（外部方案目录传入本地 `user/schemes/<id>/`，保持外部目录零写入）。
pub fn save_scheme_dict_selection_in(
    toml_dir: &Path,
    scheme_id: &str,
    selected_dicts: &[String],
    independent_dict: bool,
) -> io::Result<()> {
    fs::create_dir_all(toml_dir)?;
    let path = toml_dir.join("scheme.toml");
    let existing = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            YONG_SCHEME_TOML_TEMPLATE
                .replace("{id}", scheme_id)
                .replace("{name}", scheme_id)
        }
        Err(e) => return Err(e),
    };
    let mut doc = existing
        .parse::<DocumentMut>()
        .unwrap_or_else(|_| DocumentMut::new());
    let mut arr = Array::new();
    for item in selected_dicts {
        let trimmed = item.trim();
        if !trimmed.is_empty() {
            arr.push(trimmed);
        }
    }
    doc["dicts"] = Item::Value(Value::Array(arr));
    doc.remove("disabled_dicts");
    doc["independent_dict"] = Item::Value(Value::from(independent_dict));
    write_atomic_file(&path, doc.to_string().as_bytes())
}

/// 恢复使用原 `.dict.yaml` 的默认 `import_tables:` 配置（移除 `scheme.toml` 中的 `dicts` 覆盖）。
pub fn reset_scheme_dict_selection(scheme_dir: &Path) -> io::Result<()> {
    let path = scheme_dir.join("scheme.toml");
    let Ok(existing) = fs::read_to_string(&path) else {
        return Ok(());
    };
    let Ok(mut doc) = existing.parse::<DocumentMut>() else {
        return Ok(());
    };
    doc.remove("dicts");
    doc.remove("disabled_dicts");
    write_atomic_file(&path, doc.to_string().as_bytes())
}

/// 在 `<scheme_dir>/scheme.toml` 生成参考 `yima-scheme/yong.ini` 的带全中文注释配置文件范例。
pub fn write_yong_sample_scheme_toml(scheme_dir: &Path, scheme_id: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(scheme_dir)?;
    let path = scheme_dir.join("scheme.toml");
    let content = YONG_SCHEME_TOML_TEMPLATE
        .replace("{id}", scheme_id)
        .replace("{name}", scheme_id);
    write_atomic_file(&path, content.as_bytes())?;
    Ok(path)
}

fn write_atomic_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e
    })
}

fn stat_stamp(scheme_dir: &Path, p: &Path) -> Option<DeploySourceStamp> {
    let meta = fs::metadata(p).ok()?;
    let modified_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let rel = p
        .strip_prefix(scheme_dir)
        .map_or_else(|_| p.to_string_lossy().into_owned(), |r| r.to_string_lossy().replace('\\', "/"));
    Some(DeploySourceStamp {
        rel_path: rel,
        modified_nanos,
        size: meta.len(),
    })
}

/// 单遍四路异构分流归并编译（`WG.4`）：
/// 将选中词表一次扫描归并编译至 `<scheme_dir>/build/{lexicon.ym, aux.tsv, <id>_simp.{source,ymsc}, use_symbols.ymsym, deploy.manifest.json}`。
pub fn compile_scheme_rime_bundle(
    schemes_root: &Path,
    scheme_dir: &Path,
    scheme_id: &str,
) -> Result<CompiledBundleStats, String> {
    let build_dir = scheme_dir.join("build");
    compile_scheme_rime_bundle_in(schemes_root, scheme_dir, &build_dir, None, scheme_id)
}

/// 将选中词表归并编译至指定的 `build_dir` 与 `local_schemes_root`（外部方案目录只读，所有产物写入本地 `user/schemes/<id>/build/`）。
pub fn compile_scheme_rime_bundle_in(
    local_schemes_root: &Path,
    scheme_dir: &Path,
    build_dir: &Path,
    override_toml_dir: Option<&Path>,
    scheme_id: &str,
) -> Result<CompiledBundleStats, String> {
    let plan = discover_scheme_dict_plan_with_override(scheme_dir, override_toml_dir);
    let mut source_paths: Vec<PathBuf> = plan
        .items
        .iter()
        .filter(|it| it.enabled && it.exists)
        .map(|it| it.resolved_path.clone())
        .collect();

    if source_paths.is_empty() {
        // 兜底直接扫描方案根目录 `*.dict.yaml` / `dicts/*`
        if let Some(root_dict) = &plan.root_dict_file
            && root_dict.is_file()
        {
            source_paths.push(root_dict.clone());
        }
        let dicts_dir = scheme_dir.join("dicts");
        if let Ok(rd) = fs::read_dir(&dicts_dir) {
            let mut extra: Vec<PathBuf> = rd
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .collect();
            extra.sort();
            for p in extra {
                if !source_paths.contains(&p) {
                    source_paths.push(p);
                }
            }
        }
    }

    fs::create_dir_all(build_dir).map_err(|e| format!("创建 build 目录失败: {e}"))?;

    let mut lexicon_map: BTreeMap<(String, String), u32> = BTreeMap::new();
    let mut aux_set: BTreeMap<(String, String), ()> = BTreeMap::new();
    let mut shortcodes_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut semicolon_lines: Vec<String> = Vec::new();
    let mut seen_semicolons: HashSet<(String, String)> = HashSet::new();
    let mut stamps: Vec<DeploySourceStamp> = Vec::new();
    let active_toml = override_toml_dir
        .map(|d| d.join("scheme.toml"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| scheme_dir.join("scheme.toml"));
    if let Some(s) = stat_stamp(scheme_dir, &active_toml) {
        stamps.push(DeploySourceStamp {
            rel_path: "scheme.toml".to_owned(),
            ..s
        });
    }
    if let Some(ref rd) = plan.root_dict_file
        && let Some(s) = stat_stamp(scheme_dir, rd)
    {
        stamps.push(s);
    }

    for path in &source_paths {
        if let Some(s) = stat_stamp(scheme_dir, path) {
            stamps.push(s);
        }
        let Ok(raw) = fs::read_to_string(path) else {
            continue;
        };
        let parsed = yima_dictionary::import::parse_entries(&raw);
        for line in parsed.lexicon_tsv.lines() {
            let mut cols = line.split('\t');
            let (Some(word), Some(pinyin), Some(w_str)) = (cols.next(), cols.next(), cols.next())
            else {
                continue;
            };
            let weight = w_str.parse::<u32>().unwrap_or(1);
            let key = (pinyin.to_owned(), word.to_owned());
            lexicon_map
                .entry(key)
                .and_modify(|cur| *cur = (*cur).max(weight))
                .or_insert(weight);
        }
        for (ch, code) in parsed.aux_entries {
            aux_set.insert((ch, code), ());
        }
        for (code, word, _) in parsed.shortcodes {
            let slot = shortcodes_map.entry(code).or_default();
            if !slot.contains(&word) {
                slot.push(word);
            }
        }
        for (code, word) in parsed.semicolons {
            if seen_semicolons.insert((code.clone(), word.clone())) {
                semicolon_lines.push(format!("{word}\t{code}\t100"));
            }
        }
    }

    let mut stats = CompiledBundleStats {
        files_scanned: source_paths.len(),
        ..Default::default()
    };

    // 1) 标准词库 -> 单镜像 `<scheme>/build/lexicon.ym`
    let lexicon_dst = build_dir.join(COMPILED_LEXICON_FILE);
    if !lexicon_map.is_empty() {
        let mut tsv = String::with_capacity(lexicon_map.len() * 24);
        for ((pinyin, word), weight) in &lexicon_map {
            tsv.push_str(word);
            tsv.push('\t');
            tsv.push_str(pinyin);
            tsv.push('\t');
            tsv.push_str(&weight.to_string());
            tsv.push('\n');
        }
        let dict = Dictionary::parse(&tsv).map_err(|e| format!("编译 lexicon.ym 失败: {e}"))?;
        let tmp = lexicon_dst.with_extension("ym.tmp");
        let meta = Metadata {
            name: scheme_id.to_owned(),
            entries: lexicon_map.len() as u64,
            generator: "yima-platform".to_owned(),
            ..Metadata::default()
        };
        dict.write_qj(&tmp, &meta)
            .map_err(|e| format!("写出 lexicon.ym 失败: {e}"))?;
        if lexicon_dst.exists() {
            let _ = fs::remove_file(&lexicon_dst);
        }
        fs::rename(&tmp, &lexicon_dst).map_err(|e| e.to_string())?;
        stats.lexicon_entries = lexicon_map.len();
    } else if lexicon_dst.exists() {
        let _ = fs::remove_file(&lexicon_dst);
    }

    // 2) `;辅码` -> `<scheme>/build/aux.tsv`
    let aux_dst = build_dir.join(COMPILED_AUX_TSV);
    if !aux_set.is_empty() {
        let mut buf = String::with_capacity(aux_set.len() * 12);
        for (ch, code) in aux_set.keys() {
            buf.push_str(ch);
            buf.push('\t');
            buf.push_str(code);
            buf.push('\n');
        }
        write_atomic_file(&aux_dst, buf.as_bytes()).map_err(|e| e.to_string())?;
        stats.aux_entries = aux_set.len();
    } else if aux_dst.exists() {
        let _ = fs::remove_file(&aux_dst);
    }

    // 3) 无空格简码 & 中英混词 -> `<scheme>/build/shortcodes.{source,ymsc}`
    if !shortcodes_map.is_empty() {
        let mut sc_buf = String::with_capacity(shortcodes_map.len() * 20);
        let mut sc_count = 0usize;
        for (code, words) in &shortcodes_map {
            for word in words {
                sc_buf.push_str(code);
                sc_buf.push('\t');
                sc_buf.push_str(word);
                sc_buf.push('\n');
                sc_count += 1;
            }
        }
        let table = ShortcodeTable::parse_text(&sc_buf);
        if !table.is_empty() {
            let _ = ShortcodeTable::import_previewed(local_schemes_root, scheme_id, table, false)
                .map_err(|e| format!("保存简码表失败: {e}"))?;
            stats.shortcodes_entries = sc_count;
        }
    }

    // 4) `;` 引导符号 -> `<local_schemes_root>/<scheme_id>/build/use_symbols.ymsym`
    if !semicolon_lines.is_empty() {
        let raw = semicolon_lines.join("\n");
        let _ = import_semicolon_phrases(&raw, local_schemes_root, Some(scheme_id), false)
            .map_err(|e| format!("保存引导符号失败: {e}"))?;
        stats.semicolon_entries = semicolon_lines.len();
    }

    let manifest = DeployManifest {
        version: 1,
        scheme_id: scheme_id.to_owned(),
        sources: stamps,
        lexicon_entries: stats.lexicon_entries,
        aux_entries: stats.aux_entries,
        shortcodes_entries: stats.shortcodes_entries,
        semicolon_entries: stats.semicolon_entries,
    };
    let manifest_json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    write_atomic_file(&build_dir.join(DEPLOY_MANIFEST_FILE), &manifest_json)
        .map_err(|e| e.to_string())?;
    Ok(stats)
}

/// 亚毫秒级变更检测（仅 `stat()` 元数据比较 `(modified_nanos, size)`，不读取词表正文，供启动 / 打开设置提示「重新部署」）。
pub fn scheme_bundle_needs_deploy(scheme_dir: &Path) -> bool {
    scheme_bundle_needs_deploy_in(scheme_dir, &scheme_dir.join("build"), None)
}

pub fn scheme_bundle_needs_deploy_in(
    scheme_dir: &Path,
    build_dir: &Path,
    override_toml_dir: Option<&Path>,
) -> bool {
    let manifest_path = build_dir.join(DEPLOY_MANIFEST_FILE);
    let Ok(raw) = fs::read_to_string(&manifest_path) else {
        // 没有 manifest 但目录下存在 Rime 根词库或子依赖表时提示首次编译部署
        let plan = discover_scheme_dict_plan_with_override(scheme_dir, override_toml_dir);
        return plan.root_dict_file.is_some() || !plan.items.is_empty();
    };
    let Ok(manifest) = serde_json::from_str::<DeployManifest>(&raw) else {
        return true;
    };
    for old in &manifest.sources {
        let abs = if old.rel_path == "scheme.toml"
            && let Some(ovr) = override_toml_dir
            && ovr.join("scheme.toml").is_file()
        {
            ovr.join("scheme.toml")
        } else {
            scheme_dir.join(&old.rel_path)
        };
        match stat_stamp(scheme_dir, &abs) {
            Some(cur) if cur.modified_nanos == old.modified_nanos && cur.size == old.size => {}
            _ => return true,
        }
    }
    // 检查当前方案 config 中新增的启用表是否不在 manifest 中
    let plan = discover_scheme_dict_plan_with_override(scheme_dir, override_toml_dir);
    let old_set: HashSet<&str> = manifest.sources.iter().map(|s| s.rel_path.as_str()).collect();
    for item in plan.items {
        if item.enabled && item.exists {
            let norm = item.rel_path.replace('\\', "/");
            if !old_set.contains(norm.as_str()) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_root() -> PathBuf {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "yima-rime-tree-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn discovers_commented_import_tables_persists_toml_and_runs_four_way_compile() {
        let schemes = temp_root();
        let scheme = schemes.join("pinyin_test");
        fs::create_dir_all(scheme.join("cn_dicts/others")).unwrap();

        fs::write(
            scheme.join("pinyin_test.schema.yaml"),
            "schema:\n  schema_id: pinyin_test\ntranslator:\n  dictionary: pinyin_test\n",
        )
        .unwrap();
        fs::write(
            scheme.join("pinyin_test.dict.yaml"),
            "---\nname: pinyin_test\nimport_tables:\n  - cn_dicts/zi # 单字表\n  #- cn_dicts/others/abbrev # 简码库\n  - cn_dicts/others/mixed # 中英混合\n...\n",
        )
        .unwrap();
        fs::write(
            scheme.join("cn_dicts/zi.dict.yaml"),
            "---\nname: zi\n...\n啊\ta;ui\t241941\n",
        )
        .unwrap();
        fs::write(
            scheme.join("cn_dicts/others/abbrev.dict.yaml"),
            "---\nname: abbrev\n...\n按照\tav\n",
        )
        .unwrap();
        fs::write(
            scheme.join("cn_dicts/others/mixed.dict.yaml"),
            "---\nname: mixed\nsort: original\n...\n3D\t3D\n；\t;;\n",
        )
        .unwrap();

        // 1. 解析依赖树，连同被 `#-` 注释的 abbrev 一起列出
        let plan = discover_scheme_dict_plan(&scheme);
        assert_eq!(plan.items.len(), 3);
        assert!(plan.items[0].enabled);
        assert!(!plan.items[1].enabled);
        assert!(plan.items[2].enabled);

        // 2. 勾选 abbrev + 开启 independent_dict，保存到 scheme.toml（不动 .dict.yaml）
        save_scheme_dict_selection(
            &scheme,
            &[
                "cn_dicts/zi.dict.yaml".to_owned(),
                "cn_dicts/others/abbrev.dict.yaml".to_owned(),
                "cn_dicts/others/mixed.dict.yaml".to_owned(),
            ],
            true,
        )
        .unwrap();
        let reloaded = discover_scheme_dict_plan(&scheme);
        assert!(reloaded.independent_dict);
        assert!(reloaded.items[1].enabled);
        assert!(scheme_bundle_needs_deploy(&scheme));

        // 3. 单遍四路归并编译到 build/
        let stats = compile_scheme_rime_bundle(&schemes, &scheme, "pinyin_test").unwrap();
        assert_eq!(stats.lexicon_entries, 1);
        assert_eq!(stats.aux_entries, 1);
        assert!(stats.shortcodes_entries >= 2);
        assert_eq!(stats.semicolon_entries, 1);
        assert!(scheme.join("build").join(COMPILED_LEXICON_FILE).is_file());
        assert!(scheme.join("build").join(COMPILED_AUX_TSV).is_file());
        assert!(scheme.join("build").join("pinyin_test_simp.ymsc").is_file());
        assert!(scheme.join("build").join(COMPILED_GUIDE_BIN).is_file());
        assert!(!scheme_bundle_needs_deploy(&scheme));

        // 4. 恢复默认 .dict.yaml 选择
        reset_scheme_dict_selection(&scheme).unwrap();
        let after_reset = discover_scheme_dict_plan(&scheme);
        assert!(!after_reset.items[1].enabled);

        let _ = fs::remove_dir_all(&schemes);
    }
}
