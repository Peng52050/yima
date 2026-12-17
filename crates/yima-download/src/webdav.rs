//! WebDAV 云同步客户端（零新增依赖，复用 `reqwest` + `crate::http::client()`）。
//!
//! 缺省只同步明确列出的界面偏好。个人造词、词频和场景数据分别选择；不读取旧版远端配置或任意目录内容。

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use reqwest::{Client, Method, StatusCode};
use toml_edit::{DocumentMut, Item, Table, Value};
use yima_platform::{Config, WebDavConfig};

/// WebDAV 同步动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebDavAction {
    Test,
    Upload,
    Pull,
    Sync,
}

/// WebDAV 连接凭据（密码仅存在于内存与本地 `.env`，不落盘到 `config.toml`）。
#[derive(Clone)]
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
        let url = reqwest::Url::parse(trimmed).map_err(|_| "WebDAV 地址格式无效".to_owned())?;
        let loopback = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        if !(url.scheme() == "https" || url.scheme() == "http" && loopback)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.host_str().is_none()
        {
            return Err(
                "WebDAV 需使用 HTTPS；仅本机允许 HTTP，地址不得包含凭据或查询串".to_owned(),
            );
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
        _ => preferences_and_learning(action, client, base, creds, user_dir).await,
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
        .map_err(|e| format!("连接 WebDAV 失败：{}", e.without_url()))?;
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
        .map_err(|e| format!("上传失败：{}", e.without_url()))?;
    if resp.status().is_success() {
        Ok(())
    } else if matches!(
        resp.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ) {
        Err("WebDAV 认证失败：请检查用户名与密码/应用授权码".to_owned())
    } else {
        Err(format!("上传 {url} 失败（HTTP {}）", resp.status()))
    }
}

const MAX_WEBDAV_FILE_BYTES: usize = 16 * 1024 * 1024;
const SYNC_MARKER_FILE: &str = ".webdav-preferences-v1-synced";
const PREFERENCES_FILE: &str = "preferences-v1.toml";

async fn get_bytes(
    client: &Client,
    url: &str,
    creds: &WebDavCredentials,
) -> Result<Option<Vec<u8>>, String> {
    let mut resp = client
        .get(url)
        .basic_auth(creds.username.trim(), Some(creds.password.trim()))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("拉取失败：{}", e.without_url()))?;
    if resp.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if matches!(
        resp.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ) {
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
    let mut bytes = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取远端响应失败：{}", e.without_url()))?
    {
        if chunk.len() > MAX_WEBDAV_FILE_BYTES - bytes.len() {
            return Err("WebDAV 响应超过安全上限".to_owned());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Some(bytes))
}

const PREFERENCES: &[(&str, &[&str])] = &[
    (
        "general",
        &[
            "theme",
            "appearance",
            "layout",
            "page_size",
            "preedit",
            "animations",
            "compact_panel",
            "glass_backdrop",
            "glass_opacity",
            "show_tones",
            "candidate_font_size",
        ],
    ),
    ("status_bar", &["enabled", "size"]),
];

fn parse_preferences(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>()
        .map_err(|_| "偏好文件 TOML 无效，原文件未改动".to_owned())
}

fn scalar(value: &Value) -> Option<Value> {
    // 重新构造标量；不上传注释、数组、表或机器专属路径。
    if let Some(s) = value.as_str().filter(|s| s.len() <= 128) {
        Some(Value::from(s))
    } else if let Some(n) = value.as_integer() {
        Some(Value::from(n))
    } else if let Some(b) = value.as_bool() {
        Some(Value::from(b))
    } else {
        value.as_float().filter(|n| n.is_finite()).map(Value::from)
    }
}

fn copy_preferences(from: &DocumentMut, to: &mut DocumentMut) -> Result<(), String> {
    for (section, keys) in PREFERENCES {
        let Some(source) = from.get(section).and_then(Item::as_table_like) else {
            continue;
        };
        for &key in *keys {
            let Some(value) = source.get(key).and_then(Item::as_value).and_then(scalar) else {
                continue;
            };
            if to.get(section).is_none() {
                to.insert(section, Item::Table(Table::new()));
            }
            let target = to
                .get_mut(section)
                .and_then(Item::as_table_like_mut)
                .ok_or_else(|| "本机偏好分节格式无效".to_owned())?;
            target.insert(key, Item::Value(value));
        }
    }
    Ok(())
}

pub fn sanitize_config_for_sync(text: &str) -> Result<String, String> {
    let from = parse_preferences(text)?;
    let mut output = DocumentMut::new();
    copy_preferences(&from, &mut output)?;
    let result = output.to_string();
    Config::from_text(&result).map_err(|_| "可同步偏好值无效".to_owned())?;
    Ok(result)
}

fn merge_config(current: &str, remote: &str) -> Result<String, String> {
    let mut local = parse_preferences(current)?;
    copy_preferences(&parse_preferences(remote)?, &mut local)?;
    let result = local.to_string();
    Config::from_text(&result).map_err(|_| "远端偏好值无效，原文件未改动".to_owned())?;
    Ok(result)
}

fn approved_learning(config: &WebDavConfig) -> Vec<&'static str> {
    let mut paths = Vec::new();
    if config.sync_user_words {
        paths.extend(["user-words.tsv", "user-code-words.tsv", "user_words.dict.yaml"]);
    }
    if config.sync_frequency {
        paths.extend(["user.tsv", "user-english.tsv"]);
    }
    if config.sync_scenes {
        paths.extend([
            "user-ngram-dev.tsv",
            "user-ngram-chat.tsv",
            "user-ngram-doc.tsv",
        ]);
    }
    paths
}

pub(crate) fn approved_learning_files(config: &WebDavConfig, learning_dir: &Path) -> Vec<String> {
    let mut files: Vec<String> = approved_learning(config)
        .into_iter()
        .map(str::to_owned)
        .collect();
    if config.sync_user_words
        && let Ok(entries) = std::fs::read_dir(learning_dir)
    {
        let mut extra: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_owned();
                (name != "user_words.dict.yaml" && yima_core::is_user_words_yaml_name(&name))
                    .then_some(name)
            })
            .collect();
        extra.sort();
        files.extend(extra);
    }
    files
}

fn split_yaml_header(text: &str) -> (Option<&str>, &str) {
    let clean = text.strip_prefix('\u{feff}').unwrap_or(text);
    if let Some(idx) = clean.find("\n...\n") {
        let end = idx + "\n...\n".len();
        (Some(&clean[..end]), &clean[end..])
    } else if let Some(idx) = clean.find("\n...\r\n") {
        let end = idx + "\n...\r\n".len();
        (Some(&clean[..end]), &clean[end..])
    } else {
        (None, clean)
    }
}

pub fn merge_dict_yaml_lines(local: &str, remote: &str) -> String {
    let (local_hdr, local_body) = split_yaml_header(local);
    let (remote_hdr, remote_body) = split_yaml_header(remote);
    let body = merge_tsv_lines(local_body, remote_body);
    let header = local_hdr.or(remote_hdr).unwrap_or(
        "---\nname: user_words\nversion: \"1\"\nsort: by_weight\nuse_preset_vocabulary: false\n...\n",
    );
    if body.is_empty() {
        header.to_owned()
    } else if header.ends_with('\n') {
        format!("{header}{body}")
    } else {
        format!("{header}\n{body}")
    }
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
        let mut backup = path.as_os_str().to_owned();
        backup.push(".bak");
        let backup = std::path::PathBuf::from(backup);
        let before = std::fs::read(path).map_err(|_| "无法备份原文件".to_owned())?;
        yima_core::storage::write_atomic_private_strict(&backup, |w| {
            std::io::Write::write_all(w, &before)
        })
        .map_err(|_| "创建备份失败，原文件未改动".to_owned())?;
    }
    yima_core::storage::write_atomic_private_strict(path, |w| std::io::Write::write_all(w, bytes))
        .map_err(|e| format!("写入 {} 失败：{e}", path.display()))
}

fn mark_synced(user_dir: &Path) {
    let _ = yima_core::storage::write_atomic(&user_dir.join(SYNC_MARKER_FILE), |w| {
        std::io::Write::write_all(w, b"1\n")
    });
}

async fn preferences_and_learning(
    action: WebDavAction,
    client: &Client,
    base: &str,
    creds: &WebDavCredentials,
    user_dir: &Path,
) -> Result<String, String> {
    let cfg_path = user_dir.join("config.toml");
    if cfg_path.is_symlink() {
        return Err("不允许同步指向其他文件的配置".to_owned());
    }
    let local_text = match std::fs::read_to_string(&cfg_path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return Err("无法读取本机配置，未开始同步".to_owned()),
    };
    let config =
        Config::from_text(&local_text).map_err(|_| "本机配置无效，未开始同步".to_owned())?;
    let clean = sanitize_config_for_sync(&local_text)?;
    let learning_dir = user_dir.join("learning");
    let files = approved_learning_files(&config.webdav, &learning_dir);
    let writable = action != WebDavAction::Pull;
    let mut count = 0;

    if writable {
        ensure_remote_dir(client, base, creds).await?;
        if !files.is_empty() {
            ensure_remote_dir(client, &format!("{base}/learning"), creds).await?;
        }
    }
    let preferences_url = format!("{base}/{PREFERENCES_FILE}");
    let remote = if action == WebDavAction::Upload {
        None
    } else {
        get_bytes(client, &preferences_url, creds).await?
    };
    let first = !user_dir.join(SYNC_MARKER_FILE).is_file();
    match (action, remote) {
        (WebDavAction::Pull, Some(remote)) | (WebDavAction::Sync, Some(remote))
            if first || action == WebDavAction::Pull =>
        {
            let remote =
                std::str::from_utf8(&remote).map_err(|_| "远端偏好不是 UTF-8".to_owned())?;
            let merged = merge_config(&local_text, remote)?;
            if merged != local_text {
                write_local_with_backup(&cfg_path, merged.as_bytes(), true)?;
                count += 1;
            }
        }
        (WebDavAction::Pull, _) => {}
        (_, remote) if !clean.is_empty() && remote.as_deref() != Some(clean.as_bytes()) => {
            put_bytes(client, &preferences_url, creds, clean.into_bytes()).await?;
            count += 1;
        }
        _ => {}
    }

    for name in files {
        let path = user_dir.join("learning").join(&name);
        if path.is_symlink() {
            return Err("不允许同步指向其他文件的学习表".to_owned());
        }
        let local = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(_) => return Err("无法读取授权同步的学习表".to_owned()),
        };
        let url = format!("{base}/learning/{name}");
        let remote = if action == WebDavAction::Upload {
            None
        } else {
            get_bytes(client, &url, creds).await?
        };
        let remote = remote
            .as_deref()
            .map(std::str::from_utf8)
            .transpose()
            .map_err(|_| "远端学习表不是 UTF-8".to_owned())?
            .unwrap_or_default();
        let merged = if remote.is_empty() {
            local.clone()
        } else if yima_core::is_user_words_yaml_name(&name) {
            merge_dict_yaml_lines(&local, remote)
        } else {
            merge_tsv_lines(&local, remote)
        };
        if action != WebDavAction::Upload && merged != local {
            write_local_with_backup(&path, merged.as_bytes(), true)?;
            count += 1;
        }
        if writable && !merged.is_empty() && merged != remote {
            put_bytes(client, &url, creds, merged.into_bytes()).await?;
            count += 1;
        }
    }
    mark_synced(user_dir);
    Ok(format!(
        "WebDAV 完成：写入 {count} 次（仅偏好与已单独授权的数据）"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_roundtrip_ignores_secrets_and_comments_even_in_inline_or_dotted_tables() {
        let local = r#"predict = { api_key = "sk-local" }
webdav.username = "local-account"
[general] # private notes
theme = "old" # private comment
"#;
        let upload = sanitize_config_for_sync(local).unwrap();
        assert!(upload.contains("old"));
        for excluded in ["sk-local", "private", "local-account"] {
            assert!(!upload.contains(excluded));
        }
        let remote = r#"predict.api_key = "sk-remote"
general.theme = "new"
[webdav]
sync_scenes = true
"#;
        let merged = merge_config(local, remote).unwrap();
        assert!(
            merged.contains("sk-local")
                && merged.contains("local-account")
                && merged.contains("new")
        );
        assert!(!merged.contains("sk-remote") && !merged.contains("sync_scenes"));
        assert!(sanitize_config_for_sync(r#"predict = { api_key = "unclosed"#).is_err());
    }

    #[test]
    fn learning_groups_must_be_selected_independently() {
        let mut config = WebDavConfig::default();
        assert!(approved_learning(&config).is_empty());
        config.sync_user_words = true;
        assert_eq!(
            approved_learning(&config),
            [
                "user-words.tsv",
                "user-code-words.tsv",
                "user_words.dict.yaml"
            ]
        );
        config.sync_user_words = false;
        config.sync_scenes = true;
        assert_eq!(approved_learning(&config).len(), 3);
        assert!(!approved_learning(&config).contains(&"user.tsv"));
    }

    #[test]
    fn merges_tsv_union_without_deleting_words() {
        let merged = merge_tsv_lines(
            "逸码\tyima\t5\n测试\tceshi\t2\n",
            "逸码\tyima\t9\n同步\ttongbu\t3\n",
        );
        assert!(
            merged.contains("逸码\tyima\t9") && merged.contains("测试") && merged.contains("同步")
        );
    }

    #[test]
    fn sync_user_words_includes_per_scheme_yaml_and_merges_with_header() {
        let dir = std::env::temp_dir().join(format!("yima-webdav-yaml-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("user_words.yima.dict.yaml"), "---\nname: user_words\n...\n逸码\tdkje\t100\n").unwrap();
        std::fs::write(dir.join("unrelated.dict.yaml"), "foo\tbar\t1\n").unwrap();
        let mut cfg = WebDavConfig::default();
        cfg.sync_user_words = true;
        let files = approved_learning_files(&cfg, &dir);
        assert!(files.contains(&"user_words.dict.yaml".to_owned()));
        assert!(files.contains(&"user_words.yima.dict.yaml".to_owned()));
        assert!(!files.contains(&"unrelated.dict.yaml".to_owned()));
        let merged = merge_dict_yaml_lines(
            "---\nname: user_words\n...\n逸码\tdkje\t100\n",
            "---\nname: user_words\n...\n新词\txici\t100\n",
        );
        assert!(merged.starts_with("---\nname: user_words\n...\n"));
        assert!(merged.contains("逸码\tdkje\t100"));
        assert!(merged.contains("新词\txici\t100"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
