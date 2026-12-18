//! 「高级」页的分层全盘备份（`.zip` + SHA-256）、本地快照（`user/backups/`）及旧版 `.toml` 导入兼容。

use yima_platform::import_settings;

use super::Settings;
use super::backup;
use crate::i18n::{tr, tr_args};
use crate::library::Library;
use crate::system::paths;

/// 消息挂在哪一行下面。
const SLOT: &str = "config-transfer";

/// 导入旧版 `.toml` 前现在的配置另存成这个名字（与配置同目录）。
const BEFORE_IMPORT: &str = "config.before-import.toml";

impl Settings {
    pub(super) fn refresh_backup_snapshots(&mut self) {
        self.backup_snapshots = paths::user_dir()
            .as_deref()
            .map(backup::list_snapshots)
            .unwrap_or_default();
        if self.backup_selected >= self.backup_snapshots.len() {
            self.backup_selected = 0;
        }
    }

    pub(super) fn export_config(&mut self) {
        let Some(user_root) = paths::user_dir() else {
            self.notice = Some((SLOT, tr("common.no_data_dir").to_owned()));
            return;
        };
        let default_name = format!("yima-backup-{}.zip", jiff::ZonedDateTime::now().date());
        let Some(target) = self
            .file_dialog()
            .set_title(tr("advanced.backup_export_title"))
            .set_file_name(&default_name)
            .add_filter(tr("advanced.backup_zip_filter"), &["zip"])
            .save_file()
        else {
            return;
        };
        let layers = backup::BackupLayers::from(self.backup_layers);
        let notice = match backup::write_backup_zip(&user_root, &target, layers) {
            Ok(count) => tr_args(
                "advanced.backup_export_ok",
                &[
                    ("count", &count),
                    ("path", &target.display().to_string()),
                ],
            ),
            Err(error) => error,
        };
        self.notice = Some((SLOT, notice));
    }

    pub(super) fn import_config(&mut self) {
        let Some(source) = self
            .file_dialog()
            .set_title(tr("advanced.backup_import_title"))
            .add_filter(tr("advanced.backup_zip_filter"), &["zip", "toml"])
            .add_filter(tr("import.all_files"), &["*"])
            .pick_file()
        else {
            return;
        };
        let is_zip = source
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
        if is_zip {
            let Some(user_root) = paths::user_dir() else {
                self.notice = Some((SLOT, tr("common.no_data_dir").to_owned()));
                return;
            };
            let result = backup::restore_backup_zip(&user_root, &self.path, &source);
            self.reload();
            self.library = Library::scan_for(&self.config);
            self.refresh_backup_snapshots();
            self.notice = Some((
                SLOT,
                match result {
                    Ok(count) => tr_args("advanced.backup_import_zip_ok", &[("count", &count)]),
                    Err(error) => error,
                },
            ));
            return;
        }

        let current = std::fs::read_to_string(&self.path).unwrap_or_default();
        let result = std::fs::read_to_string(&source)
            .map_err(|error| tr_args("transfer.cant_read", &[("error", &error)]))
            .and_then(|imported| import_settings(&current, &imported))
            .and_then(|merged| {
                let backup_file = self.path.with_file_name(BEFORE_IMPORT);
                if !current.is_empty() {
                    std::fs::write(&backup_file, &current)
                        .map_err(|error| tr_args("transfer.backup_failed", &[("error", &error)]))?;
                }
                std::fs::write(&self.path, merged)
                    .map_err(|error| tr_args("transfer.cant_write", &[("error", &error)]))?;
                Ok(tr_args("transfer.imported", &[("file", &BEFORE_IMPORT)]))
            });
        self.reload();
        self.notice = Some((SLOT, result.unwrap_or_else(|error| error)));
    }

    pub(super) fn create_backup_snapshot(&mut self) {
        let Some(user_root) = paths::user_dir() else {
            self.notice = Some((SLOT, tr("common.no_data_dir").to_owned()));
            return;
        };
        let layers = backup::BackupLayers::from(self.backup_layers);
        let result = backup::create_local_snapshot(&user_root, layers);
        self.refresh_backup_snapshots();
        self.backup_selected = 0;
        self.notice = Some((
            SLOT,
            match result {
                Ok((file, count)) => {
                    tr_args("advanced.backup_created", &[("file", &file), ("count", &count)])
                }
                Err(error) => error,
            },
        ));
    }

    pub(super) fn restore_selected_snapshot(&mut self) {
        let Some(user_root) = paths::user_dir() else {
            self.notice = Some((SLOT, tr("common.no_data_dir").to_owned()));
            return;
        };
        let Some(snap) = self.backup_snapshots.get(self.backup_selected).cloned() else {
            self.notice = Some((SLOT, tr("advanced.backup_snapshot_empty").to_owned()));
            return;
        };
        let result = backup::restore_backup_zip(&user_root, &self.path, &snap.path);
        self.reload();
        self.library = Library::scan_for(&self.config);
        self.refresh_backup_snapshots();
        self.notice = Some((
            SLOT,
            match result {
                Ok(count) => {
                    self.notify_server_reload();
                    tr_args("advanced.backup_restored", &[("count", &count)])
                }
                Err(error) => error,
            },
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::backup::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_user_root() -> std::path::PathBuf {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "yima-backup-test-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn tiered_backup_excludes_env_verifies_sha256_and_blocks_zip_slip() {
        let root = temp_user_root();
        let cfg = root.join("config.toml");
        std::fs::write(&cfg, "[general]\npage_size = 7\n").unwrap();
        std::fs::write(root.join(".env"), "WEBDAV_PASSWORD=supersecret\n").unwrap();
        std::fs::create_dir_all(root.join("learning")).unwrap();
        std::fs::write(root.join("learning/user_words.dict.yaml"), "逸码\tyi ma\t100\n").unwrap();

        let zip_path = root.join("out.zip");
        let count = write_backup_zip(&root, &zip_path, BackupLayers::default()).unwrap();
        assert_eq!(count, 2);

        // 确认绝不含 .env
        let archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        for name in archive.file_names() {
            assert!(!name.contains(".env"));
        }

        // 修改配置再一键还原 + 自动创建 before-restore 快照
        std::fs::write(&cfg, "[general]\npage_size = 5\n").unwrap();
        let restored = restore_backup_zip(&root, &cfg, &zip_path).unwrap();
        assert_eq!(restored, 2);
        assert!(std::fs::read_to_string(&cfg).unwrap().contains("page_size = 7"));
        assert!(!list_snapshots(&root).is_empty());

        // 构造含 Zip-Slip 穿越路径的恶意压缩包应拒绝
        let evil_zip = root.join("evil.zip");
        {
            let mut zw = zip::ZipWriter::new(std::fs::File::create(&evil_zip).unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("../escape.txt", opts).unwrap();
            zw.write_all(b"bad").unwrap();
            zw.start_file("manifest.json", opts).unwrap();
            zw.write_all(br#"{"version":1,"created_at":"0","layers":[],"files":{}}"#)
                .unwrap();
            zw.finish().unwrap();
        }
        assert!(restore_backup_zip(&root, &cfg, &evil_zip).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }
}
