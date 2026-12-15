//! 对实际安装目标加系统文件锁。锁句柄随进程退出释放，不删除锁文件，避免 Unix 上出现两份锁。

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

use crate::DownloadError;

fn lock_path(target: &Path) -> Result<PathBuf, DownloadError> {
    let filename = target
        .file_name()
        .and_then(|part| part.to_str())
        .ok_or_else(|| {
            DownloadError::CantStart("installation target is missing a file name".into())
        })?;
    Ok(target.with_file_name(format!(".install-{}.lock", filename.to_ascii_lowercase())))
}

pub(crate) fn acquire(target: &Path) -> Result<File, DownloadError> {
    let path = lock_path(target)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| DownloadError::CantCreateDir(error.to_string()))?;
    }
    if path.is_symlink() {
        return Err(DownloadError::CantStart(
            "installation lock must not be a symlink".into(),
        ));
    }
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|error| DownloadError::CantStart(error.to_string()))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(TryLockError::WouldBlock) => Err(DownloadError::CantStart(
            "another operation already has this installation open".into(),
        )),
        Err(TryLockError::Error(error)) => Err(DownloadError::CantStart(error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_target_serializes_and_drop_releases_lock() {
        let path = std::env::temp_dir().join(format!("yima-install-lock-{}", std::process::id()));
        let target = path.join("model");
        let first = acquire(&target).unwrap();
        assert!(matches!(acquire(&target), Err(DownloadError::CantStart(_))));
        let other = acquire(&path.join("different-model")).unwrap();
        drop(first);
        assert!(acquire(&target).is_ok());
        drop(other);
        std::fs::remove_dir_all(path).unwrap();
    }
}
