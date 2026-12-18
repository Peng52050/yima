//! 反查池只显示索引数量；窗口重画不必反复扫目录。

use std::cell::RefCell;
use std::time::{Duration, Instant};

use super::Settings;

/// 外部增删最多隔一小段才会在下次重画时显现；本窗口导入立即清缓存。
const MAX_AGE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct ReversePool {
    last_count: RefCell<Option<(Instant, String, (usize, usize))>>,
}

impl ReversePool {
    fn count(&self, time: Instant, scope: &str, scan: impl FnOnce() -> (usize, usize)) -> (usize, usize) {
        if let Some((previous, cached_scope, counts)) = self.last_count.borrow().as_ref()
            && cached_scope == scope
            && time.saturating_duration_since(*previous) < MAX_AGE
        {
            return *counts;
        }
        let counts = scan();
        *self.last_count.borrow_mut() = Some((time, scope.to_owned(), counts));
        counts
    }

    pub(super) fn invalidate(&self) {
        *self.last_count.borrow_mut() = None;
    }
}

fn count_ymrev_in(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir)
        .ok()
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
}

impl Settings {
    pub fn reverse_counts(&self) -> (usize, usize) {
        let scope = self.config.shortcode_scope();
        let scope_owned = scope.clone();
        self.reverse_pool.count(Instant::now(), &scope, || {
            let Some(user) = crate::system::paths::user_dir() else {
                return (0, 0);
            };
            let global = count_ymrev_in(&user.join("schemes").join(yima_core::SYMBOLS_SHARED_DIR))
                + count_ymrev_in(&user.join("reverse"));
            let scheme = if yima_core::ShortcodeTable::valid_scope(&scope_owned) {
                count_ymrev_in(&user.join("schemes").join(&scope_owned).join("build"))
            } else {
                0
            };
            (global, scheme)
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
