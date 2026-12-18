//! 分层全盘设置备份、ZIP 导入导出与 `user/backups/` 本地时间戳快照中心：
//! - 第 1 层：核心设置与方案配置（`config.toml`、`schemes/schemes.toml`、`<id>/scheme.toml`）
//! - 第 2 层：个人源表与自造词（`learning/`、短语、符号表、`build/` 生成表）
//! - 第 3 层：扩展资源包（`dicts/`、`themes/`、`codes/`、`reverse/`）
//! 严禁打包 `user/.env`（WebDAV 密码/API 密钥）、`backups/`、`logs/`、`cache/`、`downloads/`、`models/`；
//! 附带 `manifest.json` SHA-256 逐文件摘要校验与 Zip-Slip 路径防穿越。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const MANIFEST_NAME: &str = "manifest.json";
const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupLayers {
    pub core_config: bool,
    pub personal_data: bool,
    pub resources: bool,
}

impl Default for BackupLayers {
    fn default() -> Self {
        Self {
            core_config: true,
            personal_data: true,
            resources: false,
        }
    }
}

impl From<[bool; 3]> for BackupLayers {
    fn from(v: [bool; 3]) -> Self {
        Self {
            core_config: v[0],
            personal_data: v[1],
            resources: v[2],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupSnapshot {
    pub file_name: String,
    pub path: PathBuf,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BackupManifest {
    version: u32,
    created_at: String,
    layers: Vec<String>,
    files: BTreeMap<String, String>,
}

pub fn backups_dir(user_root: &Path) -> PathBuf {
    user_root.join("backups")
}

pub fn list_snapshots(user_root: &Path) -> Vec<BackupSnapshot> {
    let dir = backups_dir(user_root);
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in rd.filter_map(Result::ok) {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !path.is_file() || !name.ends_with(".zip") {
            continue;
        }
        let meta = entry.metadata().ok();
        let size_kb = meta.as_ref().map_or(0, |m| m.len().div_ceil(1024));
        let modified = meta.and_then(|m| m.modified().ok());
        items.push((modified, BackupSnapshot {
            file_name: name.to_owned(),
            label: format!("{name} ({size_kb} KB)"),
            path,
        }));
    }
    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.file_name.cmp(&a.1.file_name)));
    items.into_iter().map(|(_, s)| s).collect()
}

pub fn timestamp_slug() -> String {
    let now = jiff::ZonedDateTime::now();
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        now.year(),
        now.month(),
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
    )
}

pub fn is_excluded_rel(rel: &str) -> bool {
    let norm = rel.replace('\\', "/");
    let lower = norm.to_ascii_lowercase();
    if lower == ".env" || lower.ends_with("/.env") {
        return true;
    }
    let first = lower.split('/').next().unwrap_or("");
    matches!(first, "backups" | "logs" | "cache" | "downloads" | "models")
}

pub fn safe_archive_rel_path(name: &str) -> Option<PathBuf> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.contains(':') || is_excluded_rel(trimmed) {
        return None;
    }
    let mut out = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => continue,
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn collect_dir_files(base: &Path, prefix: &str, max_file: u64, out: &mut BTreeMap<String, PathBuf>) {
    let Ok(rd) = fs::read_dir(base) else {
        return;
    };
    for entry in rd.filter_map(Result::ok) {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || name.ends_with(".tmp") || name == "removed" {
            continue;
        }
        let rel = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        if is_excluded_rel(&rel) {
            continue;
        }
        if path.is_dir() {
            collect_dir_files(&path, &rel, max_file, out);
        } else if path.is_file() && path.metadata().is_ok_and(|m| m.len() <= max_file) {
            out.insert(rel, path);
        }
    }
}

pub fn collect_backup_files(user_root: &Path, layers: BackupLayers) -> BTreeMap<String, PathBuf> {
    let mut map = BTreeMap::new();
    if layers.core_config {
        let cfg = user_root.join("config.toml");
        if cfg.is_file() {
            map.insert("config.toml".to_owned(), cfg);
        }
        let manifest = user_root.join("schemes").join("schemes.toml");
        if manifest.is_file() {
            map.insert("schemes/schemes.toml".to_owned(), manifest);
        }
        if let Ok(rd) = fs::read_dir(user_root.join("schemes")) {
            for entry in rd.filter_map(Result::ok) {
                let p = entry.path();
                if p.is_dir() {
                    let st = p.join("scheme.toml");
                    if st.is_file()
                        && let Some(id) = p.file_name().and_then(|n| n.to_str())
                    {
                        map.insert(format!("schemes/{id}/scheme.toml"), st);
                    }
                }
            }
        }
    }
    if layers.personal_data {
        collect_dir_files(&user_root.join("learning"), "learning", 32 * 1024 * 1024, &mut map);
        collect_dir_files(
            &user_root.join("schemes").join("public"),
            "schemes/public",
            16 * 1024 * 1024,
            &mut map,
        );
        if let Ok(rd) = fs::read_dir(user_root.join("schemes")) {
            for entry in rd.filter_map(Result::ok) {
                let p = entry.path();
                let Some(id) = p.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !p.is_dir() || id.eq_ignore_ascii_case("public") || id.starts_with('.') {
                    continue;
                }
                let simp_src = format!("{id}_simp.source");
                let simp_prev = format!("{id}_simp.previous");
                let simp_bin = format!("{id}_simp.ymsc");
                for fname in [
                    simp_src.as_str(),
                    simp_prev.as_str(),
                    simp_bin.as_str(),
                    "shortcodes.source",
                    "shortcodes.previous",
                    "shortcodes.ymsc",
                    "use_symbols.ymsym",
                    "use_symbols.ymsym.previous",
                    "pinyin_phrase.txt",
                    "pinyin_phrase.txt.previous",
                    "symbols.yaml",
                    "symbols.yaml.previous",
                    "symbols.ymsym",
                    "guide.ymsym",
                ] {
                    let candidate = p.join("build").join(fname);
                    if candidate.is_file() {
                        map.insert(format!("schemes/{id}/build/{fname}"), candidate);
                    }
                }
                if let Ok(build_entries) = fs::read_dir(p.join("build")) {
                    for bf in build_entries.filter_map(Result::ok) {
                        let candidate = bf.path();
                        if candidate.is_file()
                            && candidate
                                .extension()
                                .is_some_and(|e| e.eq_ignore_ascii_case("ymrev"))
                            && let Some(fname) = candidate.file_name().and_then(|n| n.to_str())
                        {
                            map.insert(format!("schemes/{id}/build/{fname}"), candidate);
                        }
                    }
                }
            }
        }
    }
    if layers.resources {
        collect_dir_files(&user_root.join("dicts"), "dicts", MAX_ENTRY_BYTES, &mut map);
        collect_dir_files(&user_root.join("themes"), "themes", MAX_ENTRY_BYTES, &mut map);
        collect_dir_files(&user_root.join("codes"), "codes", MAX_ENTRY_BYTES, &mut map);
        collect_dir_files(&user_root.join("reverse"), "reverse", MAX_ENTRY_BYTES, &mut map);
    }
    map
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn write_backup_zip(
    user_root: &Path,
    dst_zip: &Path,
    layers: BackupLayers,
) -> Result<usize, String> {
    let entries = collect_backup_files(user_root, layers);
    if entries.is_empty() {
        return Err("没有可备份的数据文件".to_owned());
    }
    if let Some(parent) = dst_zip.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = dst_zip.with_extension("zip.tmp");
    let file = File::create(&tmp).map_err(|e| e.to_string())?;
    let mut writer = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut file_hashes = BTreeMap::new();

    for (rel, abs) in &entries {
        let data = fs::read(abs).map_err(|e| format!("读取 {rel} 失败: {e}"))?;
        file_hashes.insert(rel.clone(), sha256_hex(&data));
        writer
            .start_file(rel, opts)
            .map_err(|e| format!("写入压缩条 {rel} 失败: {e}"))?;
        writer.write_all(&data).map_err(|e| e.to_string())?;
    }

    let mut layer_names = Vec::new();
    if layers.core_config {
        layer_names.push("core_config".to_owned());
    }
    if layers.personal_data {
        layer_names.push("personal_data".to_owned());
    }
    if layers.resources {
        layer_names.push("resources".to_owned());
    }
    let manifest = BackupManifest {
        version: 1,
        created_at: timestamp_slug(),
        layers: layer_names,
        files: file_hashes,
    };
    let manifest_json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    writer
        .start_file(MANIFEST_NAME, opts)
        .map_err(|e| e.to_string())?;
    writer.write_all(&manifest_json).map_err(|e| e.to_string())?;
    let inner = writer.finish().map_err(|e| e.to_string())?;
    let _ = inner.sync_all();

    if dst_zip.exists() {
        let _ = fs::remove_file(dst_zip);
    }
    fs::rename(&tmp, dst_zip).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })?;
    Ok(entries.len())
}

pub fn create_local_snapshot(user_root: &Path, layers: BackupLayers) -> Result<(String, usize), String> {
    let name = format!("backup-{}.zip", timestamp_slug());
    let dst = backups_dir(user_root).join(&name);
    let count = write_backup_zip(user_root, &dst, layers)?;
    Ok((name, count))
}

pub fn restore_backup_zip(
    user_root: &Path,
    config_path: &Path,
    src_zip: &Path,
) -> Result<usize, String> {
    let file = File::open(src_zip).map_err(|e| format!("无法打开备份包: {e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("备份压缩包损坏: {e}"))?;

    let mut manifest_raw = String::new();
    {
        let entry = archive
            .by_name(MANIFEST_NAME)
            .map_err(|_| "备份包缺少 manifest.json，拒绝导入".to_owned())?;
        entry
            .take(1024 * 1024)
            .read_to_string(&mut manifest_raw)
            .map_err(|e| format!("读取清单失败: {e}"))?;
    }
    let manifest: BackupManifest =
        serde_json::from_str(&manifest_raw).map_err(|e| format!("manifest.json 解析失败: {e}"))?;

    let mut staged: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.replace('\\', "/");
        if name == MANIFEST_NAME || entry.is_dir() {
            continue;
        }
        let Some(rel_path) = safe_archive_rel_path(&name) else {
            return Err(format!("备份包包含不安全或禁止路径: {name}"));
        };
        if entry.size() > MAX_ENTRY_BYTES {
            return Err(format!("备份包文件过大: {name}"));
        }
        total = total.saturating_add(entry.size());
        if total > MAX_ARCHIVE_BYTES {
            return Err("备份包总解压大小超出限制".to_owned());
        }
        let expected_hash = manifest
            .files
            .get(&name)
            .ok_or_else(|| format!("manifest.json 未记录文件 {name}，拒绝还原"))?;
        let mut buf = Vec::with_capacity(entry.size() as usize);
        entry.take(MAX_ENTRY_BYTES + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        if sha256_hex(&buf) != *expected_hash {
            return Err(format!("SHA-256 校验失败: {name}"));
        }
        if name == "config.toml" {
            let text = std::str::from_utf8(&buf)
                .map_err(|_| "config.toml 不是有效 UTF-8".to_owned())?;
            let _: yima_platform::Config =
                toml::from_str(text).map_err(|e| format!("备份中的 config.toml 格式有误: {e}"))?;
        }
        let target = if name == "config.toml" {
            config_path.to_path_buf()
        } else {
            user_root.join(rel_path)
        };
        staged.push((target, buf));
    }

    if staged.is_empty() {
        return Err("备份包内没有可还原的有效文件".to_owned());
    }

    // 全部校验通过后再留底现有设定与原子写入
    let safety = backups_dir(user_root).join(format!("before-restore-{}.zip", timestamp_slug()));
    let _ = write_backup_zip(
        user_root,
        &safety,
        BackupLayers {
            core_config: true,
            personal_data: true,
            resources: false,
        },
    );

    let count = staged.len();
    for (target, bytes) in staged {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = target.with_extension("restore.tmp");
        fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
        if target.exists() {
            let _ = fs::remove_file(&target);
        }
        fs::rename(&tmp, &target).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })?;
    }
    Ok(count)
}
