//! 同一会话下串行化便携版注册、启动及开机自启变更。

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::core::w;

static PANEL_BUSY: AtomicBool = AtomicBool::new(false);

pub(super) struct PanelJob;

impl PanelJob {
    pub(super) fn begin() -> Option<Self> {
        PANEL_BUSY
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }

    pub(super) fn busy() -> bool {
        PANEL_BUSY.load(Ordering::Acquire)
    }
}

impl Drop for PanelJob {
    fn drop(&mut self) {
        PANEL_BUSY.store(false, Ordering::Release);
    }
}

pub(super) struct InstallOperation(HANDLE);

impl InstallOperation {
    pub(super) fn try_begin() -> Option<Self> {
        let handle =
            unsafe { CreateMutexW(None, false, w!("Local\\YimaPortableOperation")) }.ok()?;
        let wait = unsafe { WaitForSingleObject(handle, 0) };
        if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
            Some(Self(handle))
        } else {
            let _ = unsafe { CloseHandle(handle) };
            None
        }
    }
}

impl Drop for InstallOperation {
    fn drop(&mut self) {
        let _ = unsafe { ReleaseMutex(self.0) };
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::PanelJob;

    #[test]
    fn only_one_background_panel_operation_at_a_time() {
        let running = PanelJob::begin().expect("first background operation");
        assert!(PanelJob::busy());
        assert!(PanelJob::begin().is_none());
        drop(running);
        assert!(!PanelJob::busy());
        assert!(PanelJob::begin().is_some());
    }
}
