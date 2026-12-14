//! WebDAV 云同步客户端（零新增依赖，复用 `reqwest` + `crate::http::client()`）。
//!
//! 同步范围（均为 `user/` 下的轻量跨设备数据）：
//! - `config.toml`（上传时自动剔除 `[predict] api_key`；拉取前自动备份 `config.toml.bak` 并保留本地 `api_key`）
//! - `schemes/sequence.tsv`（手动排序：拉取与双向同步按行去重合并）
//! - `schemes/symbols.ymsym`（二进制符号引导表）
//! - `learning/*.tsv`（用户自造词、学习词频等：按词条去重取并集，数值列取较大值，避免多机互相覆盖）
//!
//! 明确排除：`user/.env`（密码凭据）、`data/models/`、`logs/`、`user/local/` 缓存。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use reqwest::{Client, Method, StatusCode};

/// WebDAV 同步动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebDavAction {
    Test,
    Upload,
    Pull,
    Sync,
}

/// WebDAV 连接凭据（密码仅存在于内存与本地 `.env`，不落盘到 `config.toml`）。
#[derive(Debug, Clone)]
pub struct WebDavCredentials {
    pub url: String,
    pub username: String,
    pub password: String,
}

impl WebDavCredentials {
    fn base_url(&self) -> Result<String, String> {
        let trimmed = self.url.trim();
        if trimmed.is_empty() {
            return Err("请先填写 WebDAV 服务器地址".to_owned());
        }
        if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
            return Err("WebDAV 地址必须以 https:// 或 http:// 开头".to_owned());
        }
        if self.username.trim().is_empty() {
            return Err("请先填写 WebDAV 用户名".to_owned());
        }
        if self.password.trim().is_empty() {
            return Err("请先填写 WebDAV 密码或应用授权码".to_owned());
        }
        Ok(trimmed.trim_end_matches('/').to_owned())
    }
}

/// 同步执行入口（在调用方后台线程中运行，内部建轻量单线程 tokio runtime）。
pub fn run(
    action: WebDavAction,
    creds: &WebDavCredentials,
    user_dir: &Path,
) -> Result<String, String> {
    let base = creds.base_url()?;
    let client = crate::http::client().map_err(|e| format!("初始化 HTTP 客户端失败：{e}"))?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("初始化异步运行时失败：{e}"))?;
    rt.block_on(run_async(action, &client, &base, creds, user_dir))
}

async fn run_async(
    action: WebDavAction,
    client: &Client,
    base: &str,
    creds: &WebDavCredentials,
    user_dir: &Path,
) -> Result<String, String> {
    match action {
        WebDavAction::Test => {
            ensure_remote_dir(client, base, creds).await?;
            Ok("WebDAV 连接成功，远端同步目录已就绪".to_owned())
        }
        WebDavAction::Upload => upload_all(client, base, creds, user_dir).await,
        WebDavAction::Pull => pull_all(client, base, creds, user_dir).await,
        WebDavAction::Sync => sync_all(client, base, creds, user_dir).await,
    }
}

async fn ensure_remote_dir(
    client: &Client,
    dir_url: &str,
    creds: &WebDavCredentials,
) -> Result<(), String> {
    let mkcol = Method::from_bytes(b"MKCOL").map_err(|e| e.to_string())?;
    let resp = client
        .request(mkcol, format!("{dir_url}/"))
        .basic_auth(creds.username.trim(), Some(creds.password.trim()))
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| format!("连接 WebDAV 失败：{e}"))?;
    match resp.status() {
        StatusCode::CREATED
        | StatusCode::OK
        | StatusCode::NO_CONTENT
        | StatusCode::METHOD_NOT_ALLOWED
        | StatusCode::MOVED_PERMANENTLY
        | StatusCode::CONFLICT => Ok(()),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            Err("WebDAV 认证失败：请检查用户名与密码/应用授权码".to_owned())
        }
        code => Err(format!("WebDAV 目录校验失败（HTTP {code}）")),
    }
}

async fn put_bytes(
    client: &Client,
    url: &str,
    creds: &WebDavCredentials,
    bytes: Vec<u8>,
) -> Result<(), String> {
    let resp = client
        .put(url)
        .basic_auth(creds.username.trim(), Some(creds.password.trim()))
        .timeout(Duration::from_secs(30))
        .body(bytes)
        .send()
        .await
        .map_err(|e| format!("上传失败：{e}"))?;
    if resp.status().is_success() {
        Ok(())
    } else if matches!(resp.status(), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        Err("WebDAV 认证失败：请检查用户名与密码/应用授权码".to_owned())
    } else {
        Err(format!("上传 {url} 失败（HTTP {}）", resp.status()))
    }
}

const MAX_WEBDAV_FILE_BYTES: usize = 16 * 1024 * 1024;
const SYNC_MARKER_FILE: &str = ".webdav-synced";

async fn get_bytes(
    client: &Client,
    url: &str,
    creds: &WebDavCredentials,
) -> Result<Option<Vec<u8>>, String> {
    let resp = client
        .get(url)
        .basic_auth(creds.username.trim(), Some(creds.password.trim()))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("拉取失败：{e}"))?;
    if resp.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if matches!(resp.status(), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Err("WebDAV 认证失败：请检查用户名与密码/应用授权码".to_owned());
    }
    if !resp.status().is_success() {
        return Err(format!("拉取 {url} 失败（HTTP {}）", resp.status()));
    }
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_WEBDAV_FILE_BYTES as u64)
    {
        return Err(format!(
            "远端文件 {url} 超过安全上限（{} MiB）",
            MAX_WEBDAV_FILE_BYTES / (1024 * 1024)
        ));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("读取远端响应失败：{e}"))?;
    if bytes.len() > MAX_WEBDAV_FILE_BYTES {
        return Err(format!(
            "远端文件 {url} 超过安全上限（{} MiB）",
            MAX_WEBDAV_FILE_BYTES / (1024 * 1024)
        ));
    }
    Ok(Some(bytes.to_vec()))
}

async fn list_remote_tsv(
    client: &Client,
    dir_url: &str,
    creds: &WebDavCredentials,
) -> Vec<String> {
    let Ok(propfind) = Method::from_bytes(b"PROPFIND") else {
        return Vec::new();
    };
    let Ok(resp) = client
        .request(propfind, format!("{dir_url}/"))
        .basic_auth(creds.username.trim(), Some(creds.password.trim()))
        .header("Depth", "1")
        .timeout(Duration::from_secs(20))
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() && resp.status().as_u16() != 207 {
        return Vec::new();
    }
    let Ok(xml) = resp.text().await else {
        return Vec::new();
    };
    extract_propfind_files(&xml, ".tsv")
}

/// 从 WebDAV PROPFIND XML 响应中提取以 `suffix` 结尾的文件名（不依赖 XML crate）。
fn extract_propfind_files(xml: &str, suffix: &str) -> Vec<String> {
    let mut names = BTreeSet::new();
    let lower = xml.to_ascii_lowercase();
    let mut rest = xml;
    let mut rest_lower = lower.as_str();
    while let Some(start) = rest_lower.find("href>") {
        let after = start + 5;
        rest = &rest[after..];
        rest_lower = &rest_lower[after..];
        let Some(end) = rest_lower.find("</") else {
            break;
        };
        let href = rest[..end].trim().trim_end_matches('/');
        if let Some(name) = href.rsplit('/').next()
            && name.to_ascii_lowercase().ends_with(suffix)
            && crate::is_safe_name(name)
        {
            names.insert(name.to_owned());
        }
        rest = &rest[end..];
        rest_lower = &rest_lower[end..];
    }
    names.into_iter().collect()
}

fn local_learning_tsv_names(user_dir: &Path) -> Vec<String> {
    let dir = user_dir.join("learning");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("tsv"))
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
            && crate::is_safe_name(name)
        {
            out.push(name.to_owned());
        }
    }
    out.sort();
    out
}

/// 上传前清除 `config.toml` 中的 `[predict] api_key`（含带注释表头、点分键及内联表），避免云联想密钥上传到 WebDAV。
pub fn sanitize_config_for_sync(text: &str) -> String {
    if let Ok(mut doc) = text.parse::<toml_edit::DocumentMut>() {
        if let Some(item) = doc.get_mut("predict") {
            if let Some(table) = item.as_table_like_mut() {
                table.remove("api_key");
            }
        }
        return doc.to_string();
    }
    // 语法异常时退回保守逐行剔除（支持 `[predict] # comment`）
    let mut out = Vec::new();
    let mut in_predict = false;
    for line in text.lines() {
        let trimmed = line.trim();
        let header = trimmed.split('#').next().unwrap_or("").trim();
        if header.starts_with('[') && header.ends_with(']') {
            in_predict = header.eq_ignore_ascii_case("[predict]");
        }
        if in_predict
            && let Some((k, _)) = trimmed.split_once('=')
            && k.trim() == "api_key"
        {
            continue;
        }
        out.push(line);
    }
    let mut joined = out.join("\n");
    if !joined.is_empty() {
        joined.push('\n');
    }
    joined
}

/// 提取本地 `config.toml` 中原有的 `[predict] api_key = ...` 行，拉取远端配置时保留。
fn extract_local_api_key_line(text: &str) -> Option<String> {
    let mut in_predict = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_predict = trimmed.eq_ignore_ascii_case("[predict]");
        }
        if in_predict
            && let Some((k, _)) = trimmed.split_once('=')
            && k.trim() == "api_key"
        {
            return Some(line.to_owned());
        }
    }
    None
}

fn restore_local_api_key(remote_cfg: &str, local_api_key_line: Option<&str>) -> String {
    let Some(key_line) = local_api_key_line else {
        return remote_cfg.to_owned();
    };
    if extract_local_api_key_line(remote_cfg).is_some() {
        return remote_cfg.to_owned();
    }
    let mut out = Vec::new();
    let mut inserted = false;
    for line in remote_cfg.lines() {
        out.push(line.to_owned());
        if !inserted && line.trim().eq_ignore_ascii_case("[predict]") {
            out.push(key_line.to_owned());
            inserted = true;
        }
    }
    if !inserted {
        out.push(String::new());
        out.push("[predict]".to_owned());
        out.push(key_line.to_owned());
    }
    let mut joined = out.join("\n");
    joined.push('\n');
    joined
}

/// 合并两份 TSV（自造词 / 学习词频 / 手动排序）：
/// - 若行形如 `key\tvalue\tcount`（末列为整数），相同前两列取较大计数；
/// - 否则按整行去重保留并集，避免双端互相覆盖。
pub fn merge_tsv_lines(local: &str, remote: &str) -> String {
    let mut header_comments = Vec::new();
    let mut keyed: BTreeMap<String, (Option<i64>, String)> = BTreeMap::new();
    for src in [local, remote] {
        for raw in src.lines() {
            let line = raw.trim_end_matches('\r');
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.starts_with('#') {
                if !header_comments.iter().any(|c| c == line) {
                    header_comments.push(line.to_owned());
                }
                continue;
            }
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() >= 2
                && let Ok(score) = parts.last().unwrap().trim().parse::<i64>()
            {
                let key = parts[..parts.len() - 1].join("\t");
                match keyed.get(&key) {
                    Some((Some(old), _)) if *old >= score => {}
                    _ => {
                        keyed.insert(key, (Some(score), line.to_owned()));
                    }
                }
            } else {
                keyed
                    .entry(line.to_owned())
                    .or_insert((None, line.to_owned()));
            }
        }
    }
    let mut out = header_comments;
    for (_, (_, line)) in keyed {
        out.push(line);
    }
    let mut joined = out.join("\n");
    if !joined.is_empty() {
        joined.push('\n');
    }
    joined
}

fn write_local_with_backup(path: &Path, bytes: &[u8], backup: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    if backup && path.is_file() {
        let bak = path.with_extension("toml.bak");
        let _ = std::fs::copy(path, bak);
    }
    yima_core::storage::write_atomic(path, |w| std::io::Write::write_all(w, bytes))
        .map_err(|e| format!("写入 {} 失败：{e}", path.display()))
}

fn mark_synced(user_dir: &Path) {
    let _ = yima_core::storage::write_atomic(&user_dir.join(SYNC_MARKER_FILE), |w| {
        std::io::Write::write_all(w, b"1\n")
    });
}

async fn upload_all(
    client: &Client,
    base: &str,
    creds: &WebDavCredentials,
    user_dir: &Path,
) -> Result<String, String> {
    ensure_remote_dir(client, base, creds).await?;
    ensure_remote_dir(client, &format!("{base}/schemes"), creds).await?;
    ensure_remote_dir(client, &format!("{base}/learning"), creds).await?;
    let mut count = 0usize;

    let cfg_path = user_dir.join("config.toml");
    if let Ok(text) = std::fs::read_to_string(&cfg_path) {
        let clean = sanitize_config_for_sync(&text);
        put_bytes(client, &format!("{base}/config.toml"), creds, clean.into_bytes()).await?;
        count += 1;
    }

    for rel in ["schemes/sequence.tsv", "schemes/symbols.ymsym"] {
        let p = user_dir.join(rel);
        if let Ok(bytes) = std::fs::read(&p) {
            put_bytes(client, &format!("{base}/{rel}"), creds, bytes).await?;
            count += 1;
        }
    }

    for name in local_learning_tsv_names(user_dir) {
        let p = user_dir.join("learning").join(&name);
        if let Ok(bytes) = std::fs::read(&p) {
            put_bytes(client, &format!("{base}/learning/{name}"), creds, bytes).await?;
            count += 1;
        }
    }

    mark_synced(user_dir);
    Ok(format!("WebDAV 上传完成：共上传 {count} 个文件"))
}

async fn pull_all(
    client: &Client,
    base: &str,
    creds: &WebDavCredentials,
    user_dir: &Path,
) -> Result<String, String> {
    let mut count = 0usize;

    if let Some(bytes) = get_bytes(client, &format!("{base}/config.toml"), creds).await? {
        let remote_text = String::from_utf8_lossy(&bytes);
        let cfg_path = user_dir.join("config.toml");
        let local_key = std::fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|t| extract_local_api_key_line(&t));
        let final_text = restore_local_api_key(&remote_text, local_key.as_deref());
        write_local_with_backup(&cfg_path, final_text.as_bytes(), true)?;
        count += 1;
    }

    if let Some(bytes) = get_bytes(client, &format!("{base}/schemes/sequence.tsv"), creds).await? {
        let p = user_dir.join("schemes/sequence.tsv");
        let local = std::fs::read_to_string(&p).unwrap_or_default();
        let merged = merge_tsv_lines(&local, &String::from_utf8_lossy(&bytes));
        write_local_with_backup(&p, merged.as_bytes(), false)?;
        count += 1;
    }

    if let Some(bytes) =
        get_bytes(client, &format!("{base}/schemes/symbols.ymsym"), creds).await?
    {
        write_local_with_backup(&user_dir.join("schemes/symbols.ymsym"), &bytes, false)?;
        count += 1;
    }

    let mut names: BTreeSet<String> = local_learning_tsv_names(user_dir).into_iter().collect();
    for remote_name in list_remote_tsv(client, &format!("{base}/learning"), creds).await {
        names.insert(remote_name);
    }
    for name in names {
        if let Some(bytes) =
            get_bytes(client, &format!("{base}/learning/{name}"), creds).await?
        {
            let p = user_dir.join("learning").join(&name);
            let local = std::fs::read_to_string(&p).unwrap_or_default();
            let merged = merge_tsv_lines(&local, &String::from_utf8_lossy(&bytes));
            write_local_with_backup(&p, merged.as_bytes(), false)?;
            count += 1;
        }
    }

    mark_synced(user_dir);
    Ok(format!(
        "WebDAV 拉取完成：更新/合并 {count} 个文件（原配置已备份为 config.toml.bak）"
    ))
}

async fn sync_all(
    client: &Client,
    base: &str,
    creds: &WebDavCredentials,
    user_dir: &Path,
) -> Result<String, String> {
    ensure_remote_dir(client, base, creds).await?;
    ensure_remote_dir(client, &format!("{base}/schemes"), creds).await?;
    ensure_remote_dir(client, &format!("{base}/learning"), creds).await?;

    let mut synced = 0usize;
    let has_synced_before = user_dir.join(SYNC_MARKER_FILE).is_file();

    // 1) config.toml：新设备首次同步且远端已有配置时，优先拉取远端（保留本机 api_key 并备份 config.toml.bak），
    //    避免默认配置静默覆写云端；已同步过的设备则上传最新本机配置。
    let cfg_path = user_dir.join("config.toml");
    let local_cfg = std::fs::read_to_string(&cfg_path).ok();
    match get_bytes(client, &format!("{base}/config.toml"), creds).await? {
        Some(remote_bytes) => {
            if let Some(local_text) = local_cfg {
                if !has_synced_before {
                    let remote_text = String::from_utf8_lossy(&remote_bytes);
                    let local_key = extract_local_api_key_line(&local_text);
                    let final_text = restore_local_api_key(&remote_text, local_key.as_deref());
                    write_local_with_backup(&cfg_path, final_text.as_bytes(), true)?;
                    synced += 1;
                } else {
                    let clean = sanitize_config_for_sync(&local_text);
                    if clean.as_bytes() != remote_bytes.as_slice() {
                        put_bytes(
                            client,
                            &format!("{base}/config.toml"),
                            creds,
                            clean.into_bytes(),
                        )
                        .await?;
                        synced += 1;
                    }
                }
            } else {
                write_local_with_backup(&cfg_path, &remote_bytes, true)?;
                synced += 1;
            }
        }
        None => {
            if let Some(local_text) = local_cfg {
                let clean = sanitize_config_for_sync(&local_text);
                put_bytes(
                    client,
                    &format!("{base}/config.toml"),
                    creds,
                    clean.into_bytes(),
                )
                .await?;
                synced += 1;
            }
        }
    }

    // 2) schemes/sequence.tsv：双向合并写回本地与远端
    let seq_path = user_dir.join("schemes/sequence.tsv");
    let local_seq = std::fs::read_to_string(&seq_path).unwrap_or_default();
    let remote_seq = get_bytes(client, &format!("{base}/schemes/sequence.tsv"), creds)
        .await?
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if !local_seq.is_empty() || !remote_seq.is_empty() {
        let merged = merge_tsv_lines(&local_seq, &remote_seq);
        if merged != local_seq {
            write_local_with_backup(&seq_path, merged.as_bytes(), false)?;
        }
        if merged != remote_seq {
            put_bytes(
                client,
                &format!("{base}/schemes/sequence.tsv"),
                creds,
                merged.into_bytes(),
            )
            .await?;
        }
        synced += 1;
    }

    // 3) schemes/symbols.ymsym：首次同步且远端已有时拉取，避免覆写云端；已同步过的设备或远端缺失时上传
    let sym_path = user_dir.join("schemes/symbols.ymsym");
    let remote_sym = get_bytes(client, &format!("{base}/schemes/symbols.ymsym"), creds).await?;
    match (std::fs::read(&sym_path).ok(), remote_sym) {
        (Some(local_bytes), Some(remote_bytes)) if !has_synced_before => {
            if local_bytes != remote_bytes {
                write_local_with_backup(&sym_path, &remote_bytes, false)?;
                synced += 1;
            }
        }
        (Some(local_bytes), Some(remote_bytes)) => {
            if local_bytes != remote_bytes {
                put_bytes(
                    client,
                    &format!("{base}/schemes/symbols.ymsym"),
                    creds,
                    local_bytes,
                )
                .await?;
                synced += 1;
            }
        }
        (Some(local_bytes), None) => {
            put_bytes(
                client,
                &format!("{base}/schemes/symbols.ymsym"),
                creds,
                local_bytes,
            )
            .await?;
            synced += 1;
        }
        (None, Some(remote_bytes)) => {
            write_local_with_backup(&sym_path, &remote_bytes, false)?;
            synced += 1;
        }
        (None, None) => {}
    }

    // 4) learning/*.tsv：双端并集 + 按词条合并后同时写回本地和远端
    let mut names: BTreeSet<String> = local_learning_tsv_names(user_dir).into_iter().collect();
    for remote_name in list_remote_tsv(client, &format!("{base}/learning"), creds).await {
        names.insert(remote_name);
    }
    for name in names {
        let p = user_dir.join("learning").join(&name);
        let local = std::fs::read_to_string(&p).unwrap_or_default();
        let remote = get_bytes(client, &format!("{base}/learning/{name}"), creds)
            .await?
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        if local.is_empty() && remote.is_empty() {
            continue;
        }
        let merged = merge_tsv_lines(&local, &remote);
        if merged != local {
            write_local_with_backup(&p, merged.as_bytes(), false)?;
        }
        if merged != remote {
            put_bytes(
                client,
                &format!("{base}/learning/{name}"),
                creds,
                merged.into_bytes(),
            )
            .await?;
        }
        synced += 1;
    }

    mark_synced(user_dir);
    Ok(format!("WebDAV 双向同步完成：已同步/合并 {synced} 项"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_api_key_and_merges_tsv_union() {
        let cfg = "[general]\ntheme = \"zhiyi\"\n[predict] # cloud\nenabled = true\napi_key = \"sk-secret\"\nmodel = \"gpt\"\n";
        let clean = sanitize_config_for_sync(cfg);
        assert!(!clean.contains("sk-secret"));
        assert!(clean.contains("model = \"gpt\""));

        let inline_cfg = "predict = { enabled = true, api_key = \"sk-inline\" }\n";
        assert!(!sanitize_config_for_sync(inline_cfg).contains("sk-inline"));

        let restored = restore_local_api_key(&clean, Some("api_key = \"sk-local\""));
        assert!(restored.contains("sk-local"));

        let local = "逸码\tyima\t5\n测试\tceshi\t2\n";
        let remote = "逸码\tyima\t9\n同步\ttongbu\t3\n";
        let merged = merge_tsv_lines(local, remote);
        assert!(merged.contains("逸码\tyima\t9"));
        assert!(!merged.contains("逸码\tyima\t5"));
        assert!(merged.contains("测试\tceshi\t2"));
        assert!(merged.contains("同步\ttongbu\t3"));
    }

    #[test]
    fn extracts_propfind_tsv_filenames() {
        let xml = r#"<d:multistatus><d:response><d:href>/dav/yima/learning/custom_words.tsv</d:href></d:response><d:response><d:href>/dav/yima/learning/notes.txt</d:href></d:response></d:multistatus>"#;
        let files = extract_propfind_files(xml, ".tsv");
        assert_eq!(files, vec!["custom_words.tsv".to_owned()]);
    }
}
