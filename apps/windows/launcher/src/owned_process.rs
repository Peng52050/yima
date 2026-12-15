//! 控制中心只查看或停止同一便携目录中的服务；路径核对与停止使用同一个进程句柄。

use crate::lifecycle_events::{ServiceId, Signal};
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Security::{
    GetLengthSid, GetTokenInformation, IsValidSid, TOKEN_QUERY, TOKEN_USER, TokenSessionId,
    TokenUser,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
    WaitForSingleObject,
};
use windows::core::PWSTR;

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn process_path(process: HANDLE, buffer: &mut [u16]) -> Option<PathBuf> {
    let mut len = buffer.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    Some(PathBuf::from(OsString::from_wide(&buffer[..len as usize])))
}

fn matches(path: &Path, expected: &Path) -> bool {
    std::fs::canonicalize(path).is_ok_and(|actual| {
        actual
            .as_os_str()
            .eq_ignore_ascii_case(expected.as_os_str())
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Missing,
    Pending,
    Tsf,
    Hook,
}

fn state(id: &ServiceId) -> Status {
    let triggered = |signal| id.open(signal, false).is_ok_and(|event| event.signaled());
    if triggered(Signal::Stop) {
        Status::Pending
    } else if triggered(Signal::Hook) {
        Status::Hook
    } else if triggered(Signal::Tsf) {
        Status::Tsf
    } else {
        Status::Pending
    }
}

#[derive(PartialEq, Eq)]
struct ProcessOwner {
    sid: Vec<u8>,
    session: u32,
}

fn owner(process: HANDLE) -> io::Result<ProcessOwner> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.map_err(io::Error::other)?;
    let token = Handle(token);
    let mut len = 0u32;
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut len) };
    let mut storage = vec![0u64; (len as usize).div_ceil(8)];
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(storage.as_mut_ptr().cast()),
            len,
            &mut len,
        )
    }
    .map_err(io::Error::other)?;
    if (len as usize) < std::mem::size_of::<TOKEN_USER>() {
        return Err(io::Error::other("invalid process token user"));
    }
    let user = unsafe { &*storage.as_ptr().cast::<TOKEN_USER>() };
    if user.User.Sid.is_invalid() || !unsafe { IsValidSid(user.User.Sid) }.as_bool() {
        return Err(io::Error::other("invalid process SID"));
    }
    let sid = unsafe {
        std::slice::from_raw_parts(
            user.User.Sid.0.cast::<u8>(),
            GetLengthSid(user.User.Sid) as usize,
        )
    }
    .to_vec();
    let mut session = 0u32;
    unsafe {
        GetTokenInformation(
            token.0,
            TokenSessionId,
            Some((&mut session as *mut u32).cast()),
            std::mem::size_of::<u32>() as u32,
            &mut len,
        )
    }
    .map_err(io::Error::other)?;
    Ok(ProcessOwner { sid, session })
}

fn owned(expected: &Path) -> io::Result<Vec<(Handle, ServiceId)>> {
    let expected = std::fs::canonicalize(expected)?;
    let filename = expected
        .file_name()
        .ok_or_else(|| io::Error::other("missing executable name"))?;
    let snapshot = Handle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }?);
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let local_owner = owner(unsafe { GetCurrentProcess() })?;
    let mut buffer = vec![0; 32768];
    let mut next = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    let mut found = Vec::new();
    while next.is_ok() {
        let end = entry
            .szExeFile
            .iter()
            .position(|&ch| ch == 0)
            .unwrap_or(entry.szExeFile.len());
        let image = OsString::from_wide(&entry.szExeFile[..end]);
        if image.eq_ignore_ascii_case(filename) {
            match unsafe { OpenProcess(rights, false, entry.th32ProcessID) } {
                Ok(process) => {
                    let process = Handle(process);
                    if !exited(process.0) && owner(process.0)? == local_owner {
                        if let Some(path) = process_path(process.0, &mut buffer) {
                            if matches(&path, &expected) {
                                let id = ServiceId::read(entry.th32ProcessID, process.0)?;
                                found.push((process, id));
                            }
                        } else if !exited(process.0) {
                            return Err(io::Error::other("无法核对后台服务的可执行文件路径。"));
                        }
                    }
                }
                Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => {}
                Err(error) => return Err(io::Error::other(error)),
            }
        }
        next = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    match next {
        Err(error) if error.code() == ERROR_NO_MORE_FILES.to_hresult() => Ok(found),
        Err(error) => Err(io::Error::other(error)),
        Ok(()) => Ok(found),
    }
}

fn exited(process: HANDLE) -> bool {
    unsafe { WaitForSingleObject(process, 0) == WAIT_OBJECT_0 }
}

pub(super) fn status(expected: &Path) -> Status {
    owned(expected).map_or(Status::Pending, |processes| {
        let mut pending = false;
        for (process, id) in processes {
            let status = state(&id);
            if exited(process.0) {
                continue;
            }
            match status {
                Status::Pending => pending = true,
                ready => return ready,
            }
        }
        if pending {
            Status::Pending
        } else {
            Status::Missing
        }
    })
}

pub(super) fn await_ready(child: &mut Child, required: Status) -> io::Result<()> {
    let handle = HANDLE(child.as_raw_handle());
    let id = ServiceId::read(child.id(), handle)?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let ready = state(&id) == required;
        if let Some(exit) = child.try_wait()? {
            return Err(io::Error::other(format!(
                "后台服务未就绪便退出（{exit}）；请检查是否已有另一份逸码在运行。"
            )));
        }
        if ready {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "后台服务启动超时，未确认就绪。",
            ));
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

pub(super) fn stop(expected: &Path) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(6);
    for (process, id) in owned(expected)? {
        if exited(process.0) {
            continue;
        }
        // Use only the cooperative endpoint of the exact image and retained process handle.
        // Older releases lack this endpoint and must be closed from their own control center.
        match id.open(Signal::Stop, true).and_then(|event| event.signal()) {
            Err(_) if exited(process.0) => continue,
            Err(error) => {
                return Err(io::Error::other(format!(
                    "无法请求本目录的后台服务安全退出；若它是旧版，请先用旧版控制中心退出。{error}"
                )));
            }
            Ok(()) => {}
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if unsafe { WaitForSingleObject(process.0, remaining.as_millis() as u32) } != WAIT_OBJECT_0
        {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "后台服务未在时限内安全退出；未强制终止。",
            ));
        }
    }
    Ok(())
}
