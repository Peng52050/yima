//! 下载，跑在下载线程里：清单 → 逐块流式写入 `.part` 临时文件并增量校验 → 拼成 `archive.download` 并核对整包 → 交给 [`Install`] 装。
//! 取小文件的 [`fetch_small`] / [`fetch_small_with`] 也给取仓库清单用。

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use yima_platform::DownloadConfig;

use crate::http::{client_with, pinned_client_with};
use crate::manifest::{Manifest, Part};
use crate::release_auth::{self, ModelRelease, Proof};
use crate::shared::Shared;
use crate::{DownloadError, Stage, Target, path::is_safe_name};

/// 进度最多这么久报一次，免得每个数据块都重画界面。
const REPORT_EVERY: Duration = Duration::from_millis(100);

/// 流式读写与增量 SHA-256 缓冲区大小（64 KB），保证峰值内存增量远小于 5 MB。
const IO_BUF_BYTES: usize = 64 * 1024;

/// 清单与 `index.json` 最多这么大；词库清单一条几百字节，留得下几百本。
const MAX_SMALL_BYTES: usize = 512 * 1024;

/// 单个分块最多这么大：模型仓库 `pack.sh` 按 95 MB 切块（Gitee 附件上限 100 MB），留足余量。
const MAX_PART_BYTES: u64 = 256 * 1024 * 1024;

/// 整包最多这么大：知意高精等模型包已超过 200 MB，留足后续增长空间。
const MAX_ARCHIVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[allow(dead_code)]
pub(crate) fn run(target: &Target, downloads: &Path, shared: &Shared) -> Result<(), DownloadError> {
    run_with(target, downloads, shared, &DownloadConfig::default())
}

pub(crate) fn run_with(
    target: &Target,
    downloads: &Path,
    shared: &Shared,
    config: &DownloadConfig,
) -> Result<(), DownloadError> {
    // 拼路径之前就把清单里的落点校验掉
    target.install.check()?;
    let destination = target.install.target(downloads);
    let _lock = crate::install_lock::acquire(&destination)?;
    if !is_safe_name(&target.tag) {
        return Err(DownloadError::WrongManifest);
    }
    let proof = if matches!(&target.install, crate::Install::Archive { .. }) {
        crate::install::recover_previous(&destination)?;
        release_auth::installed(&destination)?
    } else {
        None
    };
    let enforce = matches!(&target.install, crate::Install::Archive { .. })
        && (config.require_signed_models || proof.is_some());
    let auth = if enforce {
        let crate::Item::Model(model_id) = &target.item else {
            return Err(DownloadError::WrongManifest);
        };
        if !is_safe_name(model_id) || destination != downloads.join("models").join(model_id) {
            return Err(DownloadError::WrongManifest);
        }
        Some((model_id.as_str(), proof.as_ref()))
    } else {
        None
    };
    let runtime = runtime()?;
    let work = target.work_dir(downloads);
    // 保留已校验的持久化分片与未完 `.part` 文件，支持断点续传（仅在安装成功后清理 work 目录）
    std::fs::create_dir_all(&work)
        .map_err(|error| DownloadError::CantCreateDir(error.to_string()))?;
    let result = runtime.block_on(download(target, &work, shared, config, auth));
    let result = result.and_then(|(archive, proof)| {
        if shared.cancelled() {
            return Err(DownloadError::Cancelled);
        }
        shared.set(Stage::Installing);
        target
            .install
            .run_under_lock(&archive, &work, downloads, &target.tag, proof.as_ref())
    });
    if result.is_ok() {
        let _ = std::fs::remove_dir_all(&work);
    }
    result
}

/// 几个地址同时取一个小文件，先取到且 `parse` 通过的用，全都失败时报最后一个错；同步的，取清单的线程用。
pub fn fetch_small<T>(
    urls: Vec<String>,
    parse: impl Fn(&[u8]) -> Result<T, DownloadError>,
) -> Result<T, DownloadError> {
    fetch_small_with(urls, &DownloadConfig::default(), parse)
}

/// 带 `[download]` 配置取小文件（代理与超时跟配置走）。
pub fn fetch_small_with<T>(
    urls: Vec<String>,
    config: &DownloadConfig,
    parse: impl Fn(&[u8]) -> Result<T, DownloadError>,
) -> Result<T, DownloadError> {
    let client = client_with(config)?;
    runtime()?
        .block_on(first_ok(&client, urls, parse))
        .map(|(value, _)| value)
}

fn runtime() -> Result<tokio::runtime::Runtime, DownloadError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| DownloadError::CantStart(error.to_string()))
}

/// 从一个来源取签名、元数据和清单；任何一步失败时可以改选另一个来源，但不能混用。
async fn signed_manifest(
    client: &reqwest::Client,
    hosts: &[String],
    model_id: &str,
    tag: &str,
    installed: Option<&ModelRelease>,
) -> Result<(Manifest, String, Proof), DownloadError> {
    let mut last = DownloadError::Unreachable;
    for host in hosts {
        let result = async {
            let root = format!("{host}/{tag}");
            let payload = get_small(client, &format!("{root}/release-auth.json")).await?;
            let signature = get_small(client, &format!("{root}/release-auth.sig")).await?;
            let proof = Proof::parse(&payload, &signature)?;
            let metadata = proof.verify()?;
            metadata.check(model_id, tag, installed)?;
            let raw = get_small(client, &format!("{root}/manifest.json")).await?;
            let manifest = check_manifest(&raw, tag)?;
            if !metadata.binds(&raw, &manifest.archive.sha256) {
                return Err(DownloadError::BadManifest(
                    "manifest or archive does not match its signed release".into(),
                ));
            }
            Ok((manifest, host.clone(), proof))
        }
        .await;
        match result {
            Ok(value) => return Ok(value),
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// 下载全部分块拼成一个文件，携带已验证的 Release 证明。
async fn download(
    target: &Target,
    work: &Path,
    shared: &Shared,
    config: &DownloadConfig,
    trust: Option<(&str, Option<&ModelRelease>)>,
) -> Result<(PathBuf, Option<Proof>), DownloadError> {
    let client = if trust.is_some() {
        pinned_client_with(config)?
    } else {
        client_with(config)?
    };
    let mut hosts = target.repo.release_hosts_for(config);
    let (manifest, order, proof) = if let Some((model_id, installed)) = trust {
        let (manifest, selected_host, proof) = cancellable(
            shared,
            signed_manifest(&client, &hosts, model_id, &target.tag, installed),
        )
        .await?;
        (manifest, vec![selected_host], Some(proof))
    } else {
        let urls = hosts
            .iter()
            .map(|host| format!("{host}/{}/manifest.json", target.tag))
            .collect();
        let (manifest, first) = cancellable(
            shared,
            first_ok(&client, urls, |bytes| check_manifest(bytes, &target.tag)),
        )
        .await?;
        hosts.rotate_left(first);
        (manifest, hosts, None)
    };
    // 已签任务还按通过验证的来源分隔断点：切源后不能继续旧来源的分片。
    let work = if proof.is_some() {
        work.join("signed")
            .join(hex(&Sha256::digest(order[0].as_bytes())))
            .join(&manifest.archive.sha256)
    } else {
        work.join(&manifest.archive.sha256)
    };
    std::fs::create_dir_all(&work)
        .map_err(|error| DownloadError::CantCreateDir(error.to_string()))?;
    let archive_path = work.join("archive.download");
    let mut cached_parts = Vec::with_capacity(manifest.parts.len());
    let mut buf = vec![0u8; IO_BUF_BYTES];
    // 清单校验过：分块加起来就等于整包，直接用它，不再自己求和（那一步在 u64 上会溢出）
    let total = manifest.archive.bytes;
    let mut done = 0;
    shared.set(Stage::Downloading { done, total });
    let max_attempts = config.effective_max_retries().saturating_add(1);
    for part in &manifest.parts {
        if shared.cancelled() {
            return Err(DownloadError::Cancelled);
        }
        let cached_part = work.join(format!("part-{}", part.name));
        let partial_part = work.join(format!("part-{}.part", part.name));
        if !has_valid_part(&cached_part, part.bytes, &part.sha256, &mut buf) {
            let _ = std::fs::remove_file(&cached_part);
            prepare_partial(
                &partial_part,
                &cached_part,
                part,
                config.resume_enabled,
                &mut buf,
            )?;
            if !has_valid_part(&cached_part, part.bytes, &part.sha256, &mut buf) {
                let mut last_error = DownloadError::Unreachable;
                'hosts: for host in &order {
                    let url = format!("{host}/{}/{}", target.tag, part.name);
                    for attempt in 0..max_attempts {
                        if shared.cancelled() {
                            return Err(DownloadError::Cancelled);
                        }
                        match fetch_part_to_disk(
                            &client,
                            &url,
                            &partial_part,
                            &cached_part,
                            part,
                            done,
                            total,
                            config.resume_enabled,
                            shared,
                            &mut buf,
                        )
                        .await
                        {
                            Ok(()) => break 'hosts,
                            Err(DownloadError::Cancelled) => return Err(DownloadError::Cancelled),
                            Err(error) => last_error = error,
                        }
                        if shared.cancelled() {
                            return Err(DownloadError::Cancelled);
                        }
                        if attempt + 1 < max_attempts {
                            cancellable(shared, async {
                                tokio::time::sleep(Duration::from_millis(600)).await;
                                Ok(())
                            })
                            .await?;
                        }
                    }
                    tracing::warn!(url, error = %last_error, "part failed, trying the next host");
                }
                if !cached_part.is_file() {
                    return Err(last_error);
                }
            }
        }
        cached_parts.push((cached_part, part.bytes));
        done += part.bytes;
        shared.set(Stage::Downloading { done, total });
    }
    let archive_file =
        File::create(&archive_path).map_err(|error| DownloadError::CantWrite(error.to_string()))?;
    let mut archive = BufWriter::with_capacity(IO_BUF_BYTES, archive_file);
    let mut whole = Sha256::new();
    for (cached_part, expected_bytes) in cached_parts {
        append_part_to_archive(&cached_part, expected_bytes, &mut archive, &mut whole, &mut buf)?;
        let _ = std::fs::remove_file(&cached_part);
    }
    archive
        .flush()
        .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
    if hex(&whole.finalize()) != manifest.archive.sha256 {
        return Err(DownloadError::BadArchive);
    }
    Ok((archive_path, proof))
}

fn has_valid_part(path: &Path, expected_bytes: u64, expected_sha256: &str, buf: &mut [u8]) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    meta.is_file()
        && meta.len() == expected_bytes
        && sha256_file(path, buf).is_ok_and(|hash| hash == expected_sha256)
}

/// 检查已有 `.part`：不启用续传或体积超限直接清理；恰好等长且校验通过则直接改名为最终分片。
fn prepare_partial(
    partial_path: &Path,
    cached_path: &Path,
    part: &Part,
    resume_enabled: bool,
    buf: &mut [u8],
) -> Result<(), DownloadError> {
    if !resume_enabled {
        let _ = std::fs::remove_file(partial_path);
        return Ok(());
    }
    let Ok(meta) = std::fs::metadata(partial_path) else {
        return Ok(());
    };
    if meta.len() > part.bytes {
        let _ = std::fs::remove_file(partial_path);
    } else if meta.len() == part.bytes {
        if sha256_file(partial_path, buf).is_ok_and(|hash| hash == part.sha256) {
            std::fs::rename(partial_path, cached_path)
                .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
        } else {
            let _ = std::fs::remove_file(partial_path);
        }
    }
    Ok(())
}

/// 清单的标签与大小要对得上。
fn check_manifest(bytes: &[u8], tag: &str) -> Result<Manifest, DownloadError> {
    match serde_json::from_slice::<Manifest>(bytes) {
        Ok(manifest) if manifest.tag != tag || manifest.parts.is_empty() => {
            Err(DownloadError::WrongManifest)
        }
        // 分块名会拼进 URL，也可能是本地存档的一部分：只认单段名字
        Ok(manifest) if !manifest.parts.iter().all(|part| is_safe_name(&part.name)) => Err(
            DownloadError::BadManifest("part name is not a plain file name".to_owned()),
        ),
        Ok(manifest) => {
            check_sizes(&manifest)?;
            Ok(manifest)
        }
        Err(error) => Err(DownloadError::BadManifest(error.to_string())),
    }
}

/// 清单里的尺寸来自远端，不能直接当分配量用：单个分块与整包各有上限，求和也不许溢出。
fn check_sizes(manifest: &Manifest) -> Result<(), DownloadError> {
    let mut sum: u64 = 0;
    for part in &manifest.parts {
        if part.bytes == 0 || part.bytes > MAX_PART_BYTES {
            return Err(DownloadError::BadManifest(format!(
                "part {} is {} bytes, outside 1..={MAX_PART_BYTES}",
                part.name, part.bytes
            )));
        }
        sum = sum
            .checked_add(part.bytes)
            .ok_or_else(|| DownloadError::BadManifest("part sizes overflow".to_owned()))?;
    }
    if sum != manifest.archive.bytes {
        return Err(DownloadError::ManifestSize);
    }
    if manifest.archive.bytes > MAX_ARCHIVE_BYTES {
        return Err(DownloadError::BadManifest(format!(
            "archive is {} bytes, over the {MAX_ARCHIVE_BYTES} limit",
            manifest.archive.bytes
        )));
    }
    let digest_ok = |value: &str| {
        value.len() == 64
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    let mut names = std::collections::HashSet::new();
    if manifest.parts.len() > 512
        || !digest_ok(&manifest.archive.sha256)
        || manifest
            .parts
            .iter()
            .any(|part| !digest_ok(&part.sha256) || !names.insert(part.name.to_ascii_lowercase()))
    {
        return Err(DownloadError::BadManifest(
            "invalid digest, duplicate part or too many parts".into(),
        ));
    }
    Ok(())
}

async fn cancellable<T>(
    shared: &Shared,
    future: impl std::future::Future<Output = Result<T, DownloadError>>,
) -> Result<T, DownloadError> {
    let mut future = std::pin::pin!(future);
    loop {
        if shared.cancelled() {
            return Err(DownloadError::Cancelled);
        }
        if let Ok(result) = tokio::time::timeout(REPORT_EVERY, future.as_mut()).await {
            return result;
        }
    }
}

/// 几个地址同时取一个小文件，返回第一个取到且 `parse` 通过的结果与它是第几个地址；全都失败时报最后一个错。
async fn first_ok<T>(
    client: &reqwest::Client,
    urls: Vec<String>,
    parse: impl Fn(&[u8]) -> Result<T, DownloadError>,
) -> Result<(T, usize), DownloadError> {
    let mut pending = tokio::task::JoinSet::new();
    for (index, url) in urls.into_iter().enumerate() {
        let client = client.clone();
        pending.spawn(async move { (index, get_small(&client, &url).await, url) });
    }
    let mut last_error = DownloadError::Unreachable;
    while let Some(joined) = pending.join_next().await {
        let Ok((index, result, url)) = joined else {
            continue;
        };
        match result.and_then(|bytes| parse(&bytes)) {
            Ok(value) => return Ok((value, index)),
            Err(error) => {
                tracing::warn!(url, %error, "small file not fetched");
                last_error = error;
            }
        }
    }
    Err(last_error)
}

async fn get_small(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, DownloadError> {
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(describe)?;
    if !response.status().is_success() {
        return Err(DownloadError::Status(response.status().as_u16()));
    }
    // 先看头，明显超了就一个字节都不读；没有长度的边读边卡，不攒一整个大响应再判
    if response
        .content_length()
        .is_some_and(|length| length > MAX_SMALL_BYTES as u64)
    {
        return Err(DownloadError::ManifestTooLarge);
    }
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(describe)? {
        if bytes.len() + chunk.len() > MAX_SMALL_BYTES {
            return Err(DownloadError::ManifestTooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn send_part_request(
    client: &reqwest::Client,
    url: &str,
    resume_from: u64,
) -> Result<reqwest::Response, DownloadError> {
    let mut req = client.get(url);
    if resume_from > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={resume_from}-"));
    }
    req.send().await.map_err(describe)
}

fn accepts_ranges(headers: &reqwest::header::HeaderMap) -> Option<bool> {
    let val = headers.get(reqwest::header::ACCEPT_RANGES)?.to_str().ok()?;
    if val.eq_ignore_ascii_case("bytes") {
        Some(true)
    } else if val.eq_ignore_ascii_case("none") {
        Some(false)
    } else {
        None
    }
}

fn content_range_matches(headers: &reqwest::header::HeaderMap, from: u64, bytes: u64) -> bool {
    let parse = || {
        let value = headers.get(reqwest::header::CONTENT_RANGE)?.to_str().ok()?;
        let (span, total) = value.strip_prefix("bytes ")?.split_once('/')?;
        let (start, end) = span.split_once('-')?;
        Some((
            start.parse::<u64>().ok()?,
            end.parse::<u64>().ok()?,
            total.parse::<u64>().ok()?,
        ))
    };
    bytes > from && parse() == Some((from, bytes - 1, bytes))
}

/// 64KB 流式写入 `part-<name>.part` 并增量计算 SHA-256；支持 HTTP `Range` 续传，校验通过后原子改名为 `part-<name>`。
#[allow(clippy::too_many_arguments)]
async fn fetch_part_to_disk(
    client: &reqwest::Client,
    url: &str,
    partial_path: &Path,
    cached_path: &Path,
    part: &Part,
    before: u64,
    total: u64,
    resume_enabled: bool,
    shared: &Shared,
    buf: &mut [u8],
) -> Result<(), DownloadError> {
    let mut resume_from = if resume_enabled {
        match std::fs::metadata(partial_path) {
            Ok(meta) if meta.len() > 0 && meta.len() < part.bytes => meta.len(),
            Ok(_) => {
                let _ = std::fs::remove_file(partial_path);
                0
            }
            Err(_) => 0,
        }
    } else {
        let _ = std::fs::remove_file(partial_path);
        0
    };

    let mut response = cancellable(shared, send_part_request(client, url, resume_from)).await?;
    if resume_from > 0 && response.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        let _ = std::fs::remove_file(partial_path);
        resume_from = 0;
        response = cancellable(shared, send_part_request(client, url, 0)).await?;
    }
    let mut response = response.error_for_status().map_err(describe)?;

    let status = response.status();
    let accept_ranges = accepts_ranges(response.headers());
    let resuming = match status {
        reqwest::StatusCode::PARTIAL_CONTENT
            if resume_from > 0
                && content_range_matches(response.headers(), resume_from, part.bytes) =>
        {
            true
        }
        reqwest::StatusCode::OK => false, // 不支持 Range 时从头重下；绝不与旧字节拼接。
        _ => {
            let _ = std::fs::remove_file(partial_path);
            return Err(DownloadError::Network(
                "invalid HTTP status or Content-Range for part".into(),
            ));
        }
    };
    let expected_response = if resuming {
        part.bytes - resume_from
    } else {
        part.bytes
    };
    if response
        .content_length()
        .is_some_and(|length| length != expected_response)
    {
        return Err(DownloadError::Network(
            "part response length differs from manifest".into(),
        ));
    }

    let (mut writer, mut hasher, mut written) = if resuming {
        let mut reader =
            File::open(partial_path).map_err(|error| DownloadError::CantOpen(error.to_string()))?;
        let mut hasher = Sha256::new();
        let hashed = hash_prefix(&mut reader, resume_from, &mut hasher, buf)?;
        drop(reader);
        if hashed != resume_from {
            let _ = std::fs::remove_file(partial_path);
            return Err(DownloadError::CantWrite(
                "partial file shorter than expected offset".to_owned(),
            ));
        }
        let mut out = OpenOptions::new()
            .write(true)
            .open(partial_path)
            .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
        out.set_len(resume_from)
            .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
        out.seek(SeekFrom::Start(resume_from))
            .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
        (
            BufWriter::with_capacity(IO_BUF_BYTES, out),
            hasher,
            resume_from,
        )
    } else {
        let out = File::create(partial_path)
            .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
        (
            BufWriter::with_capacity(IO_BUF_BYTES, out),
            Sha256::new(),
            0,
        )
    };

    let can_keep_partial = resume_enabled && (resuming || accept_ranges == Some(true));
    let mut reported = Instant::now();
    if written > 0 {
        shared.set(Stage::Downloading {
            done: before + written,
            total,
        });
    }

    let stream_res: Result<(), DownloadError> = loop {
        match cancellable(shared, async { response.chunk().await.map_err(describe) }).await {
            Ok(Some(chunk)) => {
                if shared.cancelled() {
                    break Err(DownloadError::Cancelled);
                }
                let next = written.saturating_add(chunk.len() as u64);
                if next > part.bytes {
                    break Err(DownloadError::TooLarge);
                }
                if let Err(error) = writer.write_all(&chunk) {
                    break Err(DownloadError::CantWrite(error.to_string()));
                }
                hasher.update(&chunk);
                written = next;
                if reported.elapsed() >= REPORT_EVERY {
                    reported = Instant::now();
                    shared.set(Stage::Downloading {
                        done: before + written,
                        total,
                    });
                }
            }
            Ok(None) => break Ok(()),
            Err(error) => break Err(error),
        }
    };

    let flush_res = writer
        .flush()
        .and_then(|()| writer.get_ref().sync_all())
        .map_err(|error| DownloadError::CantWrite(error.to_string()));
    // Windows 上删除或重命名之前必须释放文件句柄
    drop(writer);

    if let Err(error) = stream_res {
        if !can_keep_partial || matches!(error, DownloadError::TooLarge) {
            let _ = std::fs::remove_file(partial_path);
        }
        return Err(error);
    }
    flush_res?;

    if written != part.bytes {
        if !can_keep_partial {
            let _ = std::fs::remove_file(partial_path);
        }
        return Err(DownloadError::Network(format!(
            "incomplete part {}: got {written} of {} bytes",
            part.name, part.bytes
        )));
    }

    if hex(&hasher.finalize()) != part.sha256 {
        let _ = std::fs::remove_file(partial_path);
        return Err(DownloadError::BadChecksum {
            name: part.name.clone(),
        });
    }

    std::fs::rename(partial_path, cached_path)
        .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
    Ok(())
}

fn hash_prefix(
    file: &mut File,
    limit: u64,
    hasher: &mut Sha256,
    buf: &mut [u8],
) -> Result<u64, DownloadError> {
    let mut remaining = limit;
    let mut total = 0u64;
    while remaining > 0 {
        let want = usize::try_from(remaining.min(buf.len() as u64)).unwrap_or(buf.len());
        let n = file
            .read(&mut buf[..want])
            .map_err(|error| DownloadError::CantOpen(error.to_string()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
        remaining -= n as u64;
    }
    Ok(total)
}

fn sha256_file(path: &Path, buf: &mut [u8]) -> Result<String, DownloadError> {
    let mut file = File::open(path).map_err(|error| DownloadError::CantOpen(error.to_string()))?;
    let mut hasher = Sha256::new();
    loop {
        let n = file
            .read(buf)
            .map_err(|error| DownloadError::CantOpen(error.to_string()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn append_part_to_archive(
    part_path: &Path,
    expected_bytes: u64,
    archive: &mut BufWriter<File>,
    whole: &mut Sha256,
    buf: &mut [u8],
) -> Result<(), DownloadError> {
    let mut file =
        File::open(part_path).map_err(|error| DownloadError::CantOpen(error.to_string()))?;
    let mut copied = 0u64;
    loop {
        let n = file
            .read(buf)
            .map_err(|error| DownloadError::CantOpen(error.to_string()))?;
        if n == 0 {
            break;
        }
        whole.update(&buf[..n]);
        archive
            .write_all(&buf[..n])
            .map_err(|error| DownloadError::CantWrite(error.to_string()))?;
        copied += n as u64;
    }
    if copied != expected_bytes {
        return Err(DownloadError::CantWrite(format!(
            "part size changed on disk: expected {expected_bytes}, read {copied}"
        )));
    }
    Ok(())
}

/// 分类会丢掉底层原因（TLS 握手、DNS、连接被拒都算连不上），先原样记一条 debug 日志好排查。
fn describe(error: reqwest::Error) -> DownloadError {
    tracing::debug!(?error, "request failed");
    if error.is_timeout() {
        DownloadError::Timeout
    } else if let Some(status) = error.status() {
        DownloadError::Status(status.as_u16())
    } else if error.is_connect() {
        DownloadError::Unreachable
    } else {
        DownloadError::Network(error.to_string())
    }
}

#[cfg(test)]
fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Install, Item, Repo};
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::BufRead;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use yima_format::Kind;
    use yima_platform::DownloadMirror;

    #[test]
    #[ignore = "联网从词库仓库下一本几十 KB 的领域词库"]
    fn downloads_and_installs_a_dictionary() {
        let dir = std::env::temp_dir().join("yima-dict-download-test");
        let _ = std::fs::remove_dir_all(&dir);
        let shared = Shared::new(None);
        let target = Target {
            item: Item::Dict("domain-automotive".to_owned()),
            repo: Repo::Dicts,
            tag: "domain-automotive-v1.0.0".to_owned(),
            install: Install::Qjz {
                dest: "dicts/domain-automotive.qj".to_owned(),
                kind: Kind::Dictionary,
            },
        };
        run(&target, &dir, &shared).unwrap();
        assert!(dir.join("dicts/domain-automotive.qj").is_file());
        let leftovers = std::fs::read_dir(dir.join("dicts"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".download-")
            })
            .count();
        assert_eq!(leftovers, 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn requires_exact_range_before_appending_a_partial_file() {
        let mut headers = reqwest::header::HeaderMap::new();
        assert!(!content_range_matches(&headers, 10, 25));
        for wrong in [
            "bytes 9-24/25",
            "bytes 10-23/25",
            "bytes 10-24/26",
            "bytes 10-24/*",
            "bytes 10-9/25",
        ] {
            headers.insert(reqwest::header::CONTENT_RANGE, wrong.parse().unwrap());
            assert!(!content_range_matches(&headers, 10, 25));
        }
        headers.insert(
            reqwest::header::CONTENT_RANGE,
            "bytes 10-24/25".parse().unwrap(),
        );
        assert!(content_range_matches(&headers, 10, 25));
    }

    #[test]
    fn cancellation_does_not_wait_for_a_stalled_response() {
        let shared = Arc::new(Shared::new(None));
        let copy = Arc::clone(&shared);
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            copy.cancel.store(true, Ordering::Relaxed);
        });
        let started = Instant::now();
        let result = runtime().unwrap().block_on(cancellable(
            &shared,
            std::future::pending::<Result<(), DownloadError>>(),
        ));
        thread.join().unwrap();
        assert_eq!(result, Err(DownloadError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn hashes_as_lowercase_hex() {
        assert_eq!(
            sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn reads_the_manifest_pack_sh_writes() {
        let text = r#"{
  "model": "zhiyi",
  "version": "1.0.0",
  "tag": "zhiyi-v1.0.0",
  "archive": {"bytes": 3, "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
  "parts": [
    {"name": "zhiyi-v1.0.0.tar.gz.part1", "bytes": 2, "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},
    {"name": "zhiyi-v1.0.0.tar.gz.part2", "bytes": 1, "sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"}
  ]
}"#;
        let manifest = check_manifest(text.as_bytes(), "zhiyi-v1.0.0").unwrap();
        assert_eq!(manifest.archive.bytes, 3);
        assert_eq!(manifest.parts[1].name, "zhiyi-v1.0.0.tar.gz.part2");
        assert!(check_manifest(text.as_bytes(), "zhiyi-v2.0.0").is_err());
    }

    /// `parts` 个分块、每块 `bytes` 字节的清单，整包尺寸按加起来写。
    fn manifest_with_parts(parts: usize, bytes: u64) -> String {
        let names: Vec<String> = (0..parts)
            .map(|index| {
                format!(r#"{{"name": "x.part{index}", "bytes": {bytes}, "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}"#)
            })
            .collect();
        format!(
            r#"{{"tag": "x-v1", "archive": {{"bytes": {}, "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}, "parts": [{}]}}"#,
            bytes.saturating_mul(parts as u64),
            names.join(", ")
        )
    }

    #[test]
    fn rejects_part_sizes_the_downloader_cannot_hold() {
        // 单个分块超过上限：先于任何分配被拒
        let text = manifest_with_parts(1, MAX_PART_BYTES + 1);
        assert!(matches!(
            check_manifest(text.as_bytes(), "x-v1"),
            Err(DownloadError::BadManifest(_))
        ));

        // 0 字节的分块
        let text = manifest_with_parts(1, 0);
        assert!(matches!(
            check_manifest(text.as_bytes(), "x-v1"),
            Err(DownloadError::BadManifest(_))
        ));

        // 每块都合法，加起来超过整包上限
        let over_archive_parts = (MAX_ARCHIVE_BYTES / MAX_PART_BYTES + 1) as usize;
        let text = manifest_with_parts(over_archive_parts, MAX_PART_BYTES);
        assert!(matches!(
            check_manifest(text.as_bytes(), "x-v1"),
            Err(DownloadError::BadManifest(_))
        ));

        // 尺寸对得上就放行
        let text = manifest_with_parts(2, 1024);
        assert!(check_manifest(text.as_bytes(), "x-v1").is_ok());

        // 模型仓库 pack.sh 按 95 MB 切块的实际分片尺寸（如 zhiyi-flash / zhiyi-pumpkin）必须放行
        let text = r#"{
  "model": "zhiyi/pumpkin",
  "version": "2026-12-02",
  "tag": "zhiyi-pumpkin-2026-12-02",
  "archive": {"bytes": 203813436, "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
  "parts": [
    {"name": "zhiyi-pumpkin-2026-12-02.tar.gz.part1", "bytes": 95000000, "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},
    {"name": "zhiyi-pumpkin-2026-12-02.tar.gz.part2", "bytes": 95000000, "sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"},
    {"name": "zhiyi-pumpkin-2026-12-02.tar.gz.part3", "bytes": 13813436, "sha256": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"}
  ]
}"#;
        let manifest = check_manifest(text.as_bytes(), "zhiyi-pumpkin-2026-12-02").unwrap();
        assert_eq!(manifest.archive.bytes, 203_813_436);
        assert_eq!(manifest.parts.len(), 3);
    }

    #[test]
    fn parts_must_add_up_to_the_archive() {
        let text = r#"{
  "tag": "x-v1",
  "archive": {"bytes": 3, "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
  "parts": [
    {"name": "x.part1", "bytes": 2, "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},
    {"name": "x.part2", "bytes": 2, "sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"}
  ]
}"#;
        assert_eq!(
            check_manifest(text.as_bytes(), "x-v1").unwrap_err(),
            DownloadError::ManifestSize
        );
    }

    fn make_test_targz(dir_name: &str, file_name: &str, content: &[u8]) -> Vec<u8> {
        let mut gz = Vec::new();
        let encoder = GzEncoder::new(&mut gz, Compression::fast());
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, format!("{dir_name}/{file_name}"), content)
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();
        gz
    }

    fn parse_http_request(stream: &mut std::net::TcpStream) -> (String, Option<u64>) {
        let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
        let mut first = String::new();
        let _ = reader.read_line(&mut first);
        let path = first.split_whitespace().nth(1).unwrap_or("/").to_owned();
        let mut range_start = None;
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).unwrap_or(0);
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':')
                && k.trim().eq_ignore_ascii_case("range")
                && let Some(start) = v
                    .trim()
                    .strip_prefix("bytes=")
                    .and_then(|s| s.split('-').next())
            {
                range_start = start.trim().parse::<u64>().ok();
            }
        }
        (path, range_start)
    }

    #[test]
    fn strict_model_auth_never_follows_redirection_or_falls_back_to_unsigned() {
        let source = TcpListener::bind("127.0.0.1:0").unwrap();
        let source_addr = source.local_addr().unwrap();
        let foreign = TcpListener::bind("127.0.0.1:0").unwrap();
        let foreign_addr = foreign.local_addr().unwrap();
        foreign.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = source.accept().unwrap();
            let (path, _) = parse_http_request(&mut stream);
            assert_eq!(path, "/demo-v1/release-auth.json");
            write!(
                stream,
                "HTTP/1.1 302 Found\r\nLocation: http://{foreign_addr}/payload\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
        });
        let root = std::env::temp_dir().join(format!("yima-signed-origin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let installed = root.join("models/demo");
        std::fs::create_dir_all(&installed).unwrap();
        std::fs::write(installed.join("weights.bin"), b"previous").unwrap();
        let target = Target {
            item: Item::Model("demo".into()),
            repo: Repo::Models,
            tag: "demo-v1".into(),
            install: Install::Archive {
                archive_dir: "demo".into(),
                install_dir: "models/demo".into(),
            },
        };
        let cfg = DownloadConfig {
            mirror: DownloadMirror::Custom,
            custom_mirror_url: format!("http://{source_addr}"),
            proxy: "none".into(),
            require_signed_models: true,
            ..DownloadConfig::default()
        };
        let error = run_with(&target, &root, &Shared::new(None), &cfg).unwrap_err();
        assert_eq!(error, DownloadError::Status(302));
        server.join().unwrap();
        assert_eq!(
            foreign.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(
            std::fs::read(installed.join("weights.bin")).unwrap(),
            b"previous"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn streaming_range_resume_and_sha256_verification() {
        let payload = vec![b'A'; 180 * 1024]; // 180 KB > 64 KB buffer
        let archive = make_test_targz("demo", "weights.bin", &payload);
        let split = archive.len() / 2;
        let part1 = &archive[..split];
        let part2 = &archive[split..];
        let tag = "demo-v1.0.0";
        let manifest_json = format!(
            r#"{{
  "tag": "{tag}",
  "archive": {{"bytes": {}, "sha256": "{}"}},
  "parts": [
    {{"name": "p1.bin", "bytes": {}, "sha256": "{}"}},
    {{"name": "p2.bin", "bytes": {}, "sha256": "{}"}}
  ]
}}"#,
            archive.len(),
            sha256(&archive),
            part1.len(),
            sha256(part1),
            part2.len(),
            sha256(part2),
        );

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let p1_hits = Arc::new(AtomicUsize::new(0));
        let p2_range_hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let p1_hits_srv = Arc::clone(&p1_hits);
        let p2_range_hits_srv = Arc::clone(&p2_range_hits);
        let stop_srv = Arc::clone(&stop);
        let manifest_srv = manifest_json.clone();
        let part1_srv = part1.to_vec();
        let part2_srv = part2.to_vec();

        let server = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_srv.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let (path, range) = parse_http_request(&mut stream);
                if path.ends_with("/manifest.json") {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        manifest_srv.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.write_all(manifest_srv.as_bytes());
                } else if path.ends_with("/p1.bin") {
                    let hit = p1_hits_srv.fetch_add(1, Ordering::Relaxed);
                    if hit == 0 {
                        // 首次请求宣告 Accept-Ranges: bytes，但只吐一半就断开
                        let half = part1_srv.len() / 2;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                            part1_srv.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.write_all(&part1_srv[..half]);
                    } else {
                        let start = range.unwrap_or(0) as usize;
                        let slice = &part1_srv[start..];
                        let resp = if start > 0 {
                            format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                                slice.len(),
                                start,
                                part1_srv.len() - 1,
                                part1_srv.len()
                            )
                        } else {
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                                slice.len()
                            )
                        };
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.write_all(slice);
                    }
                } else if path.ends_with("/p2.bin") {
                    // 测试预置 `.part` 文件断点续传：必须收到 Range 并返回 206
                    let start = range.unwrap_or(0) as usize;
                    if start > 0 {
                        p2_range_hits_srv.fetch_add(1, Ordering::Relaxed);
                    }
                    let slice = &part2_srv[start..];
                    let resp = if start > 0 {
                        format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                            slice.len(),
                            start,
                            part2_srv.len() - 1,
                            part2_srv.len()
                        )
                    } else {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                            slice.len()
                        )
                    };
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.write_all(slice);
                }
            }
        });

        let root = std::env::temp_dir().join(format!("yima-stream-resume-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let target = Target {
            item: Item::Model("demo".to_owned()),
            repo: Repo::Models,
            tag: tag.to_owned(),
            install: Install::Archive {
                archive_dir: "demo".to_owned(),
                install_dir: "models/demo".to_owned(),
            },
        };
        let work = target.work_dir(&root).join(sha256(&archive));
        std::fs::create_dir_all(&work).unwrap();
        // 预先在磁盘写入 p2.bin 的前 10 字节 `.part`，验证跨次启动的 Range 续传
        let pre_len = part2.len().min(10);
        std::fs::write(work.join("part-p2.bin.part"), &part2[..pre_len]).unwrap();

        let cfg = DownloadConfig {
            mirror: DownloadMirror::Custom,
            custom_mirror_url: format!("http://{addr}"),
            proxy: "none".to_owned(),
            resume_enabled: true,
            require_signed_models: false,
            max_retries: 2,
            connect_timeout_sec: 5,
            read_timeout_sec: 5,
        };
        let shared = Shared::new(None);
        run_with(&target, &root, &shared, &cfg).unwrap();

        stop.store(true, Ordering::Relaxed);
        let _ = std::net::TcpStream::connect(addr);
        let _ = server.join();
        assert_eq!(p1_hits.load(Ordering::Relaxed), 2);
        assert_eq!(p2_range_hits.load(Ordering::Relaxed), 1);
        assert_eq!(
            std::fs::read(root.join("models/demo/weights.bin")).unwrap(),
            payload
        );
        assert!(!work.exists(), "work dir must be cleaned after install");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn checksum_mismatch_removes_partial_and_rejects_rename() {
        let part_bytes = b"corrupted-payload";
        let expected_sha = sha256(b"real-payload-same");
        assert_eq!(part_bytes.len(), b"real-payload-same".len());

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let tag = "bad-v1.0.0";
        let manifest_json = format!(
            r#"{{"tag": "{tag}", "archive": {{"bytes": {}, "sha256": "{expected_sha}"}}, "parts": [{{"name": "p1.bin", "bytes": {}, "sha256": "{expected_sha}"}}]}}"#,
            part_bytes.len(),
            part_bytes.len(),
        );
        let server = std::thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let Ok(mut stream) = stream else { break };
                let (path, _) = parse_http_request(&mut stream);
                let body = if path.ends_with("/manifest.json") {
                    manifest_json.as_bytes()
                } else {
                    part_bytes.as_slice()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.write_all(body);
            }
        });

        let root = std::env::temp_dir().join(format!("yima-bad-sha-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let target = Target {
            item: Item::Dict("bad".to_owned()),
            repo: Repo::Dicts,
            tag: tag.to_owned(),
            install: Install::Qjz {
                dest: "dicts/bad.qj".to_owned(),
                kind: Kind::Dictionary,
            },
        };
        let cfg = DownloadConfig {
            mirror: DownloadMirror::Custom,
            custom_mirror_url: format!("http://{addr}"),
            proxy: "none".to_owned(),
            resume_enabled: true,
            require_signed_models: false,
            max_retries: 0,
            connect_timeout_sec: 5,
            read_timeout_sec: 5,
        };
        let shared = Shared::new(None);
        let err = run_with(&target, &root, &shared, &cfg).unwrap_err();
        let _ = server.join();
        assert_eq!(
            err,
            DownloadError::BadChecksum {
                name: "p1.bin".to_owned()
            }
        );
        let work = target.work_dir(&root).join(&expected_sha);
        assert!(!work.join("part-p1.bin.part").exists());
        assert!(!work.join("part-p1.bin").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
