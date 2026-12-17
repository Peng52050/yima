//! 仅通过环回 TCP 读 Ollama 的 JSON；拒绝非 200 响应，按协议解码分块。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use crate::i18n::tr;

use super::Cancellation;

fn protocol_error() -> String {
    tr("ollama_runtime.bad_response").to_owned()
}

fn open_response(
    host: &str,
    path: &str,
    payload: Option<&serde_json::Value>,
    control: &Cancellation,
    timeout: Duration,
) -> Result<(BufReader<TcpStream>, bool), String> {
    let (authority, mut stream) = control.connect(host, timeout)?;
    let body = payload.map(ToString::to_string);
    let method = if body.is_some() { "POST" } else { "GET" };
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n"
    )
    .map_err(|_| protocol_error())?;
    if let Some(body) = body {
        write!(
            stream,
            "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .map_err(|_| protocol_error())?;
    } else {
        stream.write_all(b"\r\n").map_err(|_| protocol_error())?;
    }
    let mut reader = BufReader::new(stream);
    let mut header = String::new();
    let n = (&mut reader)
        .take(4096)
        .read_line(&mut header)
        .map_err(|_| protocol_error())?;
    if n == 0 || !header.ends_with("\r\n") {
        return Err(protocol_error());
    }
    let status = header.split_ascii_whitespace().nth(1).unwrap_or("");
    if status != "200" {
        return Err(format!("HTTP {status}"));
    }
    let mut chunked = false;
    for _ in 0..64 {
        header.clear();
        let n = (&mut reader)
            .take(4096)
            .read_line(&mut header)
            .map_err(|_| protocol_error())?;
        if n == 0 || !header.ends_with("\r\n") {
            return Err(protocol_error());
        }
        if header == "\r\n" {
            return Ok((reader, chunked));
        }
        if let Some((key, value)) = header.split_once(':')
            && key.eq_ignore_ascii_case("transfer-encoding")
        {
            if !value.trim().eq_ignore_ascii_case("chunked") {
                return Err(protocol_error());
            }
            chunked = true;
        }
    }
    Err(protocol_error())
}

fn json_response(
    host: &str,
    path: &str,
    payload: Option<&serde_json::Value>,
    control: &Cancellation,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    let (reader, chunked) = open_response(host, path, payload, control, timeout)?;
    let mut bytes = Vec::new();
    const LIMIT: u64 = 512 * 1024;
    Body::new(reader, chunked)
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| protocol_error())?;
    if bytes.len() as u64 > LIMIT {
        return Err(protocol_error());
    }
    serde_json::from_slice(&bytes).map_err(|_| protocol_error())
}

pub(super) fn read_version(host: &str, control: &Cancellation) -> Result<(), String> {
    let value = json_response(host, "/api/version", None, control, Duration::from_secs(2))?;
    if value
        .get("version")
        .and_then(|v| v.as_str())
        .is_none_or(str::is_empty)
    {
        return Err(protocol_error());
    }
    Ok(())
}

pub(super) fn list_models(host: &str, control: &Cancellation) -> Result<Vec<String>, String> {
    let value = json_response(host, "/api/tags", None, control, Duration::from_secs(3))?;
    let models = value
        .get("models")
        .and_then(|v| v.as_array())
        .ok_or_else(protocol_error)?;
    models
        .iter()
        .map(|row| {
            row.get("name")
                .and_then(|n| n.as_str())
                .map(str::to_owned)
                .ok_or_else(protocol_error)
        })
        .collect()
}

pub(super) fn probe_inference(
    host: &str,
    model: &str,
    control: &Cancellation,
) -> Result<(), String> {
    let payload = serde_json::json!({
        "model": model, "prompt": "Reply with OK.", "stream": false, "think": false,
        "options": { "num_predict": 32, "temperature": 0 },
    });
    let value = json_response(
        host,
        "/api/generate",
        Some(&payload),
        control,
        Duration::from_secs(45),
    )?;
    if value.get("done").and_then(|v| v.as_bool()) == Some(true)
        && value
            .get("response")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty())
    {
        return Ok(());
    }
    Err(tr("ollama_runtime.inference_failed").into())
}

pub(super) fn pull_model(
    host: &str,
    model: &str,
    control: &Cancellation,
    mut on_progress: impl FnMut(String),
) -> Result<(), String> {
    let payload = serde_json::json!({ "model": model, "stream": true });
    let (reader, chunked) = open_response(
        host,
        "/api/pull",
        Some(&payload),
        control,
        Duration::from_secs(60),
    )?;
    let mut reader = BufReader::new(Body::new(reader, chunked));
    let mut line = String::new();
    loop {
        control.check()?;
        line.clear();
        let n = (&mut reader)
            .take(64 * 1024)
            .read_line(&mut line)
            .map_err(|_| protocol_error())?;
        if n == 0 {
            return Err(protocol_error());
        }
        if n == 64 * 1024 {
            return Err(protocol_error());
        }
        let value: serde_json::Value =
            serde_json::from_str(line.trim()).map_err(|_| protocol_error())?;
        if let Some(err_val) = value.get("error") {
            let detail = err_val
                .as_str()
                .map(|s| s.chars().filter(|c| !c.is_control()).take(120).collect::<String>())
                .unwrap_or_default();
            return Err(if detail.is_empty() {
                tr("ollama_runtime.pull_failed").into()
            } else {
                format!("{}: {detail}", tr("ollama_runtime.pull_failed")).into()
            });
        }
        if value.get("status").and_then(|v| v.as_str()) == Some("success") {
            return Ok(());
        }
        if let (Some(done), Some(total)) = (
            value.get("completed").and_then(|v| v.as_u64()),
            value
                .get("total")
                .and_then(|v| v.as_u64())
                .filter(|&n| n > 0),
        ) {
            let percent = ((done.min(total) as u128 * 100) / total as u128) as u64;
            on_progress(format!("{percent}%"));
        }
    }
}

/// 每块的边界和正文分开处理：Ollama 可以把任一条 JSON 分成多个 HTTP 块。
struct Body {
    reader: BufReader<TcpStream>,

    chunked: bool,

    remaining: u64,

    ended: bool,
}

impl Body {
    fn new(reader: BufReader<TcpStream>, chunked: bool) -> Self {
        Self {
            reader,
            chunked,
            remaining: 0,
            ended: false,
        }
    }
}

impl Read for Body {
    fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
        use std::io::{Error, ErrorKind};
        if !self.chunked {
            return self.reader.read(output);
        }
        if self.ended || output.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            let mut line = String::new();
            (&mut self.reader).take(256).read_line(&mut line)?;
            if !line.ends_with("\r\n") {
                return Err(Error::new(ErrorKind::InvalidData, "invalid chunk header"));
            }
            self.remaining =
                u64::from_str_radix(line.trim().split(';').next().unwrap_or(""), 16)
                    .map_err(|_| Error::new(ErrorKind::InvalidData, "invalid chunk size"))?;
            if self.remaining == 0 {
                self.ended = true;
                return Ok(0);
            }
        }
        let cap = self.remaining.min(output.len() as u64) as usize;
        let size = self.reader.read(&mut output[..cap])?;
        if size == 0 {
            return Err(Error::new(ErrorKind::UnexpectedEof, "incomplete chunk"));
        }
        self.remaining -= size as u64;
        if self.remaining == 0 {
            let mut crlf = [0u8; 2];
            self.reader.read_exact(&mut crlf)?;
            if crlf != *b"\r\n" {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "invalid chunk terminator",
                ));
            }
        }
        Ok(size)
    }
}
