//! 启动时按 .ym、.qj、样例的顺序探测正式词库；只有词库加载失败才换下一份。

use std::path::{Path, PathBuf};

pub(super) fn load<T, E>(
    bundled: &Path,
    override_path: Option<PathBuf>,
    sample: PathBuf,
    mut attempt: impl FnMut(&Path, bool) -> Result<T, E>,
    mut retryable: impl FnMut(&Path, &E) -> bool,
) -> Result<(T, PathBuf), E> {
    let bundled_only = override_path.is_none();
    let candidates = match override_path {
        Some(path) => vec![path],
        None => ["dict.ym", "dict.qj"]
            .into_iter()
            .map(|name| bundled.join(name))
            .filter(|path| path.is_file())
            .collect(),
    };
    for path in candidates.into_iter().filter(|path| path != &sample) {
        match attempt(&path, bundled_only) {
            Ok(value) => return Ok((value, path)),
            Err(error) if retryable(&path, &error) => {}
            Err(error) => return Err(error),
        }
    }
    attempt(&sample, false).map(|value| (value, sample))
}

#[cfg(test)]
mod tests;
