//! 下完、核对过之后怎么装：模型是 tar.gz 里的一个目录，词库是一个 `.qjz`。中途失败都不动原来装着的。

use std::fs::File;
use std::io::{BufReader, Read, Seek, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use yima_format::{Container, Kind, MODEL_EXTENSION, is_model_ext, qjz};
use zip::ZipArchive;

use crate::DownloadError;
use crate::path::{is_safe_name, is_safe_rel_path};
use crate::release_auth::{self, PROOF_FILE, Proof};

/// 模型目录里记录已安装 Release 标签的文件名；旧版未写入该文件时视为待更新。
pub const RELEASE_TAG_FILE: &str = ".release-tag";

/// 离线模型包最多允许的归档条目数与最大解压体积（2 GiB，防 zip bomb）。
const MAX_OFFLINE_ENTRIES: usize = 512;
const MAX_OFFLINE_UNPACK_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const OFFLINE_RELEASE_TAG: &str = "offline";

/// 离线模型包导入结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineModelInstall {
    /// 安装在 `downloads/models/<model_id>/` 下的模型目录名（如 `"zhiyi-flash"`、`"hanzhang-tongbian"`）。
    pub model_id: String,
    /// 最终模型目录路径。
    pub install_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// 模型：压缩包里的 `archive_dir` 整个换进下载目录（`downloads/`）下的 `install_dir`（与输入法读的位置一致）。
    Archive {
        archive_dir: String,

        install_dir: String,
    },

    /// 词库：`.qjz` 解成下载目录（`downloads/`）下的 `dest`（相对路径，如 `dicts/domain-medicine.qj`），解出来要是 `kind`。
    Qjz { dest: String, kind: Kind },
}

impl Install {
    /// 装到的目录的上一级：下载的临时目录放这里。
    pub(crate) fn parent(&self, downloads: &Path) -> PathBuf {
        let target = self.target(downloads);
        target.parent().map_or(target.clone(), Path::to_path_buf)
    }

    /// 清单里的相对路径先校验再拼：`install_dir` 与 `archive_dir` 都来自远端 `index.json`，
    /// 带 `..` 或绝对路径时会落到下载目录外面（`run` 会先建父目录、再换名字）。
    pub(crate) fn check(&self) -> Result<(), DownloadError> {
        let (archive_dir, install_dir) = match self {
            Self::Archive {
                archive_dir,
                install_dir,
            } => (Some(archive_dir.as_str()), install_dir.as_str()),
            Self::Qjz { dest, .. } => (None, dest.as_str()),
        };
        let unsafe_path =
            !is_safe_rel_path(install_dir) || archive_dir.is_some_and(|dir| !is_safe_rel_path(dir));
        if unsafe_path {
            return Err(DownloadError::BadManifest(
                "index points outside the download directory".to_owned(),
            ));
        }
        Ok(())
    }

    pub(crate) fn target(&self, downloads: &Path) -> PathBuf {
        match self {
            Self::Archive { install_dir, .. } => downloads.join(install_dir),
            Self::Qjz { dest, .. } => downloads.join(dest),
        }
    }

    /// 把下好的 `archive` 装进下载目录；`work` 是这次下载的临时目录，`tag` 记进模型目录用于判断是否有更新。
    pub(crate) fn run(
        &self,
        archive: &Path,
        work: &Path,
        downloads: &Path,
        tag: &str,
    ) -> Result<(), DownloadError> {
        self.check()?;
        let _lock = crate::install_lock::acquire(&self.target(downloads))?;
        self.run_under_lock(archive, work, downloads, tag, None)
    }

    pub(crate) fn run_under_lock(
        &self,
        archive: &Path,
        work: &Path,
        downloads: &Path,
        tag: &str,
        proof: Option<&Proof>,
    ) -> Result<(), DownloadError> {
        self.check()?;
        let target = self.target(downloads);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| DownloadError::CantCreateInstallDir(error.to_string()))?;
        }
        match self {
            Self::Archive { archive_dir, .. } => {
                recover_previous(&target)?;
                let current = release_auth::installed(&target)?;
                let verified = if let Some(proof) = proof {
                    let verified = proof.verify()?;
                    let model_id = target
                        .file_name()
                        .and_then(|name| name.to_str())
                        .ok_or(DownloadError::WrongManifest)?;
                    verified.check(model_id, tag, current.as_ref())?;
                    Some((verified.archive_sha256, proof.to_record()?))
                } else if current.is_some() {
                    return Err(unsigned_replacement());
                } else {
                    None
                };
                unpack_archive(archive, archive_dir, work, &target, tag, verified.as_ref())
            }
            // unpack 先写旁边的 .qj.part、校验过种类才改名换上；若远端包仍带旧头或旧后缀则统一为 YIMA/.ym
            Self::Qjz { kind, .. } => qjz::unpack(archive, &target, *kind)
                .map(|_| {
                    let legacy = target.with_extension(yima_format::EXTENSION);
                    if target != legacy && legacy.is_file() {
                        let _ = std::fs::remove_file(&legacy);
                    }
                    if target.extension().and_then(|e| e.to_str()) == Some(yima_format::EXTENSION) {
                        let _ = yima_format::upgrade_legacy_container(&target, *kind);
                    }
                })
                .map_err(|error| DownloadError::UnpackFailed(error.to_string())),
        }
    }
}

/// 解到临时目录，写入 Release 标签后再把旧的模型目录换掉。
fn unpack_archive(
    archive: &Path,
    archive_dir: &str,
    work: &Path,
    target: &Path,
    tag: &str,
    verified: Option<&(String, Vec<u8>)>,
) -> Result<(), DownloadError> {
    let extracted = work.join("extracted");
    if extracted.exists() {
        std::fs::remove_dir_all(&extracted)
            .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
    }
    let mut file =
        File::open(archive).map_err(|error| DownloadError::CantOpen(error.to_string()))?;
    if let Some((expected_digest, _)) = verified {
        let mut digest = Sha256::new();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let n = file
                .read(&mut buffer)
                .map_err(|error| DownloadError::CantOpen(error.to_string()))?;
            if n == 0 {
                break;
            }
            digest.update(&buffer[..n]);
        }
        if crate::fetch::hex(&digest.finalize()) != *expected_digest {
            return Err(DownloadError::BadArchive);
        }
        file.rewind()
            .map_err(|error| DownloadError::CantOpen(error.to_string()))?;
    }
    unpack_model_tar(file, &extracted)?;

    let source = extracted.join(archive_dir);
    if !source.is_dir() {
        return Err(DownloadError::NoArchiveDir);
    }
    reject_supplied_proof(&source)?;
    std::fs::write(source.join(RELEASE_TAG_FILE), tag)
        .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
    if let Some((_, record)) = verified {
        // 证明必须在模型目录切换前就存在，不能在新模型公开后才补记。
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(source.join(PROOF_FILE))
            .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
        file.write_all(record)
            .and_then(|()| file.sync_all())
            .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
    }
    replace_dir_under_lock(&source, work, target)
}

/// 在同一安装锁下切换目录；失败时回滚，并保留上一版的相邻恢复目录。
fn replace_dir(source: &Path, work: &Path, target: &Path) -> Result<(), DownloadError> {
    let _lock = crate::install_lock::acquire(target)?;
    recover_previous(target)?;
    if release_auth::installed(target)?.is_some() {
        return Err(unsigned_replacement());
    }
    reject_supplied_proof(source)?;
    replace_dir_under_lock(source, work, target)
}

fn unsigned_replacement() -> DownloadError {
    DownloadError::BadManifest("unsigned package cannot replace a signed model".into())
}

fn reject_supplied_proof(source: &Path) -> Result<(), DownloadError> {
    let entries = match std::fs::read_dir(source) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(DownloadError::CantOpen(error.to_string())),
    };
    for entry in entries {
        let entry = entry.map_err(|error| DownloadError::CantOpen(error.to_string()))?;
        if entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(PROOF_FILE)
        {
            return Err(DownloadError::BadManifest(
                "model package carries a reserved proof record".into(),
            ));
        }
    }
    Ok(())
}

fn unpack_model_tar(file: File, target: &Path) -> Result<(), DownloadError> {
    let unpack_error = |error: std::io::Error| DownloadError::UnpackFailed(error.to_string());
    std::fs::create_dir_all(target)
        .map_err(|error| DownloadError::CantCreateInstallDir(error.to_string()))?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(BufReader::new(file)));
    let mut total = 0u64;
    for (index, entry) in archive.entries().map_err(unpack_error)?.enumerate() {
        if index >= MAX_OFFLINE_ENTRIES {
            return Err(DownloadError::TooLarge);
        }
        let mut entry = entry.map_err(unpack_error)?;
        let kind = entry.header().entry_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err(DownloadError::UnpackFailed(
                "links and special tar entries are not supported".into(),
            ));
        }
        let raw = entry.path_bytes();
        let raw = std::str::from_utf8(&raw)
            .map_err(|_| DownloadError::UnpackFailed("model path is not UTF-8".into()))?;
        let raw = raw.trim_end_matches('/');
        let raw = raw.strip_prefix("./").unwrap_or(raw);
        if raw == "." && kind.is_dir() {
            continue;
        }
        if validate_archive_rel_path(raw)?
            .iter()
            .any(|piece| piece.eq_ignore_ascii_case(PROOF_FILE))
        {
            return Err(DownloadError::BadManifest(
                "model package carries a reserved proof record".into(),
            ));
        }
        total = total
            .checked_add(entry.size())
            .filter(|size| *size <= MAX_OFFLINE_UNPACK_BYTES)
            .ok_or(DownloadError::TooLarge)?;
        if !entry.unpack_in(target).map_err(unpack_error)? {
            return Err(DownloadError::UnpackFailed(
                "model path does not stay inside staging".into(),
            ));
        }
    }
    Ok(())
}

fn replace_dir_under_lock(source: &Path, _work: &Path, target: &Path) -> Result<(), DownloadError> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| DownloadError::CantCreateInstallDir(error.to_string()))?;
    }
    let old = backup_path(target)?;
    recover_previous(target)?;
    if target.exists() {
        if old.exists() {
            std::fs::remove_dir_all(&old)
                .map_err(|error| DownloadError::CantMoveOld(error.to_string()))?;
        }
        rename_dir(target, &old).map_err(|error| DownloadError::CantMoveOld(error.to_string()))?;
    }
    if let Err(error) = std::fs::rename(source, target) {
        if old.exists()
            && let Err(restore) = rename_dir(&old, target)
        {
            return Err(DownloadError::CantInstall(format!(
                "{error}; previous installation retained at {0}: {restore}",
                old.display()
            )));
        }
        return Err(DownloadError::CantInstall(error.to_string()));
    }
    Ok(())
}

fn backup_path(target: &Path) -> Result<PathBuf, DownloadError> {
    let mut name = std::ffi::OsString::from(".");
    name.push(target.file_name().ok_or_else(|| {
        DownloadError::CantInstall("installation target is missing a file name".into())
    })?);
    name.push(".previous");
    Ok(target.with_file_name(name))
}

/// 在获得目标锁后恢复上次可能停在两次目录改名之间的安装。
pub(crate) fn recover_previous(target: &Path) -> Result<(), DownloadError> {
    let old = backup_path(target)?;
    if old.is_symlink() || target.is_symlink() {
        return Err(DownloadError::CantMoveOld(
            "model path must not be a symlink".into(),
        ));
    }
    if old.exists() && !target.exists() {
        rename_dir(&old, target).map_err(|error| DownloadError::CantMoveOld(error.to_string()))?;
    }
    Ok(())
}

/// 导入本地离线模型包（支持 `.zip`、`.tar.gz`/`.tgz`、已解压的模型目录或 `.qjm` 单文件），
/// 校验路径遍历与模型文件后安装到 `<downloads>/models/<id>/`。
pub fn import_offline_model(
    source: &Path,
    downloads: &Path,
    target_id: Option<&str>,
) -> Result<OfflineModelInstall, DownloadError> {
    if !source.exists() {
        return Err(DownloadError::CantOpen(format!(
            "source does not exist: {}",
            source.display()
        )));
    }
    let models_root = downloads.join("models");
    std::fs::create_dir_all(&models_root)
        .map_err(|error| DownloadError::CantCreateInstallDir(error.to_string()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let work = models_root.join(format!(".import-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&work)
        .map_err(|error| DownloadError::CantCreateDir(error.to_string()))?;
    struct WorkGuard(PathBuf);
    impl Drop for WorkGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _guard = WorkGuard(work.clone());

    let model_id = if source.is_dir() {
        import_dir(source, &work, downloads, target_id)?
    } else if has_model_ext(source) {
        import_qjm(source, &work, downloads, target_id)?
    } else if has_ext(source, "zip") {
        import_zip(source, &work, downloads, target_id)?
    } else if is_tar_gz(source) {
        import_tar_gz(source, &work, downloads, target_id)?
    } else {
        return Err(DownloadError::UnpackFailed(
            "unsupported offline model package (expected .zip, .tar.gz, .ymm, .qjm, or directory)"
                .to_owned(),
        ));
    };

    Ok(OfflineModelInstall {
        install_dir: downloads.join("models").join(&model_id),
        model_id,
    })
}

fn has_ext(path: &Path, expected: &str) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(expected))
}

fn has_model_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(is_model_ext)
}

fn is_tar_gz(path: &Path) -> bool {
    if has_ext(path, "tgz") {
        return true;
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(".tar.gz"))
}

fn resolve_install_target(
    model_id: &str,
    downloads: &Path,
) -> Result<(String, PathBuf), DownloadError> {
    if !is_safe_name(model_id) {
        return Err(DownloadError::BadManifest(format!(
            "invalid offline model id: {model_id}"
        )));
    }
    let install_dir = format!("models/{model_id}");
    let check = Install::Archive {
        archive_dir: model_id.to_owned(),
        install_dir: install_dir.clone(),
    };
    check.check()?;
    Ok((install_dir.clone(), downloads.join(&install_dir)))
}

fn write_offline_tag_if_missing(dir: &Path) -> Result<(), DownloadError> {
    let tag_path = dir.join(RELEASE_TAG_FILE);
    if !tag_path.exists() {
        std::fs::write(&tag_path, OFFLINE_RELEASE_TAG)
            .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
    }
    Ok(())
}

fn is_model_marker(name: &str) -> bool {
    name == "model.safetensors" || name == "laya.int8g.onnx" || has_model_ext(Path::new(name))
}

fn is_ignored_metadata(name: &str) -> bool {
    name == "__MACOSX"
        || name.starts_with("__MACOSX/")
        || name
            .rsplit('/')
            .next()
            .is_some_and(|base| base == ".DS_Store" || base.starts_with("._"))
}

fn is_reserved_windows_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn validate_archive_rel_path(raw: &str) -> Result<Vec<&str>, DownloadError> {
    if raw.is_empty()
        || raw.starts_with('/')
        || raw.contains('\\')
        || raw.contains(':')
        || raw.contains('\0')
    {
        return Err(DownloadError::UnpackFailed(format!(
            "unsafe archive path: {raw}"
        )));
    }
    let mut parts = Vec::new();
    for segment in raw.split('/') {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.ends_with(['.', ' '])
            || is_reserved_windows_name(segment)
        {
            return Err(DownloadError::UnpackFailed(format!(
                "unsafe archive path segment: {raw}"
            )));
        }
        parts.push(segment);
    }
    Ok(parts)
}

fn validate_qjm(path: &Path) -> Result<(), DownloadError> {
    Container::open(path, Kind::Model)
        .map_err(|error| DownloadError::UnpackFailed(error.to_string()))?;
    Ok(())
}

/// 校验一个已整理好的模型目录里包含可加载的模型文件（`.safetensors` / `.onnx` / 合法 `.qjm`）。
fn validate_staged_model_dir(dir: &Path) -> Result<(), DownloadError> {
    if dir.join("model.safetensors").is_file() || dir.join("laya.int8g.onnx").is_file() {
        return Ok(());
    }
    let mut qjms = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && has_model_ext(&path) {
                qjms.push(path);
            }
        }
    }
    if qjms.is_empty() {
        return Err(DownloadError::NoArchiveDir);
    }
    for qjm in qjms {
        validate_qjm(&qjm)?;
    }
    Ok(())
}

fn infer_model_id_from_hint(hint: &str) -> Option<String> {
    let trimmed = hint.trim().trim_matches('/');
    let trimmed = trimmed.strip_prefix("models/").unwrap_or(trimmed);
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let known = match lower.as_str() {
        "zhiyi/feather" | "feather" => Some("zhiyi-feather"),
        "zhiyi/flash" | "flash" => Some("zhiyi-flash"),
        "zhiyi/pumpkin" | "pumpkin" => Some("zhiyi-pumpkin"),
        "hanzhang/tongbian" | "tongbian" => Some("hanzhang-tongbian"),
        "zhiyi-onnx" | "zhiyi" => Some("zhiyi"),
        _ if lower.starts_with("zhiyi-feather") => Some("zhiyi-feather"),
        _ if lower.starts_with("zhiyi-flash") => Some("zhiyi-flash"),
        _ if lower.starts_with("zhiyi-pumpkin") => Some("zhiyi-pumpkin"),
        _ if lower.starts_with("hanzhang-tongbian") => Some("hanzhang-tongbian"),
        _ if lower.starts_with("zhiyi-onnx-") || lower.starts_with("zhiyi-v") => Some("zhiyi"),
        _ => None,
    };
    if let Some(id) = known {
        return Some(id.to_owned());
    }
    let candidate: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let candidate = candidate.trim_matches('.').to_owned();
    is_safe_name(&candidate).then_some(candidate)
}

fn import_qjm(
    source: &Path,
    work: &Path,
    downloads: &Path,
    target_id: Option<&str>,
) -> Result<String, DownloadError> {
    validate_qjm(source)?;
    let model_id = match target_id {
        Some(id) => id.to_owned(),
        None => source
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(infer_model_id_from_hint)
            .filter(|id| id == "hanzhang-tongbian")
            .unwrap_or_else(|| "hanzhang-tongbian".to_owned()),
    };
    let (_, target) = resolve_install_target(&model_id, downloads)?;
    let staging = work.join("staging");
    std::fs::create_dir_all(&staging)
        .map_err(|error| DownloadError::CantCreateDir(error.to_string()))?;
    let file_name = source
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| is_safe_name(n) && has_model_ext(Path::new(n)))
        .map_or_else(
            || Path::new("model").with_extension(MODEL_EXTENSION),
            PathBuf::from,
        );
    std::fs::copy(source, staging.join(file_name))
        .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
    write_offline_tag_if_missing(&staging)?;
    replace_dir(&staging, work, &target)?;
    Ok(model_id)
}

fn find_model_dir_with_prefix(root: &Path, max_depth: usize) -> Option<(PathBuf, String)> {
    let has_markers = |dir: &Path| {
        std::fs::read_dir(dir).ok().is_some_and(|entries| {
            entries.flatten().any(|entry| {
                entry.path().is_file() && entry.file_name().to_str().is_some_and(is_model_marker)
            })
        })
    };
    if has_markers(root) {
        return Some((root.to_path_buf(), String::new()));
    }
    if max_depth == 0 {
        return None;
    }
    let mut subdirs = Vec::new();
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.starts_with('.') || name_str == "__MACOSX" {
            continue;
        }
        let path = entry.path();
        if let Ok(meta) = std::fs::symlink_metadata(&path)
            && meta.is_dir()
            && !meta.file_type().is_symlink()
        {
            subdirs.push((path, name_str.to_owned()));
        }
    }
    if subdirs.len() != 1 {
        return None;
    }
    let (child, child_name) = subdirs.into_iter().next()?;
    let (found, rest) = find_model_dir_with_prefix(&child, max_depth - 1)?;
    let prefix = if rest.is_empty() {
        child_name
    } else {
        format!("{child_name}/{rest}")
    };
    Some((found, prefix))
}

fn copy_dir_safe(src: &Path, dst: &Path) -> Result<(), DownloadError> {
    std::fs::create_dir_all(dst)
        .map_err(|error| DownloadError::CantCreateDir(error.to_string()))?;
    let entries =
        std::fs::read_dir(src).map_err(|error| DownloadError::CantOpen(error.to_string()))?;
    for entry in entries {
        let entry = entry.map_err(|error| DownloadError::CantOpen(error.to_string()))?;
        let name = entry.file_name();
        let name_str = name.to_str().ok_or_else(|| {
            DownloadError::UnpackFailed("non-UTF-8 file name in model directory".to_owned())
        })?;
        if is_ignored_metadata(name_str) {
            continue;
        }
        if name_str == "." || name_str == ".." || is_reserved_windows_name(name_str) {
            return Err(DownloadError::UnpackFailed(format!(
                "unsafe file name in model directory: {name_str}"
            )));
        }
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|error| DownloadError::CantOpen(error.to_string()))?;
        if meta.file_type().is_symlink() {
            return Err(DownloadError::UnpackFailed(format!(
                "symlink not allowed in model directory: {}",
                path.display()
            )));
        }
        let out = dst.join(name_str);
        if meta.is_dir() {
            copy_dir_safe(&path, &out)?;
        } else if meta.is_file() {
            std::fs::copy(&path, &out)
                .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
        }
    }
    Ok(())
}

fn import_dir(
    source: &Path,
    work: &Path,
    downloads: &Path,
    target_id: Option<&str>,
) -> Result<String, DownloadError> {
    let (model_root, nested_prefix) =
        find_model_dir_with_prefix(source, 2).ok_or(DownloadError::NoArchiveDir)?;
    let model_id = match target_id {
        Some(id) => id.to_owned(),
        None => {
            let hint = if !nested_prefix.is_empty() {
                Some(nested_prefix)
            } else {
                source
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_owned)
            };
            hint.as_deref()
                .and_then(infer_model_id_from_hint)
                .ok_or_else(|| {
                    DownloadError::BadManifest(
                        "cannot infer model id from directory name".to_owned(),
                    )
                })?
        }
    };
    let (_, target) = resolve_install_target(&model_id, downloads)?;
    let staging = work.join("staging");
    copy_dir_safe(&model_root, &staging)?;
    validate_staged_model_dir(&staging)?;
    write_offline_tag_if_missing(&staging)?;
    replace_dir(&staging, work, &target)?;
    Ok(model_id)
}

fn import_zip(
    source: &Path,
    work: &Path,
    downloads: &Path,
    target_id: Option<&str>,
) -> Result<String, DownloadError> {
    let file = File::open(source).map_err(|error| DownloadError::CantOpen(error.to_string()))?;
    let mut archive = ZipArchive::new(BufReader::new(file))
        .map_err(|error| DownloadError::UnpackFailed(error.to_string()))?;
    if archive.len() > MAX_OFFLINE_ENTRIES {
        return Err(DownloadError::TooLarge);
    }

    struct EntryInfo {
        index: usize,
        parts: Vec<String>,
    }

    let mut entries = Vec::new();
    let mut marker_prefixes: Vec<Vec<String>> = Vec::new();
    for index in 0..archive.len() {
        let raw_entry = archive
            .by_index_raw(index)
            .map_err(|error| DownloadError::UnpackFailed(error.to_string()))?;
        let name = raw_entry
            .name()
            .map_err(|error| DownloadError::UnpackFailed(error.to_string()))?
            .into_owned();
        if raw_entry.is_dir() || is_ignored_metadata(&name) {
            continue;
        }
        if raw_entry.is_symlink() {
            return Err(DownloadError::UnpackFailed(format!(
                "symlink entry in zip is not allowed: {name}"
            )));
        }
        if raw_entry.encrypted() {
            return Err(DownloadError::UnpackFailed(
                "encrypted zip entry is not supported".to_owned(),
            ));
        }
        if raw_entry.enclosed_name().is_none() {
            return Err(DownloadError::UnpackFailed(format!(
                "unsafe archive path: {name}"
            )));
        }
        let parts: Vec<String> = validate_archive_rel_path(&name)?
            .into_iter()
            .map(str::to_owned)
            .collect();
        if let Some((file_name, parent)) = parts.split_last()
            && is_model_marker(file_name)
        {
            marker_prefixes.push(parent.to_vec());
        }
        entries.push(EntryInfo { index, parts });
    }

    if marker_prefixes.is_empty() {
        return Err(DownloadError::NoArchiveDir);
    }
    let first_prefix = &marker_prefixes[0];
    if marker_prefixes.iter().any(|p| p != first_prefix) || first_prefix.len() > 3 {
        return Err(DownloadError::NoArchiveDir);
    }
    let prefix = first_prefix.clone();

    let model_id = match target_id {
        Some(id) => id.to_owned(),
        None => {
            let prefix_hint = (!prefix.is_empty()).then(|| prefix.join("/"));
            prefix_hint
                .as_deref()
                .and_then(infer_model_id_from_hint)
                .or_else(|| {
                    source
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .and_then(infer_model_id_from_hint)
                })
                .ok_or_else(|| {
                    DownloadError::BadManifest("cannot infer model id from zip archive".to_owned())
                })?
        }
    };
    let (_, target) = resolve_install_target(&model_id, downloads)?;

    let staging = work.join("staging");
    std::fs::create_dir_all(&staging)
        .map_err(|error| DownloadError::CantCreateDir(error.to_string()))?;
    let mut total_bytes: u64 = 0;
    for entry in entries {
        if !entry.parts.starts_with(&prefix) {
            continue;
        }
        let rel_parts = &entry.parts[prefix.len()..];
        if rel_parts.is_empty() {
            continue;
        }
        let mut out_path = staging.clone();
        for seg in rel_parts {
            out_path.push(seg);
        }
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| DownloadError::CantCreateDir(error.to_string()))?;
        }
        let zip_file = archive
            .by_index(entry.index)
            .map_err(|error| DownloadError::UnpackFailed(error.to_string()))?;
        let remaining = MAX_OFFLINE_UNPACK_BYTES.saturating_sub(total_bytes);
        let mut limited = zip_file.take(remaining.saturating_add(1));
        let mut out_file =
            File::create(&out_path).map_err(|error| DownloadError::CantWrite(error.to_string()))?;
        let copied = std::io::copy(&mut limited, &mut out_file)
            .map_err(|error| DownloadError::UnpackFailed(error.to_string()))?;
        total_bytes = total_bytes.saturating_add(copied);
        if total_bytes > MAX_OFFLINE_UNPACK_BYTES {
            return Err(DownloadError::TooLarge);
        }
    }

    validate_staged_model_dir(&staging)?;
    write_offline_tag_if_missing(&staging)?;
    replace_dir(&staging, work, &target)?;
    Ok(model_id)
}

fn import_tar_gz(
    source: &Path,
    work: &Path,
    downloads: &Path,
    target_id: Option<&str>,
) -> Result<String, DownloadError> {
    let probe = work.join("probe");
    let file = File::open(source).map_err(|error| DownloadError::CantOpen(error.to_string()))?;
    unpack_model_tar(file, &probe)?;

    let (model_root, archive_dir) =
        find_model_dir_with_prefix(&probe, 3).ok_or(DownloadError::NoArchiveDir)?;
    let model_id = match target_id {
        Some(id) => id.to_owned(),
        None => (!archive_dir.is_empty())
            .then_some(archive_dir.as_str())
            .and_then(infer_model_id_from_hint)
            .or_else(|| {
                let name = source.file_name()?.to_str()?;
                let stem = name
                    .strip_suffix(".tar.gz")
                    .or_else(|| name.strip_suffix(".tgz"))
                    .unwrap_or(name);
                infer_model_id_from_hint(stem)
            })
            .ok_or_else(|| {
                DownloadError::BadManifest("cannot infer model id from tar archive".to_owned())
            })?,
    };
    let (install_dir, target) = resolve_install_target(&model_id, downloads)?;
    if archive_dir.is_empty() {
        validate_staged_model_dir(&model_root)?;
        write_offline_tag_if_missing(&model_root)?;
        replace_dir(&model_root, work, &target)?;
    } else {
        validate_staged_model_dir(&model_root)?;
        let _ = std::fs::remove_dir_all(&probe);
        let run_work = work.join("run");
        std::fs::create_dir_all(&run_work)
            .map_err(|error| DownloadError::CantCreateDir(error.to_string()))?;
        Install::Archive {
            archive_dir,
            install_dir,
        }
        .run(source, &run_work, downloads, OFFLINE_RELEASE_TAG)?;
    }
    Ok(model_id)
}

/// Windows 下若输入法后台刚收到卸载配置、正在释放 mmap 权重，短暂重试后再改名换出旧目录。
fn rename_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        for attempt in 0..16 {
            match std::fs::rename(from, to) {
                Ok(()) => return Ok(()),
                Err(error)
                    if (error.kind() == std::io::ErrorKind::PermissionDenied
                        || matches!(error.raw_os_error(), Some(5 | 32 | 1224)))
                        && attempt < 15 =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(150));
                }
                Err(error) => return Err(error),
            }
        }
        std::fs::rename(from, to)
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(from, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    fn qjz(dest: &str) -> Install {
        Install::Qjz {
            dest: dest.to_owned(),
            kind: Kind::Dictionary,
        }
    }

    #[test]
    fn only_plain_relative_paths_are_installed() {
        assert!(qjz("dicts/domain-medicine.qj").check().is_ok());
        assert!(qjz("glossaries/glossary-ja.qj").check().is_ok());
        for bad in [
            "dicts/../../evil.qj",
            "../evil.qj",
            "/etc/passwd",
            "dicts//x.qj",
            "C:/Windows/evil.qj",
        ] {
            assert!(qjz(bad).check().is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn model_archive_directory_is_checked_too() {
        let good = Install::Archive {
            archive_dir: "zhiyi-onnx".to_owned(),
            install_dir: "models/zhiyi-onnx".to_owned(),
        };
        assert!(good.check().is_ok());
        let escapes = [
            Install::Archive {
                archive_dir: "../../..".to_owned(),
                install_dir: "models/zhiyi-onnx".to_owned(),
            },
            Install::Archive {
                archive_dir: "zhiyi-onnx".to_owned(),
                install_dir: "../../Documents".to_owned(),
            },
        ];
        for install in escapes {
            assert!(install.check().is_err());
        }
    }

    fn make_archive(path: &Path, dir: &str, file: &str, content: &[u8]) {
        let out = File::create(path).unwrap();
        let encoder = GzEncoder::new(out, Compression::fast());
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, format!("{dir}/{file}"), content)
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();
    }

    #[test]
    fn interrupted_rename_restores_old_model_before_a_failed_replacement() {
        let root =
            std::env::temp_dir().join(format!("yima-interrupted-swap-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("model");
        let previous = backup_path(&target).unwrap();
        std::fs::create_dir_all(&previous).unwrap();
        std::fs::write(previous.join("model.qjm"), b"old stable").unwrap();
        let missing_staged_model = root.join("missing-new-model");
        assert!(replace_dir(&missing_staged_model, &root, &target).is_err());
        assert_eq!(
            std::fs::read(target.join("model.qjm")).unwrap(),
            b"old stable"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn archive_install_writes_and_updates_release_tag() {
        let root =
            std::env::temp_dir().join(format!("yima-download-install-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let downloads = root.join("downloads");
        let work1 = root.join("work1");
        let work2 = root.join("work2");
        std::fs::create_dir_all(&work1).unwrap();
        std::fs::create_dir_all(&work2).unwrap();

        let archive1 = work1.join("v1.tar.gz");
        make_archive(&archive1, "hanzhang/tongbian", "model.qjm", b"v1-weights");
        let install = Install::Archive {
            archive_dir: "hanzhang/tongbian".to_owned(),
            install_dir: "models/hanzhang-tongbian".to_owned(),
        };
        install
            .run(&archive1, &work1, &downloads, "hanzhang-tongbian-v1.0.0")
            .unwrap();

        let installed = downloads.join("models/hanzhang-tongbian");
        assert_eq!(
            std::fs::read_to_string(installed.join(RELEASE_TAG_FILE)).unwrap(),
            "hanzhang-tongbian-v1.0.0"
        );
        assert_eq!(
            std::fs::read(installed.join("model.qjm")).unwrap(),
            b"v1-weights"
        );

        let archive2 = work2.join("v2.tar.gz");
        make_archive(&archive2, "hanzhang/tongbian", "model.qjm", b"v2-weights");
        install
            .run(
                &archive2,
                &work2,
                &downloads,
                "hanzhang-tongbian-2026-11-20",
            )
            .unwrap();

        assert_eq!(
            std::fs::read_to_string(installed.join(RELEASE_TAG_FILE)).unwrap(),
            "hanzhang-tongbian-2026-11-20"
        );
        assert_eq!(
            std::fs::read(installed.join("model.qjm")).unwrap(),
            b"v2-weights"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    fn build_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for &(name, content) in files {
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )
            .unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn write_test_qjm(path: &Path, kind: Kind) {
        yima_format::Writer::new(kind, &yima_format::Metadata::default())
            .unwrap()
            .section(*b"CONF", b"{}")
            .write_to(path)
            .unwrap();
    }

    #[test]
    fn staged_proof_moves_with_weights_and_bad_digest_leaves_previous_model() {
        let root = std::env::temp_dir().join(format!("yima-staged-proof-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let target = root.join("models/demo");
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("weights.bin"), b"old").unwrap();
        let archive = work.join("candidate.tar.gz");
        make_archive(&archive, "demo", "weights.bin", b"new");
        let record = b"already verified proof bytes".to_vec();
        assert_eq!(
            unpack_archive(
                &archive,
                "demo",
                &work,
                &target,
                "demo-v2",
                Some(&("a".repeat(64), record.clone()))
            ),
            Err(DownloadError::BadArchive),
        );
        assert_eq!(std::fs::read(target.join("weights.bin")).unwrap(), b"old");
        assert!(!target.join(PROOF_FILE).exists());

        let digest = crate::fetch::hex(&Sha256::digest(std::fs::read(&archive).unwrap()));
        unpack_archive(
            &archive,
            "demo",
            &work,
            &target,
            "demo-v2",
            Some(&(digest, record.clone())),
        )
        .unwrap();
        assert_eq!(std::fs::read(target.join("weights.bin")).unwrap(), b"new");
        assert_eq!(std::fs::read(target.join(PROOF_FILE)).unwrap(), record);
        assert_eq!(
            std::fs::read(backup_path(&target).unwrap().join("weights.bin")).unwrap(),
            b"old"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn offline_cannot_replace_an_install_with_a_proof_record_or_supply_its_own() {
        let root = std::env::temp_dir().join(format!("yima-offline-proof-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let model = root.join("models/demo");
        std::fs::create_dir_all(&model).unwrap();
        std::fs::write(model.join("model.safetensors"), b"old").unwrap();
        std::fs::write(model.join(PROOF_FILE), b"unreadable proof fails closed").unwrap();
        let offline = root.join("demo.zip");
        std::fs::write(&offline, build_zip(&[("model.safetensors", b"new")])).unwrap();
        assert!(matches!(
            import_offline_model(&offline, &root, Some("demo")),
            Err(DownloadError::BadManifest(_))
        ));
        assert_eq!(
            std::fs::read(model.join("model.safetensors")).unwrap(),
            b"old"
        );

        let fake = PROOF_FILE.to_ascii_uppercase();
        let offline = root.join("inject-proof.zip");
        std::fs::write(
            &offline,
            build_zip(&[("model.safetensors", b"new"), (&fake, b"reserved")]),
        )
        .unwrap();
        assert!(matches!(
            import_offline_model(&offline, &root, Some("another")),
            Err(DownloadError::BadManifest(_))
        ));
        assert!(!root.join("models/another").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn offline_import_supports_zip_dir_qjm_and_targz() {
        let root =
            std::env::temp_dir().join(format!("yima-download-offline-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let downloads = root.join("downloads");

        // 1. .zip with nested zhiyi/flash/ layout + macOS metadata
        let flash_zip = root.join("some-package.zip");
        std::fs::write(
            &flash_zip,
            build_zip(&[
                ("zhiyi/flash/model.safetensors", b"weights-v1"),
                ("zhiyi/flash/tokenizer.json", b"{}"),
                ("__MACOSX/zhiyi/flash/._model.safetensors", b"junk"),
            ]),
        )
        .unwrap();
        let res = import_offline_model(&flash_zip, &downloads, None).unwrap();
        assert_eq!(res.model_id, "zhiyi-flash");
        assert_eq!(
            std::fs::read(downloads.join("models/zhiyi-flash/model.safetensors")).unwrap(),
            b"weights-v1"
        );
        assert_eq!(
            std::fs::read_to_string(downloads.join("models/zhiyi-flash").join(RELEASE_TAG_FILE))
                .unwrap(),
            "offline"
        );

        // 2. .zip flat layout inferring id from filename, replacing existing
        let flash_zip2 = root.join("zhiyi-flash-2026-12-01.zip");
        std::fs::write(
            &flash_zip2,
            build_zip(&[("model.safetensors", b"weights-v2")]),
        )
        .unwrap();
        let res2 = import_offline_model(&flash_zip2, &downloads, None).unwrap();
        assert_eq!(res2.model_id, "zhiyi-flash");
        assert_eq!(
            std::fs::read(downloads.join("models/zhiyi-flash/model.safetensors")).unwrap(),
            b"weights-v2"
        );
        assert!(!downloads.join("models/zhiyi-flash/tokenizer.json").exists());

        // 3. unpacked directory
        let pumpkin_dir = root.join("zhiyi-pumpkin");
        std::fs::create_dir_all(&pumpkin_dir).unwrap();
        std::fs::write(pumpkin_dir.join("model.safetensors"), b"pumpkin-weights").unwrap();
        let res3 = import_offline_model(&pumpkin_dir, &downloads, None).unwrap();
        assert_eq!(res3.model_id, "zhiyi-pumpkin");
        assert_eq!(
            std::fs::read(downloads.join("models/zhiyi-pumpkin/model.safetensors")).unwrap(),
            b"pumpkin-weights"
        );

        // 4. .qjm file (validated as Kind::Model)
        let qjm_path = root.join("hanzhang-tongbian.qjm");
        write_test_qjm(&qjm_path, Kind::Model);
        let res4 = import_offline_model(&qjm_path, &downloads, None).unwrap();
        assert_eq!(res4.model_id, "hanzhang-tongbian");
        assert!(
            downloads
                .join("models/hanzhang-tongbian/hanzhang-tongbian.qjm")
                .is_file()
        );

        let ymm_path = root.join("hanzhang-tongbian.ymm");
        write_test_qjm(&ymm_path, Kind::Model);
        let res4_new = import_offline_model(&ymm_path, &downloads, None).unwrap();
        assert_eq!(res4_new.model_id, "hanzhang-tongbian");
        assert!(res4_new.install_dir.join("hanzhang-tongbian.ymm").is_file());
        assert!(qjm_path.is_file());
        assert!(ymm_path.is_file());

        // 5. .tar.gz archive reusing Install::run
        let tar_path = root.join("zhiyi-feather-2026-11-27.tar.gz");
        make_archive(
            &tar_path,
            "zhiyi/feather",
            "model.safetensors",
            b"feather-weights",
        );
        let res5 = import_offline_model(&tar_path, &downloads, None).unwrap();
        assert_eq!(res5.model_id, "zhiyi-feather");
        assert_eq!(
            std::fs::read(downloads.join("models/zhiyi-feather/model.safetensors")).unwrap(),
            b"feather-weights"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn offline_import_rejects_traversal_bad_qjm_and_invalid_packages() {
        let root = std::env::temp_dir().join(format!(
            "yima-download-offline-reject-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let downloads = root.join("downloads");

        // Zip with path traversal
        let bad_zip = root.join("zhiyi-flash.zip");
        std::fs::write(
            &bad_zip,
            build_zip(&[("../evil.txt", b"bad"), ("model.safetensors", b"weights")]),
        )
        .unwrap();
        assert!(import_offline_model(&bad_zip, &downloads, None).is_err());
        assert!(!root.join("evil.txt").exists());

        // Zip without model markers
        let empty_zip = root.join("zhiyi-flash-empty.zip");
        std::fs::write(&empty_zip, build_zip(&[("README.md", b"hi")])).unwrap();
        assert!(matches!(
            import_offline_model(&empty_zip, &downloads, None),
            Err(DownloadError::NoArchiveDir)
        ));

        // Wrong kind .qjm (Dictionary instead of Model)
        let bad_qjm = root.join("dict.qjm");
        write_test_qjm(&bad_qjm, Kind::Dictionary);
        assert!(import_offline_model(&bad_qjm, &downloads, None).is_err());

        // Unsafe target_id
        let ok_qjm = root.join("model.qjm");
        write_test_qjm(&ok_qjm, Kind::Model);
        assert!(import_offline_model(&ok_qjm, &downloads, Some("../escape")).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }
}
