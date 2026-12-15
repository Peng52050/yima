//! 学习数据、配置这类小文件的落盘方式：先写同目录的临时文件，落盘后再改名覆盖。
//!
//! 输入法进程随时可能被 launchd 杀掉或崩溃；直接 `File::create` 覆盖写，中途断掉就留下半个文件，
//! 用户攒的词频 / n-gram 整个报废。改名在同一文件系统上是原子的，所以任何时刻磁盘上要么是旧文件、要么是新文件。

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// 临时文件的后缀：与目标同目录（改名不能跨文件系统），带进程号与原子递增序号避免同进程多线程互相踩踏。
fn temporary_path(path: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.tmp-{}-{seq}", std::process::id()))
}

/// 原子地写 `path`：`write` 往缓冲写入端里写内容，写完 flush + fsync，再改名覆盖目标。
/// 中途任何一步失败都不碰目标文件，临时文件也清掉。
pub fn write_atomic(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    write_atomic_with(path, false, true, write)
}

/// 同 [`write_atomic`]，但文件只有本用户可读写（0600）：放密钥的 `.env` 用。
pub fn write_atomic_private(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    write_atomic_with(path, true, true, write)
}

/// 以私密权限写入，并在原子替换失败时保留旧文件。
pub fn write_atomic_private_strict(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    write_atomic_with(path, true, false, write)
}

/// 禁止原子替换失败后直接覆写，适用于需要保留上一版的数据。
pub fn write_atomic_strict(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    write_atomic_with(path, false, false, write)
}

fn write_atomic_with(
    path: &Path,
    private: bool,
    allow_overwrite: bool,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    let temporary = temporary_path(path);
    let result = (|| {
        // 用户数据分在 learning/、records/ 这类子文件夹里，不能假定它们已经建好
        if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        {
            let file = create(&temporary, private)?;
            let mut writer = BufWriter::new(file);
            write(&mut writer)?;
            writer.flush()?;
            writer.get_ref().sync_all()?;
        }
        if allow_overwrite {
            rename_with_fallback(&temporary, path)
        } else {
            fs::rename(&temporary, path)
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Windows 上云盘同步（OneDrive 等）或后台轮询可能短暂占用目标文件，
/// 先重试 `fs::rename`，仍失败则直接覆写目标文件并清理临时文件，避免设置修改静默丢失。
fn rename_with_fallback(temporary: &Path, path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        let mut last_err = None;
        for attempt in 0..6 {
            match fs::rename(temporary, path) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    let retryable = err.kind() == io::ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5 | 32 | 33));
                    if !retryable {
                        return Err(err);
                    }
                    last_err = Some(err);
                    std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1)));
                }
            }
        }
        // 兜底：直接覆盖写入目标文件，绕过被占用时的 rename 拒绝
        let bytes = fs::read(temporary)?;
        let mut target = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .map_err(|_| last_err.unwrap_or_else(|| io::Error::other("rename failed")))?;
        target.write_all(&bytes)?;
        target.sync_all()?;
        let _ = fs::remove_file(temporary);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(temporary, path)
    }
}

/// 建临时文件；`private` 时权限 0600（非 Unix 平台没有这个概念，照常建）。
fn create(path: &Path, private: bool) -> io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    options.open(path)
}

/// 把 `text` 原子地写进 `path`。
pub fn write_atomic_str(path: &Path, text: &str) -> io::Result<()> {
    write_atomic(path, |writer| writer.write_all(text.as_bytes()))
}

/// 读一个可能被写坏的文本文件：不存在返回 `None`；不是合法 UTF-8 的部分按替换字符读进来，让按行解析去跳过坏行，
/// 而不是整个文件读不了。其余 io 错误照常返回。
pub fn read_text_lossy(path: &Path) -> io::Result<Option<String>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个测试一个目录：测试并行跑，共用目录时一个测试的临时文件会被另一个测试的目录扫描撞见
    fn scratch(test: &str, name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yima-storage-{}-{test}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn atomic_write_replaces_the_file_and_leaves_no_temporary() {
        let path = scratch("atomic", "atomic.tsv");
        write_atomic_str(&path, "old\n").unwrap();
        write_atomic_str(&path, "new\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new\n");
        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .ends_with(&format!("tmp-{}", std::process::id()))
            })
            .collect();
        assert!(leftovers.is_empty(), "临时文件没清：{leftovers:?}");
    }

    #[test]
    fn failed_write_keeps_the_old_file() {
        let path = scratch("kept", "kept.tsv");
        write_atomic_str(&path, "old\n").unwrap();
        let result = write_atomic(&path, |writer| {
            writer.write_all(b"half")?;
            Err(io::Error::other("boom"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "old\n");
        assert!(!temporary_path(&path).exists());
    }

    #[cfg(unix)]
    #[test]
    fn private_write_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let path = scratch("private", "private.env");
        write_atomic_private(&path, |writer| writer.write_all(b"KEY=1\n")).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn lossy_read_tolerates_broken_utf8_and_missing_files() {
        let path = scratch("lossy", "broken.tsv");
        fs::write(&path, b"\xe5\xa5\xbd\t1\n\xe5\xa5\t2\n").unwrap();
        let text = read_text_lossy(&path).unwrap().unwrap();
        assert!(text.starts_with("好\t1\n"));
        assert!(text.contains('\u{FFFD}'));
        assert!(
            read_text_lossy(&scratch("lossy", "missing.tsv"))
                .unwrap()
                .is_none()
        );
    }
}
