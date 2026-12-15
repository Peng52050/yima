//! 便携 Ollama：窗口只更新状态；后台持有子进程句柄和可取消的环回请求。

use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bamboo_slip::Waker;

use crate::i18n::tr;

mod http;
use http::{list_models, probe_inference, pull_model, read_version};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Default)]
struct Cancellation {
    cancelled: AtomicBool,

    socket: Mutex<Option<TcpStream>>,
}

impl Cancellation {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Ok(socket) = self.socket.lock()
            && let Some(socket) = socket.as_ref()
        {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }

    fn check(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::Acquire) {
            Err(tr("ollama_runtime.cancelled").into())
        } else {
            Ok(())
        }
    }

    fn connect(&self, host: &str, timeout: Duration) -> Result<(String, TcpStream), String> {
        self.check()?;
        let (authority, addr) = parse_loopback_addr(host)?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_millis(400))
            .map_err(|_| tr("ollama_runtime.unreachable").to_owned())?;
        let mut socket = self
            .socket
            .lock()
            .map_err(|_| tr("ollama_runtime.failed").to_owned())?;
        self.check()?;
        *socket = Some(
            stream
                .try_clone()
                .map_err(|_| tr("ollama_runtime.failed").to_owned())?,
        );
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|_| tr("ollama_runtime.failed").to_owned())?;
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .map_err(|_| tr("ollama_runtime.failed").to_owned())?;
        Ok((authority, stream))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Start,
    Stop,
    Refresh,
    Pull,
    Infer,
}

#[derive(Default)]
struct Status {
    reachable: Option<bool>,

    models: Option<Vec<String>>,

    inference: Option<bool>,
}

enum Update {
    Progress(String),
    Finished(Status, String),
}

struct Job {
    host: String,

    model: String,

    control: Arc<Cancellation>,

    updates: Receiver<Update>,
}

type OwnedChild = Arc<Mutex<Option<Child>>>;

#[derive(Default)]
pub struct OllamaManager {
    child: OwnedChild,

    job: Option<Job>,

    host: String,

    model: String,

    status: Status,

    progress: Option<String>,
}

impl Drop for OllamaManager {
    fn drop(&mut self) {
        self.cancel();
        let child = Arc::clone(&self.child);
        let _ = std::thread::Builder::new()
            .name("yima-ollama-stop".into())
            .spawn(move || {
                let _ = stop_owned_child(&child);
            });
    }
}

impl OllamaManager {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn owns_child(&self) -> bool {
        self.child.try_lock().is_ok_and(|slot| slot.is_some())
    }

    pub fn pull_progress(&self) -> Option<&str> {
        self.progress.as_deref()
    }

    pub fn status(&self, host: &str, model: &str) -> (Option<bool>, Option<bool>, Option<bool>) {
        if self.host != host {
            return (None, None, None);
        }
        let installed = self
            .status
            .models
            .as_ref()
            .map(|models| has_model(models, model));
        let inference = if self.model == model {
            self.status.inference
        } else {
            None
        };
        (self.status.reachable, installed, inference)
    }

    pub fn cancel(&mut self) {
        if let Some(job) = &self.job {
            job.control.cancel();
        }
    }

    pub fn begin(
        &mut self,
        operation: Operation,
        portable_dir: &str,
        host: &str,
        model: &str,
        waker: Option<Waker>,
    ) -> Result<String, String> {
        if self.busy() {
            return Err(tr("ollama_runtime.busy").into());
        }
        if operation != Operation::Stop {
            parse_loopback_addr(host)?;
        }
        if matches!(operation, Operation::Pull | Operation::Infer) && model.trim().is_empty() {
            return Err(tr("ollama_runtime.model_required").into());
        }
        let (tx, updates) = mpsc::channel();
        let worker_child = Arc::clone(&self.child);
        let control = Arc::new(Cancellation::default());
        let worker_control = Arc::clone(&control);
        let host = host.to_owned();
        let model = model.trim().to_owned();
        let options = (portable_dir.to_owned(), host.clone(), model.clone());
        std::thread::Builder::new()
            .name("yima-ollama".into())
            .spawn(move || {
                let (dir, host, model) = options;
                let mut status = Status::default();
                let notify = |update| {
                    let _ = tx.send(update);
                    if let Some(w) = &waker {
                        w.wake();
                    }
                };
                let result = run_operation(
                    operation,
                    &worker_child,
                    &worker_control,
                    (&dir, &host, &model),
                    &mut status,
                    |progress| notify(Update::Progress(progress)),
                );
                let message = match worker_control.check().and(result) {
                    Ok(message) | Err(message) => message,
                };
                notify(Update::Finished(status, message));
            })
            .map_err(|_| tr("ollama_runtime.failed").to_owned())?;
        self.job = Some(Job {
            host,
            model,
            control,
            updates,
        });
        self.progress = None;
        Ok(tr("ollama_runtime.working").into())
    }

    pub fn poll(&mut self, host: &str, model: &str) -> Option<String> {
        let job = self.job.as_ref()?;
        if job.host != host || job.model != model.trim() {
            job.control.cancel();
        }
        loop {
            match job.updates.try_recv() {
                Ok(Update::Progress(value)) => self.progress = Some(value),
                Ok(Update::Finished(status, message)) => {
                    let outcome = job.control.check();
                    if job.host == host && job.model == model.trim() && outcome.is_ok() {
                        self.host = job.host.clone();
                        self.model = job.model.clone();
                        self.status = status;
                    }
                    self.progress = None;
                    self.job = None;
                    return Some(outcome.err().unwrap_or(message));
                }
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.progress = None;
                    self.job = None;
                    return Some(tr("ollama_runtime.failed").into());
                }
            }
        }
    }
}

fn stop_owned_child(child: &OwnedChild) -> std::io::Result<bool> {
    let mut slot = child
        .lock()
        .map_err(|_| std::io::Error::other("child state unavailable"))?;
    let Some(child) = slot.as_mut() else {
        return Ok(false);
    };
    if child.try_wait()?.is_none() {
        child.kill()?;
        child.wait()?;
    }
    *slot = None;
    Ok(true)
}

fn start_child(
    child: &OwnedChild,
    control: &Cancellation,
    portable_dir: &str,
    host: &str,
) -> Result<bool, String> {
    control.check()?;
    if read_version(host, control).is_ok() {
        return Ok(false);
    }
    let (authority, _) = parse_loopback_addr(host)?;
    let mut slot = child
        .lock()
        .map_err(|_| tr("ollama_runtime.failed").to_owned())?;
    if let Some(current) = slot.as_mut()
        && current
            .try_wait()
            .map_err(|_| tr("ollama_runtime.failed").to_owned())?
            .is_none()
    {
        return Ok(false);
    }
    control.check()?;
    let bin = resolve_ollama_bin(portable_dir)
        .ok_or_else(|| tr("ollama_runtime.binary_missing").to_owned())?;
    let mut cmd = Command::new(&bin);
    cmd.arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.env("OLLAMA_HOST", authority);
    let trimmed_dir = portable_dir.trim();
    if !trimmed_dir.is_empty() {
        let root = Path::new(trimmed_dir)
            .canonicalize()
            .map_err(|_| tr("ollama_runtime.failed").to_owned())?;
        let models_dir = root.join("models");
        std::fs::create_dir_all(&models_dir).map_err(|_| tr("ollama_runtime.failed").to_owned())?;
        cmd.current_dir(&root);
        cmd.env("OLLAMA_MODELS", &models_dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    *slot = Some(
        cmd.spawn()
            .map_err(|_| tr("ollama_runtime.failed").to_owned())?,
    );
    Ok(true)
}

fn wait_for_service(host: &str, control: &Cancellation) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        control.check()?;
        if read_version(host, control).is_ok() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(tr("ollama_runtime.unreachable").into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn run_operation(
    operation: Operation,
    child: &OwnedChild,
    control: &Cancellation,
    (portable_dir, host, model): (&str, &str, &str),
    status: &mut Status,
    on_progress: impl FnMut(String),
) -> Result<String, String> {
    if operation == Operation::Stop {
        return Ok(tr(match stop_owned_child(child) {
            Ok(true) => "ollama_runtime.stopped",
            Ok(false) => "ollama_runtime.disconnected",
            Err(_) => "ollama_runtime.stop_failed",
        })
        .into());
    }
    let ran = if matches!(operation, Operation::Start | Operation::Pull) {
        let owned_for_job = start_child(child, control, portable_dir, host)?;
        let result = wait_for_service(host, control);
        if owned_for_job && control.check().is_err() {
            let _ = stop_owned_child(child);
        }
        result
    } else {
        read_version(host, control)
    };
    status.reachable = Some(ran.is_ok());
    ran?;
    if operation == Operation::Pull {
        pull_model(host, model, control, on_progress)?;
    }
    let models = list_models(host, control)?;
    let installed = has_model(&models, model);
    status.models = Some(models);
    if operation == Operation::Infer && installed {
        let result = probe_inference(host, model, control);
        status.inference = Some(result.is_ok());
        result?;
    }
    if matches!(operation, Operation::Infer | Operation::Pull) && !installed {
        return Err(tr("ollama_runtime.not_installed").into());
    }
    Ok(tr(match operation {
        Operation::Pull => "ollama_runtime.downloaded",
        Operation::Infer => "ollama_runtime.inference_ok",
        _ => "ollama_runtime.reachable",
    })
    .into())
}
pub fn same_ollama_origin(base_url: &str, configured: &str) -> bool {
    let Some(origin) = base_url.strip_suffix("/v1") else {
        return false;
    };
    parse_loopback_addr(origin)
        .ok()
        .zip(parse_loopback_addr(configured).ok())
        .is_some_and(|((_, left), (_, right))| left == right)
}

/// 查找便携目录或系统 PATH 中的 `ollama` 可执行文件。
pub fn resolve_ollama_bin(portable_dir: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        "ollama.exe"
    } else {
        "ollama"
    };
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
    let trimmed = host.trim();
    let authority = trimmed.strip_prefix("http://").unwrap_or(trimmed);
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    if authority.contains(['/', '?', '#', '@']) {
        return None;
    }
    if authority.is_empty() {
        return None;
    }
    if authority.contains(':') && !authority.ends_with(']') {
        Some(authority.to_owned())
    } else {
        Some(format!("{authority}:11434"))
    }
}

fn parse_loopback_addr(host: &str) -> Result<(String, SocketAddr), String> {
    let authority = if host.trim().is_empty() {
        "127.0.0.1:11434".to_owned()
    } else {
        host_port_str(host).ok_or_else(|| tr("ollama_runtime.loopback_required").to_owned())?
    };
    let normalized = match authority.split_once(':') {
        Some((name, port)) if name.eq_ignore_ascii_case("localhost") => format!("127.0.0.1:{port}"),
        _ => authority,
    };
    let addr: SocketAddr = normalized
        .parse()
        .map_err(|_| tr("ollama_runtime.loopback_required").to_owned())?;
    if !addr.ip().is_loopback() || addr.port() == 0 {
        return Err(tr("ollama_runtime.loopback_required").to_owned());
    }
    Ok((addr.to_string(), addr))
}

fn has_model(models: &[String], model: &str) -> bool {
    let want = normalize_model_tag(model);
    models.iter().any(|name| normalize_model_tag(name) == want)
}

#[cfg(test)]
#[path = "host_cases.rs"]
mod host_tests;
