//! 本地便携 Ollama / `llama-server` 服务管理与模型流式拉取校验。
//!
//! 1. Windows 启动子进程强制设置 `CREATE_NO_WINDOW`（`0x0800_0000`）+ `Stdio::null()`，绝不弹出黑色控制台窗口；
//! 2. 指定便携目录时自动将 `OLLAMA_MODELS` 指向 `<dir>/models`，模型与程序完全便携；
//! 3. 模型下载走 Ollama 原生 `POST /api/pull` 流式进度，并在完成后通过 `GET /api/tags` 校验模型确实可用。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bamboo_slip::Waker;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Default)]
struct PullState {
    running: bool,
    progress: Option<String>,
    finished: Option<String>,
}

/// 设置窗口持有的本地 Ollama 服务与模型拉取状态。
pub struct OllamaManager {
    child: Option<Child>,
    running: bool,
    installed_models: Vec<String>,
    pull: Arc<Mutex<PullState>>,
}

impl Default for OllamaManager {
    fn default() -> Self {
        Self {
            child: None,
            running: false,
            installed_models: Vec::new(),
            pull: Arc::new(Mutex::new(PullState::default())),
        }
    }
}

impl Drop for OllamaManager {
    fn drop(&mut self) {
        self.stop_managed_child();
    }
}

impl OllamaManager {
    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn pulling(&self) -> bool {
        self.pull.lock().is_ok_and(|s| s.running)
    }

    pub fn pull_progress(&self) -> Option<String> {
        self.pull.lock().ok().and_then(|s| s.progress.clone())
    }

    pub fn has_model(&self, model: &str) -> bool {
        let want = normalize_model_tag(model);
        self.installed_models
            .iter()
            .any(|m| normalize_model_tag(m) == want)
    }

    /// 刷新服务存活状态与已安装模型列表。
    pub fn refresh(&mut self, host: &str) {
        if let Some(child) = self.child.as_mut()
            && let Ok(Some(_)) = child.try_wait()
        {
            self.child = None;
        }
        match list_models(host) {
            Ok(models) => {
                self.running = true;
                self.installed_models = models;
            }
            Err(_) => {
                self.running = false;
                self.installed_models.clear();
            }
        }
    }

    /// 轮询后台拉取线程结果（由 `Settings::wake()` 调用）。
    pub fn poll_pull(&mut self, host: &str) -> Option<String> {
        let finished = self.pull.lock().ok()?.finished.take()?;
        self.refresh(host);
        Some(finished)
    }

    /// 启动便携版（或系统 PATH）Ollama 服务，彻底无黑色弹窗。
    pub fn start(&mut self, portable_dir: &str, host: &str) -> Result<String, String> {
        self.refresh(host);
        if self.running {
            return Ok("Ollama 服务已在运行中".to_owned());
        }
        let bin = resolve_ollama_bin(portable_dir).ok_or_else(|| {
            if portable_dir.trim().is_empty() {
                "未找到 ollama 可执行文件，请选择便携版 Ollama 文件夹或先将其加入 PATH".to_owned()
            } else {
                format!(
                    "在指定目录中未找到 ollama.exe：{}",
                    portable_dir.trim()
                )
            }
        })?;
        let mut cmd = Command::new(&bin);
        cmd.arg("serve")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(addr) = host_port_str(host) {
            cmd.env("OLLAMA_HOST", addr);
        }
        let trimmed_dir = portable_dir.trim();
        if !trimmed_dir.is_empty() {
            let models_dir = Path::new(trimmed_dir).join("models");
            let _ = std::fs::create_dir_all(&models_dir);
            cmd.current_dir(trimmed_dir);
            cmd.env("OLLAMA_MODELS", &models_dir);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let child = cmd
            .spawn()
            .map_err(|e| format!("启动 Ollama 失败（{}）：{e}", bin.display()))?;
        self.child = Some(child);

        // 等待环回端口就绪（最多 4 秒）
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            if list_models(host).is_ok() {
                self.refresh(host);
                return Ok(format!("已静默启动 Ollama 服务（{}）", bin.display()));
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        self.refresh(host);
        if self.running {
            Ok(format!("已静默启动 Ollama 服务（{}）", bin.display()))
        } else {
            Ok(format!(
                "已后台拉起 {}，服务正在初始化中（稍候点刷新状态）",
                bin.display()
            ))
        }
    }

    /// 停止本地 Ollama 服务。
    pub fn stop(&mut self, host: &str) -> String {
        let stopped_managed = self.stop_managed_child();
        #[cfg(windows)]
        if !stopped_managed && list_models(host).is_ok() {
            use std::os::windows::process::CommandExt;
            let _ = Command::new("taskkill")
                .args(["/IM", "ollama.exe", "/F"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            std::thread::sleep(Duration::from_millis(200));
        }
        self.refresh(host);
        if self.running {
            "检测到外部 Ollama 仍在运行，请从系统托盘退出".to_owned()
        } else {
            "已关闭本地 Ollama 服务".to_owned()
        }
    }

    fn stop_managed_child(&mut self) -> bool {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
            return true;
        }
        false
    }

    /// 后台拉取指定模型并在完成后通过 `/api/tags` 校验模型确实可用。
    pub fn start_pull(
        &mut self,
        portable_dir: &str,
        host: &str,
        model: &str,
        waker: Option<Waker>,
    ) -> Result<String, String> {
        let model = model.trim().to_owned();
        if model.is_empty() {
            return Err("请先填写要下载的模型名称（例如 qwen3:0.6b）".to_owned());
        }
        if self.pulling() {
            return Err("正在下载模型中，请稍候…".to_owned());
        }
        if !self.running {
            self.start(portable_dir, host)?;
        }
        let host = host.to_owned();
        let state = Arc::clone(&self.pull);
        if let Ok(mut guard) = state.lock() {
            guard.running = true;
            guard.progress = Some(format!("正在连接 Ollama 拉取 {model}…"));
            guard.finished = None;
        }
        let model_for_thread = model.clone();
        std::thread::spawn(move || {
            let outcome = pull_and_verify(&host, &model_for_thread, |msg| {
                if let Ok(mut guard) = state.lock() {
                    guard.progress = Some(msg);
                }
                if let Some(w) = &waker {
                    w.wake();
                }
            });
            if let Ok(mut guard) = state.lock() {
                guard.running = false;
                guard.progress = None;
                guard.finished = Some(match outcome {
                    Ok(ok) => ok,
                    Err(err) => err,
                });
            }
            if let Some(w) = &waker {
                w.wake();
            }
        });
        Ok(format!("已开始下载模型 {model}，完成后自动校验可用性…"))
    }
}

/// 查找便携目录或系统 PATH 中的 `ollama` 可执行文件。
pub fn resolve_ollama_bin(portable_dir: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "ollama.exe" } else { "ollama" };
    let trimmed = portable_dir.trim();
    if !trimmed.is_empty() {
        let root = Path::new(trimmed);
        for candidate in [root.join(exe), root.join("bin").join(exe)] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        return None;
    }
    // 回退扫描 PATH
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(exe);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn normalize_model_tag(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    if lower.contains(':') {
        lower
    } else {
        format!("{lower}:latest")
    }
}

fn host_port_str(host: &str) -> Option<String> {
    let stripped = host
        .trim()
        .strip_prefix("http://")
        .or_else(|| host.trim().strip_prefix("https://"))
        .unwrap_or(host.trim());
    let authority = stripped.split('/').next()?.trim();
    if authority.is_empty() {
        return None;
    }
    if authority.contains(':') {
        Some(authority.to_owned())
    } else {
        Some(format!("{authority}:11434"))
    }
}

fn parse_loopback_addr(host: &str) -> Result<(String, SocketAddr), String> {
    let authority = host_port_str(host).unwrap_or_else(|| "127.0.0.1:11434".to_owned());
    let normalized = authority.replace("localhost:", "127.0.0.1:");
    let addr: SocketAddr = normalized
        .parse()
        .map_err(|_| format!("无效的本地 Ollama 地址：{authority}"))?;
    Ok((authority, addr))
}

/// 查询 `GET /api/tags` 返回已安装模型名列表（同时用于探测服务存活）。
pub fn list_models(host: &str) -> Result<Vec<String>, String> {
    let (authority, addr) = parse_loopback_addr(host)?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(350))
        .map_err(|e| format!("无法连接 Ollama（{authority}）：{e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let req = format!(
        "GET /api/tags HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("发送请求失败：{e}"))?;
    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| format!("读取响应失败：{e}"))?;
    let (_, body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| "Ollama HTTP 响应格式无效".to_owned())?;
    let json_text = decode_chunked_if_needed(body);
    let parsed: serde_json::Value =
        serde_json::from_str(&json_text).map_err(|e| format!("解析 /api/tags 失败：{e}"))?;
    let models = parsed
        .get("models")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("name").and_then(|n| n.as_str()).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    Ok(models)
}

fn decode_chunked_if_needed(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.starts_with('{') {
        return trimmed.to_owned();
    }
    let mut out = String::new();
    for line in trimmed.lines() {
        let l = line.trim();
        if l.starts_with('{') {
            out.push_str(l);
        }
    }
    if out.is_empty() {
        trimmed.to_owned()
    } else {
        out
    }
}

/// 调用 `POST /api/pull` 流式拉取模型，并在结束后用 `GET /api/tags` 确认模型已就绪。
fn pull_and_verify(
    host: &str,
    model: &str,
    mut on_progress: impl FnMut(String),
) -> Result<String, String> {
    let (authority, addr) = parse_loopback_addr(host)?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .map_err(|e| format!("无法连接本地 Ollama（{authority}）：{e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(600)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let payload = serde_json::json!({ "name": model, "stream": true }).to_string();
    let req = format!(
        "POST /api/pull HTTP/1.1\r\nHost: {authority}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("发送拉取请求失败：{e}"))?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .map_err(|e| format!("读取响应头失败：{e}"))?;
    if !status_line.contains(" 200 ") {
        return Err(format!("Ollama 拉取返回异常状态：{}", status_line.trim()));
    }
    // 跳过 HTTP headers
    loop {
        let mut h = String::new();
        let n = reader
            .read_line(&mut h)
            .map_err(|e| format!("读取响应头失败：{e}"))?;
        if n == 0 || h == "\r\n" || h == "\n" {
            break;
        }
    }
    let mut saw_success = false;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("读取下载进度失败：{e}"))?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if let Some(err) = val.get("error").and_then(|e| e.as_str()) {
                return Err(format!("模型下载失败：{err}"));
            }
            if let Some(status) = val.get("status").and_then(|s| s.as_str()) {
                if status.eq_ignore_ascii_case("success") {
                    saw_success = true;
                }
                let progress = match (
                    val.get("completed").and_then(|v| v.as_u64()),
                    val.get("total").and_then(|v| v.as_u64()),
                ) {
                    (Some(done), Some(total)) if total > 0 => {
                        let pct = (done as f64 / total as f64 * 100.0).min(100.0);
                        format!("{model}：{status}（{pct:.0}%）")
                    }
                    _ => format!("{model}：{status}"),
                };
                on_progress(progress);
            }
        }
    }

    // 最终可用性校验：调用 /api/tags 核对模型确实注册在本地模型库中
    let models = list_models(host)?;
    let want = normalize_model_tag(model);
    if models.iter().any(|m| normalize_model_tag(m) == want) {
        Ok(format!("模型 {model} 已下载并通过可用性校验（已就绪）"))
    } else if saw_success {
        Ok(format!("模型 {model} 拉取完成（请刷新确认列表）"))
    } else {
        Err(format!("模型 {model} 未通过可用性校验，请检查模型名或网络后重试"))
    }
}
