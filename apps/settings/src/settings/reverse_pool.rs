//! 反查池只显示索引数量；窗口重画不必反复扫目录。

use std::cell::Cell;
use std::time::{Duration, Instant};

use super::Settings;

/// 外部增删最多隔一小段才会在下次重画时显现；本窗口导入立即清缓存。
const MAX_AGE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct ReversePool {
    last_count: Cell<Option<(Instant, usize)>>,
}

impl ReversePool {
    fn count(&self, time: Instant, scan: impl FnOnce() -> usize) -> usize {
        if let Some((previous, count)) = self.last_count.get()
            && time.saturating_duration_since(previous) < MAX_AGE
        {
            return count;
        }
        let count = scan();
        self.last_count.set(Some((time, count)));
        count
    }

    pub(super) fn invalidate(&self) {
        self.last_count.set(None);
    }
}

impl Settings {
    pub fn reverse_count(&self) -> usize {
        self.reverse_pool.count(Instant::now(), || {
            crate::system::paths::user_dir()
                .and_then(|dir| std::fs::read_dir(dir.join("reverse")).ok())
                .map(|entries| {
                    entries
                        .flatten()
                        .filter(|entry| {
                            entry
                                .path()
                                .extension()
                                .is_some_and(|ext| ext.eq_ignore_ascii_case("ymrev"))
                        })
                        .count()
                })
                .unwrap_or(0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_paint_only_scans_once_until_import_or_expiry() {
        let pool = ReversePool::default();
        let now = Instant::now();
        let scans = Cell::new(0);
        let scan = || {
            scans.set(scans.get() + 1);
            scans.get()
        };
        for _ in 0..100 {
            assert_eq!(pool.count(now, scan), 1);
        }
        assert_eq!(pool.count(now + MAX_AGE, scan), 2);
        pool.invalidate();
        assert_eq!(pool.count(now + MAX_AGE, scan), 3);
    }
}
