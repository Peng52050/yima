//! 「外观」页的 `.qjt` / `.zip` 主题包导入：从标准 ZIP 归档安全解出主题文件、校验 `theme.json` 与主题 id 后
//! 原子装入用户主题目录（`<数据目录>/themes/<id>/`），在主题卡片预览并由用户应用。

mod archive;
mod error;
mod staging;

#[cfg(test)]
mod tests;

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use yima_render::{Theme, ThemeLibrary};

use self::archive::{extract_entry, open, read_bounded, resolve_layout};
use self::error::ImportError;
use self::staging::Staging;
use super::Settings;
use crate::i18n::{tr, tr_args};
use crate::system::paths;

/// 消息挂在主题行下面。
const SLOT: &str = "themes";

/// 单个主题包最大体积（支持整套 148+ 主题合集压缩包）。
const MAX_ARCHIVE_BYTES: usize = 32 * 1024 * 1024;

/// 解压后的总字节上限，逐条目扣减，防 zip bomb。
const MAX_UNCOMPRESSED_BYTES: usize = 64 * 1024 * 1024;

/// 同一进程里连着导入时让临时目录名不撞。
static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ImportedTheme {
    pub id: String,

    changed_ids: Vec<String>,

    /// `meta.name`，导入成功的提示里显示。
    pub name: String,
}

impl Settings {
    pub(super) fn import_theme(&mut self) {
        let Some(themes_dir) = paths::themes_dir() else {
            self.notice = Some((SLOT, tr("appearance.theme_dir_unavailable").to_owned()));
            return;
        };
        let Some(source) = self
            .file_dialog()
            .set_title(tr("appearance.import_theme_title"))
            .add_filter(tr("appearance.theme_filter"), &["qjt", "zip"])
            .add_filter(tr("import.all_files"), &["*"])
            .pick_file()
        else {
            return;
        };
        let current = self.config.general.theme_id().to_owned();
        match import_theme_archive_with_active(&source, &themes_dir, Some(&current)) {
            Ok(imported) => {
                tracing::info!(id = imported.id, "theme imported");
                self.themes = ThemeLibrary::load(Some(&themes_dir));
                self.theme_page = 0;
                let mut previews = self.previews.borrow_mut();
                for id in &imported.changed_ids {
                    previews.clear_theme(id);
                }
                self.notice = Some((
                    SLOT,
                    tr_args("appearance.theme_imported", &[("name", &imported.name)]),
                ));
            }
            Err(error) => {
                tracing::warn!(reason = error.reason(), ?error, "theme import failed");
                self.notice = Some((
                    SLOT,
                    tr_args("appearance.theme_import_failed", &[("error", &error)]),
                ));
            }
        }
    }
}

/// 校验并解压一个主题包（单主题 `.qjt`/`.zip` 或多主题合集 `.zip`）到 `themes_dir/<id>/`。
/// 同 id 的用户主题整个换掉（旧文件不残留）。
#[cfg(test)]
fn import_theme_archive(archive: &Path, themes_dir: &Path) -> Result<ImportedTheme, ImportError> {
    import_theme_archive_with_active(archive, themes_dir, None)
}

fn import_theme_archive_with_active(
    archive: &Path,
    themes_dir: &Path,
    active: Option<&str>,
) -> Result<ImportedTheme, ImportError> {
    let bytes = read_bounded(archive, MAX_ARCHIVE_BYTES)?;
    let (mut zip, entries) = open(&bytes)?;
    let layout = match resolve_layout(&entries) {
        Ok(layout) => layout,
        Err(single_err) => {
            if let Some(pack) = import_multi_theme_pack(&mut zip, &entries, themes_dir, active)? {
                return Ok(pack);
            }
            return Err(single_err);
        }
    };

    fs::create_dir_all(themes_dir).map_err(ImportError::Write)?;
    let nonce = format!(
        "{}-{}",
        std::process::id(),
        STAGING_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let staging = Staging::new(themes_dir.join(format!(".import-{nonce}")))?;

    let mut remaining = MAX_UNCOMPRESSED_BYTES;
    for (entry, rel_path) in layout {
        let content = extract_entry(&mut zip, entry, remaining)?;
        remaining -= content.len();
        let target = staging.path().join(&rel_path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(ImportError::Write)?;
        }
        fs::write(&target, content).map_err(ImportError::Write)?;
    }

    let theme = if staging.path().join("theme.json").is_file() {
        Theme::from_dir(staging.path(), false)
    } else {
        let fallback_id: String = archive
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("community-skin")
            .to_ascii_lowercase()
            .chars()
            .map(|c| {
                if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        Theme::from_skin_toml_dir(staging.path(), &fallback_id, false)
    }
    .map_err(|error| ImportError::ThemeJson(error.to_string()))?;
    if ThemeLibrary::validate_user_id(theme.id()).is_err() {
        return Err(ImportError::Id(theme.id().to_owned()));
    }

    validate_import(&theme, active)?;
    let id = theme.id().to_owned();
    let name = theme.name().to_owned();
    install_dir(staging.path(), &themes_dir.join(&id), &nonce)?;
    staging.disarm();
    Ok(ImportedTheme {
        changed_ids: vec![id.clone()],
        id,
        name,
    })
}

fn validate_import(theme: &Theme, active: Option<&str>) -> Result<(), ImportError> {
    if active == Some(theme.id()) {
        return Err(ImportError::Active(theme.id().to_owned()));
    }
    let problems = theme.import_problems();
    if !problems.is_empty() {
        return Err(ImportError::ThemeJson(
            problems.into_iter().take(3).collect::<Vec<_>>().join("; "),
        ));
    }
    Ok(())
}

/// 换上新主题目录：已有同名用户主题时先挪到临时备份，换不上就挪回去。
fn install_dir(staging: &Path, dest: &Path, nonce: &str) -> Result<(), ImportError> {
    if !dest.exists() {
        return fs::rename(staging, dest).map_err(ImportError::Write);
    }
    let backup = dest.with_file_name(format!(".backup-{nonce}"));
    fs::rename(dest, &backup).map_err(ImportError::Write)?;
    if let Err(error) = fs::rename(staging, dest) {
        let _ = fs::rename(&backup, dest);
        return Err(ImportError::Write(error));
    }
    let _ = fs::remove_dir_all(&backup);
    Ok(())
}

/// 批量导入多主题合集 `.zip`（例如 `yima-themes-pack.zip`，内部包含多个 `<id>/theme.json` 或 `<id>/skin.toml` 子目录）。
fn import_multi_theme_pack(
    zip: &mut self::archive::Archive<'_>,
    entries: &[self::archive::ZipEntry],
    themes_dir: &Path,
    active: Option<&str>,
) -> Result<Option<ImportedTheme>, ImportError> {
    use std::collections::BTreeMap;
    let mut groups: BTreeMap<String, Vec<(&self::archive::ZipEntry, std::path::PathBuf)>> =
        BTreeMap::new();
    for entry in entries {
        let norm = entry.name.replace('\\', "/");
        let parts: Vec<&str> = norm.split('/').filter(|p| !p.is_empty()).collect();
        if parts.len() < 2 || parts.iter().any(|p| *p == ".." || *p == ".") {
            continue;
        }
        let id = parts[0].to_ascii_lowercase();
        if ThemeLibrary::validate_user_id(&id).is_err() {
            continue;
        }
        let rel: std::path::PathBuf = parts[1..].iter().collect();
        groups.entry(id).or_default().push((entry, rel));
    }
    let valid_groups: Vec<_> = groups
        .into_iter()
        .filter(|(_, files)| {
            files.iter().any(|(_, rel)| {
                rel == std::path::Path::new("theme.json")
                    || rel == std::path::Path::new("skin.toml")
            })
        })
        .collect();
    if valid_groups.is_empty() {
        return Ok(None);
    }
    fs::create_dir_all(themes_dir).map_err(ImportError::Write)?;
    let mut prepared = Vec::new();
    let mut remaining = MAX_UNCOMPRESSED_BYTES.saturating_mul(8);
    for (id, files) in valid_groups {
        let nonce = format!(
            "{}-{}",
            std::process::id(),
            STAGING_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let staging = Staging::new(themes_dir.join(format!(".pack-{nonce}")))?;
        for (entry, rel_path) in files {
            let content = extract_entry(zip, entry, remaining)?;
            remaining = remaining.saturating_sub(content.len());
            let target = staging.path().join(&rel_path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(ImportError::Write)?;
            }
            fs::write(&target, content).map_err(ImportError::Write)?;
        }
        let theme = if staging.path().join("theme.json").is_file() {
            Theme::from_dir(staging.path(), false)
        } else {
            Theme::from_skin_toml_dir(staging.path(), &id, false)
        }
        .map_err(|error| ImportError::ThemeJson(error.to_string()))?;
        if theme.id() != id {
            return Err(ImportError::Id(theme.id().to_owned()));
        }
        validate_import(&theme, active)?;
        prepared.push((id, staging, nonce));
    }
    let first_id = prepared[0].0.clone();
    let count = prepared.len();
    let mut changed_ids = Vec::with_capacity(count);
    for (id, staging, nonce) in prepared {
        install_dir(staging.path(), &themes_dir.join(&id), &nonce)?;
        staging.disarm();
        changed_ids.push(id);
    }
    Ok(Some(ImportedTheme {
        id: first_id,
        changed_ids,
        name: tr_args("appearance.theme_pack_name", &[("count", &count)]),
    }))
}
