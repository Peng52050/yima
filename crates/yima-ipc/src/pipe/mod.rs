mod identity;
mod user_sid;

use std::io;

use windows::Win32::Storage::FileSystem::{
    FILE_GENERIC_READ, FILE_WRITE_DATA, SECURITY_IDENTIFICATION,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::GetCurrentProcessId;

pub use identity::{client_is_same_user, server_is_trusted};
pub use user_sid::UserSid;

pub const LEGACY_PIPE_NAME: &str = r"\\.\pipe\yima";

pub fn legacy_pipe_sddl(user: &UserSid) -> io::Result<String> {
    let user = user.to_sddl()?;
    Ok(format!(
        "O:{user}D:(A;;FRFW;;;{user})(A;;FRFW;;;AC)(A;;FRFW;;;S-1-15-2-2)S:(ML;;NW;;;LW)"
    ))
}

pub const CLIENT_ACCESS: u32 = FILE_GENERIC_READ.0 | FILE_WRITE_DATA.0;
pub const CLIENT_QOS: u32 = SECURITY_IDENTIFICATION.0;

pub fn pipe_name(user: &UserSid) -> io::Result<String> {
    let mut session = 0u32;
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }
        .map_err(io::Error::other)?;
    Ok(format!(r"\\.\pipe\yima-{}-{session}", user.to_sddl()?))
}

pub fn pipe_sddl(user: &UserSid) -> io::Result<String> {
    let user = user.to_sddl()?;
    Ok(format!(
        "O:{user}D:(A;;GA;;;{user})(A;;{CLIENT_ACCESS:#x};;;AC)(A;;{CLIENT_ACCESS:#x};;;S-1-15-2-2)S:(ML;;NW;;;LW)"
    ))
}

#[cfg(test)]
mod tests;
