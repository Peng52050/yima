//! 验证抓取拒绝错误响应，并在解析前检查签名。服务器只监听回环地址。

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};

use super::{MAX_INDEX_BYTES, Payload, download, fetch_from};
use crate::{UpdateError, index::signature};

const VALID: &str = r#"{"schema_version":1,"releases":[]}"#;

fn serve(responses: Vec<Vec<u8>>) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let thread = std::thread::spawn(move || {
        for body in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut incoming = BufReader::new(&stream);
            loop {
                let mut header = String::new();
                let count = incoming.read_line(&mut header).unwrap();
                if count == 0 || header == "\r\n" {
                    break;
                }
            }
            drop(incoming);
            let _ = stream.write_all(&body);
        }
    });
    (format!("http://{address}/releases.json"), thread)
}

fn response(status: &str, mime: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len(),
    )
    .into_bytes()
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(super::TIMEOUT)
        .build()
        .unwrap()
}

#[test]
fn rejects_html_even_on_200_and_partial_json() {
    for (status, mime, status_error) in [
        ("200 OK", "text/html", false),
        ("206 Partial Content", "application/json", true),
    ] {
        let (url, join) = serve(vec![response(status, mime, VALID)]);
        let result = runtime().block_on(download(&client(), &url, Payload::Index));
        match result {
            Err(UpdateError::UnexpectedStatus(_)) if status_error => {}
            Err(UpdateError::UnexpectedContentType) if !status_error => {}
            other => panic!("unexpected result {other:?}"),
        }
        join.join().unwrap();
    }
}

#[test]
fn rejects_oversize_chunked_body_without_length() {
    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
    let bytes = MAX_INDEX_BYTES + 1;
    raw.extend_from_slice(format!("{bytes:x}\r\n").as_bytes());
    raw.extend(std::iter::repeat_n(b'a', bytes));
    raw.extend_from_slice(b"\r\n0\r\n\r\n");
    let (url, join) = serve(vec![raw]);
    assert!(matches!(
        runtime().block_on(download(&client(), &url, Payload::Index)),
        Err(UpdateError::TooLarge(MAX_INDEX_BYTES))
    ));
    join.join().unwrap();
}

#[test]
fn cached_bytes_are_exact_and_tampered_index_is_rejected() {
    let key = SigningKey::from_bytes(&[17u8; 32]);
    let public = STANDARD.encode(key.verifying_key().to_bytes());
    let sig = STANDARD.encode(key.sign(VALID.as_bytes()).to_bytes());
    let verify = |bytes: &[u8], sig: &str| signature::verify_with(&[public.as_str()], bytes, sig);
    for (received, good) in [(VALID.to_owned(), true), (format!("{VALID} "), false)] {
        let (url, join) = serve(vec![
            response("200 OK", "application/json; charset=utf-8", &received),
            response("200 OK", "application/octet-stream", &format!("{sig}\n")),
        ]);
        let result = runtime().block_on(fetch_from(&client(), &url, verify));
        if good {
            let (_, cache) = result.unwrap();
            assert_eq!(cache, format!("{sig}\n{VALID}").as_bytes());
        } else {
            assert!(matches!(result, Err(UpdateError::UntrustedSignature)));
        }
        join.join().unwrap();
    }
}
