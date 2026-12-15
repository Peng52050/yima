//! `[download]` 分节：词库与模型下载的镜像源、代理、断点续传与超时重试配置。

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// 缺省单分片最大重试次数。
pub const DEFAULT_DOWNLOAD_MAX_RETRIES: u32 = 3;

/// 缺省连接超时（秒）。
pub const DEFAULT_DOWNLOAD_CONNECT_TIMEOUT_SEC: u64 = 15;

/// 缺省两次数据读取之间的超时（秒）。
pub const DEFAULT_DOWNLOAD_READ_TIMEOUT_SEC: u64 = 30;

/// 缺省代理策略（跟随系统代理）。
pub const DEFAULT_DOWNLOAD_PROXY: &str = "system";

/// `[download]` 镜像源选择。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadMirror {
    /// 自动多源竞速 / 回退（ModelScope → Yima Gitee / GitHub → 兼容历史源）。
    #[default]
    Auto,
    /// ModelScope（魔搭社区）镜像。
    Modelscope,
    /// Gitee 镜像。
    Gitee,
    /// GitHub 官方源。
    Github,
    /// 自定义镜像地址（配合 `custom_mirror_url`）。
    Custom,
}

impl DownloadMirror {
    /// 全部取值，设置界面按这个顺序列出。
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Modelscope,
        Self::Gitee,
        Self::Github,
        Self::Custom,
    ];

    /// 配置文件里的写法。
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Modelscope => "modelscope",
            Self::Gitee => "gitee",
            Self::Github => "github",
            Self::Custom => "custom",
        }
    }

    /// 按配置文件里的写法找，不认识为 `None`。
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mirror| mirror.key() == key)
    }
}

/// 解析后的代理策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadProxy<'a> {
    /// 跟随系统代理。
    System,
    /// 禁用代理直连。
    None,
    /// 使用指定代理地址（如 `http://127.0.0.1:7890`）。
    Url(&'a str),
}

/// `[download]` 配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadConfig {
    /// 镜像源：`auto` / `modelscope` / `gitee` / `github` / `custom`。
    pub mirror: DownloadMirror,

    /// 自定义镜像基址（`mirror = "custom"` 时生效）。
    pub custom_mirror_url: String,

    /// 代理设置：`system` / `none` / `"<url>"`。
    pub proxy: String,

    /// 是否开启 HTTP Range 断点续传。
    pub resume_enabled: bool,

    /// 要求可选模型来自已签名版本索引；旧镜像尚未适配时可在测试环境保留兼容模式。
    pub require_signed_models: bool,

    /// 单分片下载失败重试次数。
    pub max_retries: u32,

    /// HTTP 连接超时（秒）。
    pub connect_timeout_sec: u64,

    /// HTTP 两次数据读取之间的超时（秒）。
    pub read_timeout_sec: u64,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            mirror: DownloadMirror::Auto,
            custom_mirror_url: String::new(),
            proxy: DEFAULT_DOWNLOAD_PROXY.to_owned(),
            resume_enabled: true,
            require_signed_models: false,
            max_retries: DEFAULT_DOWNLOAD_MAX_RETRIES,
            connect_timeout_sec: DEFAULT_DOWNLOAD_CONNECT_TIMEOUT_SEC,
            read_timeout_sec: DEFAULT_DOWNLOAD_READ_TIMEOUT_SEC,
        }
    }
}

impl DownloadConfig {
    /// 去除首尾空白与末尾 `/` 后的自定义镜像地址；为空返回 `None`。
    pub fn normalized_custom_mirror(&self) -> Option<&str> {
        let trimmed = self.custom_mirror_url.trim().trim_end_matches('/');
        (!trimmed.is_empty()).then_some(trimmed)
    }

    /// 规范化后的代理策略。
    pub fn proxy_mode(&self) -> DownloadProxy<'_> {
        let trimmed = self.proxy.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("system") {
            DownloadProxy::System
        } else if trimmed.eq_ignore_ascii_case("none") {
            DownloadProxy::None
        } else {
            DownloadProxy::Url(trimmed)
        }
    }

    /// 有效重试次数（上限夹紧到 10 次，防止配置极大值卡死）。
    pub fn effective_max_retries(&self) -> u32 {
        self.max_retries.min(10)
    }

    /// 有效连接超时（至少 1 秒）。
    pub fn connect_timeout(&self) -> Duration {
        Duration::from_secs(self.connect_timeout_sec.clamp(1, 300))
    }

    /// 有效读取超时（至少 1 秒）。
    pub fn read_timeout(&self) -> Duration {
        Duration::from_secs(self.read_timeout_sec.clamp(1, 3600))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_config_defaults_and_roundtrip() {
        let def = DownloadConfig::default();
        assert_eq!(def.mirror, DownloadMirror::Auto);
        assert!(def.custom_mirror_url.is_empty());
        assert_eq!(def.proxy_mode(), DownloadProxy::System);
        assert!(def.resume_enabled);
        assert_eq!(def.max_retries, 3);
        assert_eq!(def.connect_timeout_sec, 15);
        assert_eq!(def.read_timeout_sec, 30);

        let raw = r#"
mirror = "modelscope"
custom_mirror_url = "https://mirror.example.com/yima/"
proxy = "http://127.0.0.1:7890"
resume_enabled = false
max_retries = 5
connect_timeout_sec = 20
read_timeout_sec = 60
"#;
        let parsed: DownloadConfig = toml::from_str(raw).unwrap();
        assert_eq!(parsed.mirror, DownloadMirror::Modelscope);
        assert_eq!(
            parsed.normalized_custom_mirror(),
            Some("https://mirror.example.com/yima")
        );
        assert_eq!(
            parsed.proxy_mode(),
            DownloadProxy::Url("http://127.0.0.1:7890")
        );
        assert!(!parsed.resume_enabled);
        assert_eq!(parsed.effective_max_retries(), 5);
        assert_eq!(parsed.connect_timeout(), Duration::from_secs(20));
        assert_eq!(parsed.read_timeout(), Duration::from_secs(60));

        let serialized = toml::to_string(&parsed).unwrap();
        assert_eq!(
            toml::from_str::<DownloadConfig>(&serialized).unwrap(),
            parsed
        );
    }

    #[test]
    fn proxy_none_and_custom_mirror_normalization() {
        let cfg: DownloadConfig =
            toml::from_str("mirror = \"custom\"\nproxy = \"none\"\n").unwrap();
        assert_eq!(cfg.mirror, DownloadMirror::Custom);
        assert_eq!(cfg.proxy_mode(), DownloadProxy::None);
        assert_eq!(cfg.normalized_custom_mirror(), None);
    }
}
