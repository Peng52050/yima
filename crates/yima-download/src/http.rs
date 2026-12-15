//! 下载用的 HTTP 客户端：支持配置超时与代理（系统代理 / 禁用 / 指定代理地址），安卓（只开 `rustls`）走 ring 加内置根证书。

use yima_platform::{DownloadConfig, DownloadProxy};

use crate::DownloadError;

#[allow(dead_code)]
pub(crate) fn client() -> Result<reqwest::Client, DownloadError> {
    client_with(&DownloadConfig::default())
}

pub(crate) fn client_with(config: &DownloadConfig) -> Result<reqwest::Client, DownloadError> {
    build_client(config, false)
}

pub(crate) fn pinned_client_with(
    config: &DownloadConfig,
) -> Result<reqwest::Client, DownloadError> {
    build_client(config, true)
}

fn build_client(config: &DownloadConfig, pinned: bool) -> Result<reqwest::Client, DownloadError> {
    let mut b = builder()
        .connect_timeout(config.connect_timeout())
        .read_timeout(config.read_timeout())
        .user_agent(format!("yima/{}", env!("CARGO_PKG_VERSION")));
    if pinned {
        b = b.redirect(reqwest::redirect::Policy::none());
    }
    match config.proxy_mode() {
        DownloadProxy::System => {}
        DownloadProxy::None => {
            b = b.no_proxy();
        }
        DownloadProxy::Url(url) => {
            let proxy = reqwest::Proxy::all(url)
                .map_err(|error| DownloadError::CantStart(error.to_string()))?;
            b = b.proxy(proxy);
        }
    }
    b.build()
        .map_err(|error| DownloadError::CantStart(error.to_string()))
}

#[cfg(feature = "native-tls")]
fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
}

/// 不碰平台证书库（安卓上那要 Java 侧组件）。
#[cfg(all(feature = "rustls", not(feature = "native-tls")))]
fn builder() -> reqwest::ClientBuilder {
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map(|config| config.with_root_certificates(roots).with_no_client_auth());
    match config {
        Ok(tls) => reqwest::Client::builder().tls_backend_preconfigured(tls),
        Err(error) => {
            tracing::error!(%error, "rustls config failed");
            reqwest::Client::builder()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_client_for_proxy_modes_and_rejects_invalid_proxy() {
        let sys = DownloadConfig::default();
        assert!(client_with(&sys).is_ok());

        let none = DownloadConfig {
            proxy: "none".to_owned(),
            connect_timeout_sec: 5,
            read_timeout_sec: 10,
            ..DownloadConfig::default()
        };
        assert!(client_with(&none).is_ok());

        let custom = DownloadConfig {
            proxy: "http://127.0.0.1:7890".to_owned(),
            ..DownloadConfig::default()
        };
        assert!(client_with(&custom).is_ok());

        let bad = DownloadConfig {
            proxy: "http://[::1".to_owned(),
            ..DownloadConfig::default()
        };
        assert!(matches!(
            client_with(&bad),
            Err(DownloadError::CantStart(_))
        ));
    }
}
