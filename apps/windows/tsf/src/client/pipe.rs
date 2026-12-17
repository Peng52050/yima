//! `cfg(windows)`：打开 Server 的命名管道，得到一条双工流交给 [`EngineClient`](super::EngineClient)。
//!
//! 管道名按用户与登录会话算（[`yima_ipc::pipe`]）；连上先认对面是不是我们的 Server，
//! 认不出来按连不上处理（#699）：抢先占了管道名的别的进程拿不到按键与光标前文。

use std::cell::Cell;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_HANDLE_EOF, ERROR_IO_PENDING,
    ERROR_PIPE_BUSY, ERROR_PIPE_NOT_CONNECTED, GetLastError, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING,
    ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::WaitNamedPipeW;
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
use windows::core::HSTRING;

use yima_ipc::pipe::{CLIENT_ACCESS, CLIENT_QOS, UserSid, pipe_name, server_is_trusted};

use crate::com::service::launch::server_exe;

const DEFAULT_IO_TIMEOUT_MS: u32 = 120;

/// 基于 `FILE_FLAG_OVERLAPPED` 的命名管道：每次读写附带超时与 `CancelIoEx`，绝不在宿主 UI 线程无限挂死。
#[derive(Debug)]
pub struct PipeStream {
    handle: HANDLE,
    read_event: HANDLE,
    write_event: HANDLE,
    timeout_ms: Cell<u32>,
}

impl PipeStream {
    fn from_handle(handle: HANDLE) -> io::Result<Self> {
        let read_event = unsafe { CreateEventW(None, true, false, None) }.map_err(io::Error::from)?;
        let write_event = match unsafe { CreateEventW(None, true, false, None) } {
            Ok(ev) => ev,
            Err(err) => {
                let _ = unsafe { CloseHandle(read_event) };
                let _ = unsafe { CloseHandle(handle) };
                return Err(err.into());
            }
        };
        Ok(Self {
            handle,
            read_event,
            write_event,
            timeout_ms: Cell::new(DEFAULT_IO_TIMEOUT_MS),
        })
    }

    pub(crate) fn set_io_timeout_ms(&self, ms: u32) -> u32 {
        self.timeout_ms.replace(ms.max(1))
    }
}

impl Drop for PipeStream {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.read_event) };
        let _ = unsafe { CloseHandle(self.write_event) };
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

impl AsRawHandle for PipeStream {
    fn as_raw_handle(&self) -> RawHandle {
        self.handle.0
    }
}

fn wait_overlapped(handle: HANDLE, event: HANDLE, ov: &OVERLAPPED, timeout_ms: u32) -> io::Result<usize> {
    let wait = unsafe { WaitForSingleObject(event, timeout_ms) };
    if wait == WAIT_OBJECT_0 {
        let mut transferred = 0u32;
        unsafe { GetOverlappedResult(handle, ov, &mut transferred, false) }.map_err(io::Error::from)?;
        return Ok(transferred as usize);
    }
    let _ = unsafe { CancelIoEx(handle, Some(ov)) };
    let mut transferred = 0u32;
    let _ = unsafe { GetOverlappedResult(handle, ov, &mut transferred, true) };
    if wait == WAIT_TIMEOUT {
        Err(io::Error::new(io::ErrorKind::TimedOut, "named pipe I/O timed out"))
    } else {
        Err(io::Error::last_os_error())
    }
}

fn is_pipe_eof(err: &io::Error) -> bool {
    matches!(
        err.raw_os_error().map(|c| c as u32),
        Some(x) if x == ERROR_BROKEN_PIPE.0 || x == ERROR_PIPE_NOT_CONNECTED.0 || x == ERROR_HANDLE_EOF.0
    )
}

impl Read for PipeStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let len = buf.len().min(u32::MAX as usize);
        let _ = unsafe { ResetEvent(self.read_event) };
        let mut ov = OVERLAPPED {
            hEvent: self.read_event,
            ..Default::default()
        };
        match unsafe { ReadFile(self.handle, Some(&mut buf[..len]), None, Some(&mut ov)) } {
            Ok(()) => {
                let mut transferred = 0u32;
                unsafe { GetOverlappedResult(self.handle, &ov, &mut transferred, false) }
                    .map_err(io::Error::from)?;
                Ok(transferred as usize)
            }
            Err(_) => {
                let code = unsafe { GetLastError() };
                if code == ERROR_IO_PENDING {
                    match wait_overlapped(self.handle, self.read_event, &ov, self.timeout_ms.get()) {
                        Ok(n) => Ok(n),
                        Err(e) if is_pipe_eof(&e) => Ok(0),
                        Err(e) => Err(e),
                    }
                } else {
                    let err = io::Error::from_raw_os_error(code.0 as i32);
                    if is_pipe_eof(&err) { Ok(0) } else { Err(err) }
                }
            }
        }
    }
}

impl Write for PipeStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let len = buf.len().min(64 * 1024);
        let _ = unsafe { ResetEvent(self.write_event) };
        let mut ov = OVERLAPPED {
            hEvent: self.write_event,
            ..Default::default()
        };
        match unsafe { WriteFile(self.handle, Some(&buf[..len]), None, Some(&mut ov)) } {
            Ok(()) => {
                let mut transferred = 0u32;
                unsafe { GetOverlappedResult(self.handle, &ov, &mut transferred, false) }
                    .map_err(io::Error::from)?;
                Ok(transferred as usize)
            }
            Err(_) => {
                let code = unsafe { GetLastError() };
                if code == ERROR_IO_PENDING {
                    wait_overlapped(self.handle, self.write_event, &ov, self.timeout_ms.get())
                } else {
                    Err(io::Error::from_raw_os_error(code.0 as i32))
                }
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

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
        match unsafe {
            CreateFileW(
                &pipe_h,
                CLIENT_ACCESS,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(FILE_FLAG_OVERLAPPED.0 | CLIENT_QOS),
                None,
            )
        } {
            Ok(handle) => return PipeStream::from_handle(handle),
            Err(error) if error.code() == ERROR_PIPE_BUSY.into() => {
                let Some(wait_ms) = next_busy_wait_ms(started.elapsed(), attempts) else {
                    return Err(error.into());
                };
                attempts += 1;
                let waited = unsafe { WaitNamedPipeW(&pipe_h, wait_ms) };
                if !waited.as_bool() && unsafe { GetLastError() } == ERROR_FILE_NOT_FOUND {
                    // 管道实例已消失（Server 正在退出/重启）：立即返回错误交由上层非阻塞断开与退避重连。
                    return Err(io::Error::from_raw_os_error(ERROR_FILE_NOT_FOUND.0 as i32));
                }
            }
            Err(error) => return Err(error.into()),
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
