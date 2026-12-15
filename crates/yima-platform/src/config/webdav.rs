//! `[webdav]` 分节：WebDAV 云同步配置（地址、用户名、定时自动同步开关与间隔）。
//!
//! 密码 / 应用授权码绝不写入 `config.toml`，而是独立保存在用户目录 `.env`（`YIMA_WEBDAV_PASSWORD`）中，
//! 同步时也不会上传 `.env`，避免凭据泄露。

use std::path::Path;

use serde::{Deserialize, Serialize};

/// `.env` 中保存 WebDAV 密码 / 应用授权码的环境变量名。
pub const WEBDAV_PASSWORD_ENV: &str = "YIMA_WEBDAV_PASSWORD";

/// 缺省自动同步间隔（分钟）。
pub const DEFAULT_WEBDAV_INTERVAL_MINUTES: u32 = 30;

/// `[webdav]` 配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebDavConfig {
    /// 是否开启后台定时自动双向同步（缺省关）。
    pub auto_sync: bool,

    /// WebDAV 目标目录 URL（如 `https://dav.jianguoyun.com/dav/yima/`）。
    pub url: String,

    /// WebDAV 用户名 / 邮箱。
    pub username: String,

    /// 自动同步间隔（分钟，最小 5，缺省 30）。
    pub interval_minutes: u32,

    /// 单独授权同步用户造词。
    pub sync_user_words: bool,

    /// 单独授权同步词频记录。
    pub sync_frequency: bool,

    /// 单独授权同步按场景分类的 n-gram。
    pub sync_scenes: bool,
}

impl Default for WebDavConfig {
    fn default() -> Self {
        Self {
            auto_sync: false,
            url: String::new(),
            username: String::new(),
            interval_minutes: DEFAULT_WEBDAV_INTERVAL_MINUTES,
            sync_user_words: false,
            sync_frequency: false,
            sync_scenes: false,
        }
    }
}

impl WebDavConfig {
    /// 规范化后的有效同步间隔（分钟，至少 5 分钟）。
    pub fn effective_interval_minutes(&self) -> u32 {
        self.interval_minutes.max(5)
    }

    /// 基础连接参数是否已填写（不含密码校验）。
    pub fn is_configured(&self) -> bool {
        !self.url.trim().is_empty() && !self.username.trim().is_empty()
    }
}

/// 从 `user/.env` 或当前进程环境读取 WebDAV 密码（优先读 `.env` 文件最新值）。
pub fn load_webdav_password(user_dir: &Path) -> Option<String> {
    let env_path = user_dir.join(".env");
    if let Ok(text) = std::fs::read_to_string(&env_path) {
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=')
                && k.trim() == WEBDAV_PASSWORD_ENV
            {
                let raw_val = v.trim();
                let val = if raw_val.len() >= 2
                    && raw_val.starts_with('"')
                    && raw_val.ends_with('"')
                {
                    unescape_double_quoted(&raw_val[1..raw_val.len() - 1])
                } else if raw_val.len() >= 2 && raw_val.starts_with('\'') && raw_val.ends_with('\'')
                {
                    raw_val[1..raw_val.len() - 1].to_owned()
                } else {
                    raw_val.to_owned()
                };
                if !val.is_empty() {
                    return Some(val);
                }
            }
        }
    }
    std::env::var(WEBDAV_PASSWORD_ENV)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// 将 WebDAV 密码原子写入 `user/.env`（保留 `.env` 中其余键值对），空串表示清除。
pub fn save_webdav_password(user_dir: &Path, password: &str) -> std::io::Result<()> {
    let env_path = user_dir.join(".env");
    let existing = std::fs::read_to_string(&env_path).unwrap_or_default();
    let mut lines: Vec<String> = existing
        .lines()
        .filter(|raw| {
            let trimmed = raw.trim();
            !trimmed
                .split_once('=')
                .is_some_and(|(k, _)| k.trim() == WEBDAV_PASSWORD_ENV)
        })
        .map(str::to_owned)
        .collect();
    let trimmed = password.trim();
    if !trimmed.is_empty() {
        let escaped = trimmed.replace('\\', "\\\\").replace('"', "\\\"");
        lines.push(format!("{WEBDAV_PASSWORD_ENV}=\"{escaped}\""));
    }
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    yima_core::storage::write_atomic_private(&env_path, |w| {
        std::io::Write::write_all(w, out.as_bytes())
    })
}

fn unescape_double_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webdav_password_roundtrip_preserves_quotes_and_backslashes() {
        let dir = std::env::temp_dir().join(format!("yima-webdav-pw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let secret = r#"p@ss"w\rd\"end\"#;
        save_webdav_password(&dir, secret).unwrap();
        assert_eq!(load_webdav_password(&dir).as_deref(), Some(secret));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
