//! Local, process-scoped Windows service lifecycle. Not part of the IME pipe protocol.
//! Objects use the creating user's default DACL and never inherit into children.

use std::io;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, FILETIME, GetLastError, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, GetProcessTimes, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE,
    SetEvent, WaitForSingleObject,
};
use windows::core::HSTRING;

#[derive(Clone, Copy)]
pub(crate) enum Signal {
    Tsf,
    Hook,
    Stop,
}

pub(crate) struct ServiceId {
    pid: u32,
    created: u64,
}

impl ServiceId {
    pub(crate) fn read(pid: u32, process: HANDLE) -> io::Result<Self> {
        let mut create = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe { GetProcessTimes(process, &mut create, &mut exit, &mut kernel, &mut user) }
            .map_err(io::Error::other)?;
        Ok(Self {
            pid,
            created: (u64::from(create.dwHighDateTime) << 32) | u64::from(create.dwLowDateTime),
        })
    }

    fn name(&self, signal: Signal) -> HSTRING {
        let kind = match signal {
            Signal::Tsf => "tsf-ready",
            Signal::Hook => "hook-ready",
            Signal::Stop => "stop",
        };
        HSTRING::from(format!(
            "Local\\YimaLifecycle.{}.{:016x}.{kind}",
            self.pid, self.created
        ))
    }

    #[allow(dead_code)] // server side
    pub(crate) fn create(&self, signal: Signal) -> io::Result<Event> {
        let handle = unsafe { CreateEventW(None, true, false, &self.name(signal)) }
            .map_err(io::Error::other)?;
        let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let event = Event(handle);
        if already_exists {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "lifecycle event already exists",
            ));
        }
        Ok(event)
    }

    #[allow(dead_code)] // launcher side
    pub(crate) fn open(&self, signal: Signal, modify: bool) -> io::Result<Event> {
        let access = if modify {
            EVENT_MODIFY_STATE
        } else {
            SYNCHRONIZATION_SYNCHRONIZE
        };
        let handle =
            unsafe { OpenEventW(access, false, &self.name(signal)) }.map_err(io::Error::other)?;
        Ok(Event(handle))
    }
}

pub(crate) struct Event(HANDLE);

unsafe impl Send for Event {}

impl Event {
    pub(crate) fn signaled(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }

    #[allow(dead_code)] // server stop waiter
    pub(crate) fn wait(&self) {
        unsafe {
            let _ = WaitForSingleObject(self.0, windows::Win32::System::Threading::INFINITE);
        }
    }

    pub(crate) fn signal(&self) -> io::Result<()> {
        unsafe { SetEvent(self.0) }.map_err(io::Error::other)?;
        Ok(())
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::GetCurrentProcess;

    #[test]
    fn endpoint_is_process_scoped_and_signals_are_distinct() {
        let id = ServiceId::read(std::process::id(), unsafe { GetCurrentProcess() }).unwrap();
        let newer = ServiceId {
            pid: id.pid,
            created: id.created ^ 1,
        };
        let ready = id.create(Signal::Tsf).unwrap();
        let stop = id.create(Signal::Stop).unwrap();
        assert!(id.create(Signal::Tsf).is_err());
        assert!(id.open(Signal::Hook, false).is_err());
        assert!(newer.open(Signal::Stop, true).is_err());
        assert!(!ready.signaled());
        id.open(Signal::Stop, true).unwrap().signal().unwrap();
        assert!(stop.signaled());
        assert!(!ready.signaled());
    }
}
