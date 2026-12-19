//! 下载并验签版本索引；磁盘缓存始终保留原始字节和签名。

use std::time::Duration;

use reqwest::{Client, StatusCode, header};

use super::{Index, signature};
use crate::UpdateError;

/// 发布流程将两个文件作为 GitHub Release 附件上传；若仓库尚未附带 `releases.json`，自动回退读取 GitHub Releases Atom 订阅源。
const INDEX_URL: &str = "https://github.com/Peng52050/yima/releases/latest/download/releases.json";
const RELEASES_ATOM_URL: &str = "https://github.com/Peng52050/yima/releases.atom";
pub(super) const MAX_INDEX_BYTES: usize = 2 * 1024 * 1024;
pub(super) const MAX_SIGNATURE_BYTES: usize = 1024;
const TIMEOUT: Duration = Duration::from_secs(20);

/// 请求只带产品版本，没有账号、设备标识或输入。
pub(crate) fn fetch_index(current_version: &str) -> Result<(Index, Vec<u8>), UpdateError> {
    let custom_url = std::env::var("YIMA_UPDATE_INDEX").ok();
    let url = custom_url.clone().unwrap_or_else(|| INDEX_URL.to_owned());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let client = Client::builder()
            .timeout(TIMEOUT)
            .user_agent(format!("yima/{current_version}"))
            .build()?;
        match fetch_from(&client, &url, signature::verify).await {
            Ok(res) => Ok(res),
            Err(UpdateError::UnexpectedStatus(StatusCode::NOT_FOUND)) if custom_url.is_none() => {
                fetch_github_releases_atom(&client, RELEASES_ATOM_URL).await
            }
            Err(err) => Err(err),
        }
    })
}

async fn fetch_github_releases_atom(
    client: &Client,
    url: &str,
) -> Result<(Index, Vec<u8>), UpdateError> {
    let bytes = download(client, url, Payload::Atom).await?;
    let xml = std::str::from_utf8(&bytes).map_err(|_| UpdateError::MalformedSignature)?;
    let releases = parse_releases_atom(xml, crate::Target::current());
    Ok((
        Index {
            schema_version: crate::SCHEMA_VERSION,
            releases,
        },
        Vec::new(),
    ))
}

fn parse_releases_atom(xml: &str, target: crate::Target) -> Vec<super::Release> {
    let mut releases = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<entry>") {
        rest = &rest[start + "<entry>".len()..];
        let Some(end) = rest.find("</entry>") else {
            break;
        };
        let entry = &rest[..end];
        rest = &rest[end + "</entry>".len()..];

        let raw_tag = extract_tag_from_link(entry)
            .or_else(|| extract_xml_tag(entry, "id").and_then(|id| id.rsplit('/').next()));
        let Some(tag) = raw_tag else {
            continue;
        };
        let version = tag
            .trim()
            .trim_start_matches(['v', 'V'])
            .to_owned();
        if crate::Version::parse(&version).is_none() {
            continue;
        }
        let lower = version.to_ascii_lowercase();
        let channel = if lower.contains("-alpha") {
            "alpha"
        } else if lower.contains("-beta") {
            "beta"
        } else if lower.contains("-rc") {
            "rc"
        } else {
            "stable"
        }
        .to_owned();
        let date = extract_xml_tag(entry, "updated")
            .map(|s| s.trim().chars().take(10).collect::<String>())
            .unwrap_or_default();
        let notes = extract_xml_tag(entry, "title")
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .into_iter()
            .collect();
        releases.push(super::Release {
            version,
            channel,
            date,
            notes,
            assets: vec![super::Asset {
                platform: target.platform.to_owned(),
                cpu: target.cpu.to_owned(),
            }],
        });
    }
    releases
}

fn extract_tag_from_link(entry: &str) -> Option<&str> {
    let marker = "/releases/tag/";
    let pos = entry.find(marker)?;
    let tail = &entry[pos + marker.len()..];
    let end = tail.find(['"', '\'', '<', '&', ' '])?;
    let tag = &tail[..end];
    (!tag.is_empty()).then_some(tag)
}

fn extract_xml_tag<'a>(entry: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = entry.find(&open)? + open.len();
    let end = entry[start..].find(&close)?;
    Some(&entry[start..start + end])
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
    Atom,
}

impl Payload {
    fn maximum(self) -> usize {
        match self {
            Self::Index | Self::Atom => MAX_INDEX_BYTES,
            Self::Signature => MAX_SIGNATURE_BYTES,
        }
    }

    fn accepts(self, value: &str) -> bool {
        let typ = value.split(';').next().unwrap_or("").trim();
        typ.eq_ignore_ascii_case("application/octet-stream")
            || typ.eq_ignore_ascii_case("text/plain")
            || matches!(self, Self::Index) && typ.eq_ignore_ascii_case("application/json")
            || matches!(self, Self::Atom)
                && (typ.eq_ignore_ascii_case("application/atom+xml")
                    || typ.eq_ignore_ascii_case("application/xml")
                    || typ.eq_ignore_ascii_case("text/xml"))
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
