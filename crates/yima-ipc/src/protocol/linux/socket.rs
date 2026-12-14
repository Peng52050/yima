use std::path::PathBuf;

pub fn socket_path() -> PathBuf {
    std::env::var_os("YIMA_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("XDG_RUNTIME_DIR")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(format!("/tmp/yima-{}", unsafe { libc::geteuid() }))
                })
                .join("yima.sock")
        })
}
