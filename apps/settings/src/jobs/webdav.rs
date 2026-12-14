//! 高级页的 WebDAV 云同步后台任务：在独立线程执行测试/上传/拉取/双向同步，完成后叫醒窗口并刷新配置。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use bamboo_slip::Waker;
use yima_download::webdav::{WebDavAction, WebDavCredentials};

type Outcome = (WebDavAction, Result<String, String>);

#[derive(Default)]
pub struct WebDavJob {
    result: Arc<Mutex<Option<Outcome>>>,
    running: bool,
}

impl WebDavJob {
    pub fn running(&self) -> bool {
        self.running
    }

    pub fn start(
        &mut self,
        action: WebDavAction,
        creds: WebDavCredentials,
        user_dir: PathBuf,
        waker: Option<Waker>,
    ) -> Result<(), String> {
        if self.running {
            return Err("WebDAV 同步任务正在进行中，请稍候…".to_owned());
        }
        self.running = true;
        let result = Arc::clone(&self.result);
        std::thread::spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                yima_download::webdav::run(action, &creds, &user_dir)
            }))
            .unwrap_or_else(|_| Err("WebDAV 同步线程发生内部异常".to_owned()));
            if let Ok(mut slot) = result.lock() {
                *slot = Some((action, outcome));
            }
            if let Some(waker) = waker {
                waker.wake();
            }
        });
        Ok(())
    }

    /// 任务完成时返回 `(是否需要重读本地配置, 提示文案)`。
    pub fn finish(&mut self) -> Option<(bool, String)> {
        let (action, outcome) = self.result.lock().ok()?.take()?;
        self.running = false;
        let reload = matches!(action, WebDavAction::Pull | WebDavAction::Sync) && outcome.is_ok();
        let text = match outcome {
            Ok(msg) => msg,
            Err(err) => err,
        };
        Some((reload, text))
    }
}
