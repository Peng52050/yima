//! 下载并验签版本索引；磁盘缓存始终保留原始字节和签名。

use std::time::Duration;

use reqwest::{Client, StatusCode, header};

use super::{Index, signature};
use crate::UpdateError;

/// 发布流程将两个文件作为 GitHub Release 附件上传，不是仓库页面。
const INDEX_URL: &str = "https://github.com/Peng52050/yima/releases/latest/download/releases.json";
pub(super) const MAX_INDEX_BYTES: usize = 2 * 1024 * 1024;
pub(super) const MAX_SIGNATURE_BYTES: usize = 1024;
const TIMEOUT: Duration = Duration::from_secs(20);

/// 请求只带产品版本，没有账号、设备标识或输入。
pub(crate) fn fetch_index(current_version: &str) -> Result<(Index, Vec<u8>), UpdateError> {
    let url = std::env::var("YIMA_UPDATE_INDEX").unwrap_or_else(|_| INDEX_URL.to_owned());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let client = Client::builder()
            .timeout(TIMEOUT)
            .user_agent(format!("yima/{current_version}"))
            .build()?;
        fetch_from(&client, &url, signature::verify).await
    })
}

async fn fetch_from(
    client: &Client,
    url: &str,
    verify: impl Fn(&[u8], &str) -> Result<(), UpdateError>,
) -> Result<(Index, Vec<u8>), UpdateError> {
    let index = download(client, url, Payload::Index).await?;
    let sig = download(client, &format!("{url}.sig"), Payload::Signature).await?;
    let normalized = std::str::from_utf8(&sig)
        .map_err(|_| UpdateError::MalformedSignature)?
        .trim();
    verify(&index, normalized)?;
    let parsed = Index::parse(&index)?;
    let mut signed = Vec::with_capacity(normalized.len() + 1 + index.len());
    signed.extend_from_slice(normalized.as_bytes());
    signed.push(b'\n');
    signed.extend_from_slice(&index);
    Ok((parsed, signed))
}

#[derive(Clone, Copy)]
enum Payload {
    Index,
    Signature,
}

impl Payload {
    fn maximum(self) -> usize {
        match self {
            Self::Index => MAX_INDEX_BYTES,
            Self::Signature => MAX_SIGNATURE_BYTES,
        }
    }

    fn accepts(self, value: &str) -> bool {
        let typ = value.split(';').next().unwrap_or("").trim();
        typ.eq_ignore_ascii_case("application/octet-stream")
            || typ.eq_ignore_ascii_case("text/plain")
            || matches!(self, Self::Index) && typ.eq_ignore_ascii_case("application/json")
    }
}

async fn download(client: &Client, url: &str, payload: Payload) -> Result<Vec<u8>, UpdateError> {
    let mut response = client.get(url).send().await?;
    if response.status() != StatusCode::OK {
        return Err(UpdateError::UnexpectedStatus(response.status()));
    }
    if !response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| payload.accepts(value))
    {
        return Err(UpdateError::UnexpectedContentType);
    }

    let limit = payload.maximum();
    if response
        .content_length()
        .is_some_and(|len| len > limit as u64)
    {
        return Err(UpdateError::TooLarge(limit));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > limit - bytes.len() {
            return Err(UpdateError::TooLarge(limit));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
