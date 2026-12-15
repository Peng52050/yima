//! 管道名及其 ACL 必须绑定当前 Windows 用户。

use super::{CLIENT_ACCESS, LEGACY_PIPE_NAME, UserSid, legacy_pipe_sddl, pipe_name, pipe_sddl};

#[test]
fn current_pipe_name_includes_user_sid_and_numeric_session() {
    let user = UserSid::current().unwrap();
    let sid = user.to_sddl().unwrap();
    let prefix = format!(r"\\.\pipe\yima-{sid}-");
    let name = pipe_name(&user).unwrap();
    assert_ne!(name, LEGACY_PIPE_NAME);
    assert!(name.strip_prefix(&prefix).unwrap().parse::<u32>().is_ok());
}

#[test]
fn app_container_access_is_narrower_than_the_current_users_access() {
    let user = UserSid::current().unwrap();
    let sid = user.to_sddl().unwrap();
    let sddl = pipe_sddl(&user).unwrap();
    assert!(sddl.starts_with(&format!("O:{sid}D:(A;;GA;;;{sid})")));
    for principal in ["AC", "S-1-15-2-2"] {
        assert!(sddl.contains(&format!("(A;;{CLIENT_ACCESS:#x};;;{principal})")));
        assert!(!sddl.contains(&format!("(A;;GA;;;{principal})")));
    }
    assert_ne!(sddl, legacy_pipe_sddl(&user).unwrap());
}
