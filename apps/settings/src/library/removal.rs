//! 移除仅针对当前预览的词库文件；备份保留原文件，不碰个人学习表。
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::Hasher;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use super::{Kind, entry};
use crate::i18n::{tr, tr_args};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    len: u64,
    modified: SystemTime,
    digest: u64,
    words: Option<usize>,
}

impl Snapshot {
    fn read(path: &Path, kind: Kind, stem: &str) -> io::Result<Self> {
        let metadata = path.symlink_metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::other("dictionary is not a regular file"));
        }
        let mut file = File::open(path)?;
        let mut digest = DefaultHasher::new();
        let mut buf = [0; 64 * 1024];
        loop {
            let size = file.read(&mut buf)?;
            if size == 0 {
                break;
            }
            digest.write(&buf[..size]);
        }
        let listed = entry(kind, stem.to_owned(), path);
        let current = path.symlink_metadata()?;
        if !current.is_file()
            || metadata.len() != current.len()
            || metadata.modified()? != current.modified()?
        {
            return Err(io::Error::other("dictionary changed while being read"));
        }
        Ok(Self {
            len: metadata.len(),
            modified: metadata.modified()?,
            digest: digest.finish(),
            words: (!listed.broken).then_some(listed.entries),
        })
    }
}

#[derive(Debug)]
pub struct Removal {
    pub path: PathBuf,
    pub backup_root: PathBuf,
    kind: Kind,
    stem: String,
    expected: Snapshot,
}

#[derive(Debug)]
pub struct Removed {
    pub original: PathBuf,
    pub backup: PathBuf,
    kind: Kind,
    stem: String,
    expected: Snapshot,
}

impl Removal {
    pub fn find(kind: Kind, stem: &str, downloaded: bool) -> Result<Self, String> {
        let mut matching = kind
            .user_dirs()
            .into_iter()
            .filter(|dir| !downloaded || Some(dir) != kind.user_dir().as_ref())
            .flat_map(|dir| kind.list(&dir))
            .filter(|(key, _)| key == stem);
        let (_, path) = matching
            .next()
            .ok_or_else(|| tr("library.gone").to_owned())?;
        if matching.next().is_some() {
            return Err(tr("library.remove_ambiguous").to_owned());
        }
        Self::inspect(path, kind, stem).map_err(|error| removal_error(&error))
    }

    fn inspect(path: PathBuf, kind: Kind, stem: &str) -> io::Result<Self> {
        let expected = Snapshot::read(&path, kind, stem)?;
        let backup_root = path.with_file_name("removed");
        Ok(Self {
            path,
            backup_root,
            kind,
            stem: stem.to_owned(),
            expected,
        })
    }

    pub fn words(&self) -> Option<usize> {
        self.expected.words
    }

    /// Same-volume rename into a newly reserved private directory. Never overwrite older backups.
    pub fn remove(self) -> Result<Removed, String> {
        let fail = |error: io::Error| removal_error(&error);
        if Snapshot::read(&self.path, self.kind, &self.stem).map_err(fail)? != self.expected {
            return Err(tr("library.remove_changed").to_owned());
        }
        let name = self.path.file_name().ok_or(tr("library.bad_name"))?;
        fs::create_dir_all(&self.backup_root).map_err(fail)?;
        if !self.backup_root.symlink_metadata().map_err(fail)?.is_dir() {
            return Err(tr("library.remove_changed").to_owned());
        }
        let dir = reserve(&self.backup_root).map_err(fail)?;
        let backup = dir.join(name);
        if let Err(error) = fs::rename(&self.path, &backup) {
            let _ = fs::remove_dir(&dir);
            return Err(fail(error));
        }
        // Preserve the receipt even if a concurrent writer or an I/O error prevents verification.
        let removed = Removed {
            original: self.path,
            backup,
            kind: self.kind,
            stem: self.stem,
            expected: self.expected,
        };
        Ok(removed)
    }
}

impl Removed {
    pub fn verified(&self) -> bool {
        Snapshot::read(&self.backup, self.kind, &self.stem)
            .is_ok_and(|snapshot| snapshot == self.expected)
    }

    pub fn words(&self) -> Option<usize> {
        self.expected.words
    }

    pub fn restore(&self) -> Result<(), String> {
        let fail = |error: io::Error| tr_args("library.restore_failed", &[("error", &error)]);
        if !self.verified() {
            return Err(tr("library.remove_changed").to_owned());
        }
        // A hard link atomically creates the destination only if it is still absent.
        // Filesystems without hard links fail closed and leave the original backup available.
        fs::hard_link(&self.backup, &self.original).map_err(fail)?;
        let verified = Snapshot::read(&self.original, self.kind, &self.stem)
            .is_ok_and(|snapshot| snapshot == self.expected);
        if !verified {
            return Err(tr("library.restore_unverified").to_owned());
        }
        // Keep the backup as a recovery path if cleanup fails.
        if fs::remove_file(&self.backup).is_ok()
            && let Some(dir) = self.backup.parent()
        {
            let _ = fs::remove_dir(dir);
        }
        Ok(())
    }
}

fn reserve(root: &Path) -> io::Result<PathBuf> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    loop {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = root.join(format!("{}-{seq}", std::process::id()));
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        match builder.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

fn removal_error(error: &io::Error) -> String {
    tr_args("library.remove_failed", &[("error", error)])
}

/// Count persisted record lines, not unique words; never touches or displays contents.
pub fn learned_record_count(path: &Path) -> io::Result<usize> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Ok(_) => return Err(io::Error::other("learned store is not a regular file")),
        Err(error) => return Err(error),
    }
    let yaml = path.extension().is_some_and(|ext| ext == "yaml");
    let mut in_body = !yaml;
    let mut count = 0;
    for line in BufReader::new(File::open(path)?).lines() {
        let line = line?;
        let line = line.trim().trim_start_matches('﻿');
        if !in_body {
            in_body = line == "...";
        } else if !line.starts_with('#') && line.contains('\t') {
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            Self(reserve(&std::env::temp_dir()).unwrap())
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn dictionary_removal_and_restore_verify_original_bytes_and_count() {
        let dir = Temp::new();
        let path = dir.0.join("sample.tsv");
        let learned = dir.0.join("user-words.tsv");
        let bytes = "# note retained\r\n你\tni\t42\r\n好\thao\t38\r\n";
        fs::write(&path, bytes).unwrap();
        fs::write(&learned, "保留\tbao liu\t20\n").unwrap();
        let preview = Removal::inspect(path.clone(), Kind::Dictionary, "sample").unwrap();
        assert_eq!(preview.words(), Some(2));
        let removed = preview.remove().unwrap();
        assert!(removed.verified());
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(&removed.backup).unwrap(), bytes);
        fs::write(&path, "新\txin\t80\n").unwrap();
        assert!(removed.restore().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "新\txin\t80\n");
        assert!(removed.backup.exists());
        fs::remove_file(&path).unwrap();
        removed.restore().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
        assert_eq!(
            Removal::inspect(path, Kind::Dictionary, "sample")
                .unwrap()
                .words(),
            Some(2)
        );
        assert_eq!(fs::read_to_string(learned).unwrap(), "保留\tbao liu\t20\n");
    }

    #[test]
    fn settings_messages_require_confirmation_and_restore() {
        use crate::message::Message;
        use crate::settings::Settings;
        use bamboo_slip::App;

        let dir = Temp::new();
        let path = dir.0.join("sample.tsv");
        let config = dir.0.join("config.toml");
        let bytes = "你\tni\t42\n";
        fs::write(&path, bytes).unwrap();
        fs::write(&config, "").unwrap();
        let mut settings = Settings::load(config);
        settings.update(Message::ConfirmDictRemoval);
        assert!(path.exists());
        settings.dictionary_removal =
            Some(Removal::inspect(path.clone(), Kind::Dictionary, "sample").unwrap());
        settings.update(Message::CancelDictRemoval);
        settings.update(Message::ConfirmDictRemoval);
        assert!(path.exists());
        settings.dictionary_removal =
            Some(Removal::inspect(path.clone(), Kind::Dictionary, "sample").unwrap());
        settings.update(Message::ConfirmDictRemoval);
        assert!(!path.exists());
        assert!(settings.removed_dictionary.as_ref().unwrap().verified());
        settings.update(Message::RestoreRemovedDictionary);
        assert_eq!(fs::read_to_string(path).unwrap(), bytes);
        assert!(settings.removed_dictionary.is_none());
    }

    #[test]
    fn dictionary_removal_rejects_stale_preview_and_counts_personal_stores_without_mutating() {
        let dir = Temp::new();
        let path = dir.0.join("sample.tsv");
        fs::write(&path, "频\tpin\t100\n").unwrap();
        let preview = Removal::inspect(path.clone(), Kind::Dictionary, "sample").unwrap();
        fs::write(&path, "新\txin\t100\n").unwrap();
        assert!(preview.remove().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "新\txin\t100\n");
        let legacy = dir.0.join("user_words.dict.yaml");
        let yaml = "---\nname: user_words\n...\n# Comment\n用户\tyong hu\t42\n";
        fs::write(&legacy, yaml).unwrap();
        assert_eq!(learned_record_count(&legacy).unwrap(), 1);
        assert_eq!(learned_record_count(&dir.0.join("absent.tsv")).unwrap(), 0);
        assert_eq!(fs::read_to_string(legacy).unwrap(), yaml);
    }
}
