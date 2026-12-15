//! `cfg(windows)`：打开 Server 的命名管道，得到一条双工流交给 [`EngineClient`](super::EngineClient)。
//!
//! 管道名按用户与登录会话算（[`yima_ipc::pipe`]）；连上先认对面是不是我们的 Server，
//! 认不出来按连不上处理（#699）：抢先占了管道名的别的进程拿不到按键与光标前文。

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GetLastError, HANDLE};
use windows::Win32::System::Pipes::WaitNamedPipeW;
use windows::core::HSTRING;

use yima_ipc::pipe::{CLIENT_ACCESS, CLIENT_QOS, UserSid, pipe_name, server_is_trusted};

use crate::com::service::launch::server_exe;

/// 连好的命名管道。对端关闭时读到 EOF；`flush` 是空操作（管道上 `FlushFileBuffers` 会阻塞到对端读完）。
pub type PipeStream = File;

/// 实例全忙时单次 `WaitNamedPipeW` 等待上限与总等待预算。
/// 借鉴水杉 `v0.15.0` 的 1500ms 总容忍窗口：足以覆盖 Server 瞬时建实例 / 忙碌窗口，
/// 同时控制在 TSF 看门狗阈值之内；超时后仍由上层非阻塞 `disconnect()` + 退避重连兜底，不拖死宿主重绘。
const BUSY_WAIT_SLICE_MS: u32 = 250;
const TOTAL_BUSY_WAIT: Duration = Duration::from_millis(1500);
const MAX_BUSY_ATTEMPTS: u32 = 12;

/// 计算下一次 `WaitNamedPipeW` 等待毫秒数；保证返回值 >= 1（避免传入 0 触发 `NMPWAIT_USE_DEFAULT_WAIT`）。
fn next_busy_wait_ms(elapsed: Duration, attempts: u32) -> Option<u32> {
    if attempts >= MAX_BUSY_ATTEMPTS {
        return None;
    }
    let remaining = TOTAL_BUSY_WAIT.checked_sub(elapsed)?;
    let remaining_ms = u32::try_from(remaining.as_millis()).unwrap_or(u32::MAX);
    if remaining_ms == 0 {
        return None;
    }
    Some(remaining_ms.min(BUSY_WAIT_SLICE_MS))
}

/// 连本用户、本登录会话的 Server，并确认对面就是 DLL 同目录的 `YimaServer.exe`。
pub fn connect_default() -> io::Result<PipeStream> {
    let me = UserSid::current()?;
    let expected = server_exe()
        .ok_or_else(|| io::Error::other("cannot locate YimaServer.exe next to the DLL"))?;
    let stream = connect(&pipe_name(&me)?)?;
    if !server_is_trusted(HANDLE(stream.as_raw_handle()), &expected, &me) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the pipe server is not our YimaServer",
        ));
    }
    Ok(stream)
}

/// 打开管道。只要读 + 写数据的权限，模拟级别只给识别级（见 [`CLIENT_ACCESS`]、[`CLIENT_QOS`]）。
pub fn connect(name: &str) -> io::Result<PipeStream> {
    let started = Instant::now();
    let pipe_h = HSTRING::from(name);
    let mut attempts = 0;
    loop {
        match OpenOptions::new()
            .access_mode(CLIENT_ACCESS)
            .security_qos_flags(CLIENT_QOS)
            .share_mode(0)
            .open(name)
        {
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) => {
                let Some(wait_ms) = next_busy_wait_ms(started.elapsed(), attempts) else {
                    return Err(error);
                };
                attempts += 1;
                let waited = unsafe { WaitNamedPipeW(&pipe_h, wait_ms) };
                if !waited.as_bool() && unsafe { GetLastError() } == ERROR_FILE_NOT_FOUND {
                    // 管道实例已消失（Server 正在退出/重启）：立即返回错误交由上层非阻塞断开与退避重连。
                    return Err(io::Error::from_raw_os_error(ERROR_FILE_NOT_FOUND.0 as i32));
                }
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{
        BUSY_WAIT_SLICE_MS, MAX_BUSY_ATTEMPTS, TOTAL_BUSY_WAIT, connect, next_busy_wait_ms,
    };

    #[test]
    fn busy_wait_budget_totals_1500ms_and_never_passes_zero() {
        let mut elapsed = Duration::ZERO;
        let mut attempts = 0;
        while let Some(slice) = next_busy_wait_ms(elapsed, attempts) {
            assert!((1..=BUSY_WAIT_SLICE_MS).contains(&slice));
            elapsed += Duration::from_millis(u64::from(slice));
            attempts += 1;
        }
        assert_eq!(elapsed, TOTAL_BUSY_WAIT);
        assert_eq!(attempts, 6);

        assert_eq!(next_busy_wait_ms(Duration::from_millis(1400), 5), Some(100));
        assert_eq!(next_busy_wait_ms(TOTAL_BUSY_WAIT, 0), None);
        assert_eq!(
            next_busy_wait_ms(Duration::from_millis(10), MAX_BUSY_ATTEMPTS),
            None
        );
    }

    #[test]
    fn missing_pipe_fails_without_blocking() {
        let name = format!(r"\\.\pipe\yima-tsf-missing-test-{}", std::process::id());
        let started = Instant::now();
        let err = connect(&name).expect_err("missing pipe should fail immediately");
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "expected non-blocking failure, took {:?}",
            started.elapsed()
        );
        assert!(err.raw_os_error().is_some());
    }
}
