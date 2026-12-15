//! 用环回 HTTP 服务验证连接测试的固定请求、错误收敛与取消。

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::ConnectionTest;
use crate::{PredictConfig, PredictError};

fn mock(serve: impl FnOnce(TcpStream) + Send + 'static) -> (PredictConfig, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let config = PredictConfig {
        base_url: format!("http://{}/v1", listener.local_addr().unwrap()),
        model: "mock-model".into(),
        reasoning_effort: String::new(),
        api_key: Some("synthetic-key".into()),
        timeout_ms: 2_000,
        ..Default::default()
    };
    let handle = thread::spawn(move || {
        let expires = Instant::now() + Duration::from_secs(4);
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < expires =>
                {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("mock did not receive connection: {error}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        serve(stream);
    });
    (config, handle)
}

fn read_request(stream: &mut TcpStream) -> serde_json::Value {
    let mut reader = BufReader::new(stream);
    let mut start = String::new();
    reader.read_line(&mut start).unwrap();
    assert!(start.starts_with("POST /v1/chat/completions "));
    let mut length = None;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = Some(value.trim().parse::<usize>().unwrap());
        }
    }
    let mut body = vec![0; length.unwrap()];
    reader.read_exact(&mut body).unwrap();
    serde_json::from_slice(&body).unwrap()
}

fn assert_connection_ended(stream: &mut TcpStream) {
    match stream.read(&mut [0]) {
        Ok(0) => {}
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
            ) => {}
        result => panic!("connection did not close: {result:?}"),
    }
}

fn reply(mut stream: TcpStream, status: &str, body: &str) {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}

#[test]
fn uses_fixed_payload_and_notifies_only_when_result_is_ready() {
    let (config, server) = mock(|mut stream| {
        let body = read_request(&mut stream);
        assert_eq!(body["model"], "mock-model");
        assert_eq!(body["messages"].as_array().unwrap().len(), 2);
        assert_eq!(body["messages"][0]["content"], "你是输入法的连通性测试。");
        assert_eq!(
            body["messages"][1]["content"],
            "回复 JSON 对象 {\"ok\": true}，不要别的内容。"
        );
        reply(
            stream,
            "200 OK",
            r#"{"id":"test","object":"chat.completion","created":0,"model":"mock-model","choices":[{"index":0,"message":{"role":"assistant","content":"{\"ok\":true}"},"finish_reason":"stop"}]}"#,
        );
    });
    let (ready, notification) = mpsc::channel();
    let test =
        ConnectionTest::start_with_notify(&config, None, move || ready.send(()).unwrap()).unwrap();
    notification.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(test.poll().unwrap().unwrap().elapsed < Duration::from_secs(3));
    assert!(test.poll().is_none());
    server.join().unwrap();
}

#[test]
fn missing_remote_key_does_not_start_worker() {
    let config = PredictConfig {
        base_url: "https://example.invalid/v1".into(),
        api_key: None,
        api_key_env: "".into(),
        ..Default::default()
    };
    assert!(matches!(
        ConnectionTest::start(&config),
        Err(PredictError::MissingApiKey(_))
    ));
}

#[test]
fn provider_error_text_is_not_returned() {
    let (config, server) = mock(|mut stream| {
        read_request(&mut stream);
        reply(
            stream,
            "401 Unauthorized",
            r#"{"error":{"message":"synthetic-key must not be echoed","type":"test_error"}}"#,
        );
    });
    assert!(matches!(
        ConnectionTest::start(&config).unwrap().wait(),
        Err(PredictError::ConnectionUnavailable)
    ));
    server.join().unwrap();
}

#[test]
fn disconnect_is_not_reported_as_success() {
    let (config, server) = mock(|mut stream| {
        read_request(&mut stream);
    });
    assert!(matches!(
        ConnectionTest::start(&config).unwrap().wait(),
        Err(PredictError::ConnectionUnavailable | PredictError::Timeout(_))
    ));
    server.join().unwrap();
}

#[test]
fn timeout_while_server_is_silent() {
    let (mut config, server) = mock(|mut stream| {
        read_request(&mut stream);
        assert_connection_ended(&mut stream);
    });
    config.timeout_ms = 500;
    assert!(matches!(
        ConnectionTest::start(&config).unwrap().wait(),
        Err(PredictError::Timeout(500))
    ));
    server.join().unwrap();
}

#[test]
fn dropping_test_closes_request_without_notifying_closed_window() {
    let (received, request) = mpsc::channel();
    let (mut config, server) = mock(move |mut stream| {
        read_request(&mut stream);
        received.send(()).unwrap();
        assert_connection_ended(&mut stream);
    });
    config.timeout_ms = 10_000;
    let (ready, notification) = mpsc::channel();
    let test =
        ConnectionTest::start_with_notify(&config, None, move || ready.send(()).unwrap()).unwrap();
    request.recv_timeout(Duration::from_secs(3)).unwrap();
    drop(test);
    assert_eq!(
        notification.recv_timeout(Duration::from_secs(3)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    server.join().unwrap();
}

#[test]
fn probe_does_not_follow_redirect_even_to_another_loopback_service() {
    let destination = TcpListener::bind("127.0.0.1:0").unwrap();
    destination.set_nonblocking(true).unwrap();
    let redirect = destination.local_addr().unwrap();
    let (config, server) = mock(move |mut stream| {
        read_request(&mut stream);
        write!(
            stream,
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{redirect}/capture\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
    });
    assert!(ConnectionTest::start(&config).unwrap().wait().is_err());
    assert!(
        matches!(destination.accept(), Err(error) if error.kind() == io::ErrorKind::WouldBlock)
    );
    server.join().unwrap();
}
