//! 只在等待云连接测试结果时从 macOS 主线程轮询；结束或超时立即注销定时器。

use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_foundation::{NSObject, NSObjectProtocol, NSTimer};

const POLL_INTERVAL_SECS: f64 = 0.2;
const MAX_WAIT: Duration = Duration::from_secs(30);

pub struct CloudTestMonitor {
    timer: Option<Retained<NSTimer>>,

    since: Option<Instant>,

    mtm: MainThreadMarker,
}

impl CloudTestMonitor {
    pub fn new(mtm: MainThreadMarker) -> Self {
        Self {
            timer: None,
            since: None,
            mtm,
        }
    }

    pub fn start(&mut self) {
        self.since = Some(Instant::now());
        if self.timer.is_some() {
            return;
        }
        let target = CloudTestTicker::new(self.mtm);
        // SAFETY: CloudTestTicker 在主线程上实现了 NSTimer 需要的 tick: 选择子。
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                POLL_INTERVAL_SECS,
                &target,
                sel!(tick:),
                None,
                true,
            )
        };
        self.timer = Some(timer);
    }

    pub fn stop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.invalidate();
        }
        self.since = None;
    }

    pub fn expired(&self) -> bool {
        self.since.is_some_and(|since| since.elapsed() >= MAX_WAIT)
    }
}

impl Drop for CloudTestMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

define_class!(
    // SAFETY: NSObject 没有子类化要求；CloudTestTicker 无额外实例数据。
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct CloudTestTicker;

    impl CloudTestTicker {
        #[unsafe(method(tick:))]
        fn tick(&self, _timer: Option<&AnyObject>) {
            crate::host::with(|host| host.poll_cloud_test());
        }
    }

    unsafe impl NSObjectProtocol for CloudTestTicker {}
);

impl CloudTestTicker {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        // SAFETY: NSObject 的指定初始化方法。
        unsafe { msg_send![super(this), init] }
    }
}
