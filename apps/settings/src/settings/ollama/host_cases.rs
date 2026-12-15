//! 仅环回测试：不运行真实服务或模型。

use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

#[test]
fn managed_service_cannot_probe_or_bind_a_non_loopback_address() {
    for valid in [
        "",
        "LOCALHOST:11434",
        "127.0.0.1",
        "http://[::1]:11434",
        "[::1]",
    ] {
        assert!(parse_loopback_addr(valid).is_ok(), "{valid}");
    }
    for invalid in [
        "http://",
        "https://127.0.0.1:443",
        "0.0.0.0:11434",
        "192.0.2.2:11434",
        "localhost:0",
        "127.0.0.1:11434@elsewhere",
        "[::]:11434",
        "http://localhost:11434/v1",
    ] {
        assert!(parse_loopback_addr(invalid).is_err(), "{invalid}");
    }
    assert!(same_ollama_origin("http://127.0.0.1:11434/v1", "localhost"));
    assert!(!same_ollama_origin(
        "http://127.0.0.1:11435/v1",
        "localhost"
    ));
}

fn read_request(stream: &mut TcpStream) -> (String, Vec<u8>) {
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        assert!(reader.read_line(&mut header).unwrap() > 0);
        if header == "\r\n" {
            break;
        }
        if let Some((key, value)) = header.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (first, body)
}

fn json_reply(stream: &mut TcpStream, value: &str) {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{value}",
        value.len()
    )
    .unwrap();
}

fn local_server(
    run: impl FnOnce(TcpListener) + Send + 'static,
) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = listener.local_addr().unwrap().to_string();
    (host, std::thread::spawn(move || run(listener)))
}

fn accept(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let until = Instant::now() + Duration::from_secs(4);
    loop {
        match listener.accept() {
            Ok((stream, _)) => return stream,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("local mock did not receive the request: {error}"),
        }
    }
}

#[test]
fn inference_distinguishes_reachability_list_and_fixed_probe() {
    let (host, server) = local_server(|listener| {
        let mut service = accept(&listener);
        assert!(
            read_request(&mut service)
                .0
                .starts_with("GET /api/version ")
        );
        json_reply(&mut service, r#"{"version":"0.synthetic"}"#);
        drop(service);
        let mut tags = accept(&listener);
        assert!(read_request(&mut tags).0.starts_with("GET /api/tags "));
        // JSON deliberately split in the middle of a model name.
        tags.write_all(
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n",
        )
        .unwrap();
        for bytes in [
            b"{\"models\":[{\"name\":\"mock".as_slice(),
            b":latest\"}]}".as_slice(),
        ] {
            write!(tags, "{:x}\r\n", bytes.len()).unwrap();
            tags.write_all(bytes).unwrap();
            tags.write_all(b"\r\n").unwrap();
        }
        tags.write_all(b"0\r\n\r\n").unwrap();
        drop(tags);
        let mut generate = accept(&listener);
        let (request, body) = read_request(&mut generate);
        assert!(request.starts_with("POST /api/generate "));
        let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(payload["prompt"], "Reply with OK.");
        assert_eq!(payload["model"], "mock");
        assert_eq!(payload["stream"], false);
        json_reply(&mut generate, r#"{"done":true,"response":"OK"}"#);
    });
    let mut status = Status::default();
    let owned = OwnedChild::default();
    run_operation(
        Operation::Infer,
        &owned,
        &Cancellation::default(),
        ("", &host, "mock"),
        &mut status,
        |_| {},
    )
    .unwrap();
    assert_eq!(status.reachable, Some(true));
    assert!(has_model(status.models.as_ref().unwrap(), "MOCK:latest"));
    assert_eq!(status.inference, Some(true));
    assert!(!stop_owned_child(&owned).unwrap());
    server.join().unwrap();
}

#[test]
fn unlisted_model_does_not_attempt_inference() {
    let (host, server) = local_server(|listener| {
        for (path, value) in [
            ("/api/version", r#"{"version":"0.synthetic"}"#),
            ("/api/tags", r#"{"models":[]}"#),
        ] {
            let mut stream = accept(&listener);
            assert!(
                read_request(&mut stream)
                    .0
                    .starts_with(&format!("GET {path} "))
            );
            json_reply(&mut stream, value);
        }
    });
    let mut status = Status::default();
    let error = run_operation(
        Operation::Infer,
        &OwnedChild::default(),
        &Cancellation::default(),
        ("", &host, "absent"),
        &mut status,
        |_| {},
    )
    .unwrap_err();
    assert_eq!(error, tr("ollama_runtime.not_installed"));
    assert_eq!(status.reachable, Some(true));
    assert_eq!(status.models, Some(Vec::new()));
    assert_eq!(status.inference, None);
    server.join().unwrap();
}

#[test]
fn cancellation_interrupts_an_active_loopback_response() {
    let (seen, request) = mpsc::channel();
    let (host, server) = local_server(move |listener| {
        let mut stream = accept(&listener);
        assert!(read_request(&mut stream).0.starts_with("GET /api/version "));
        seen.send(()).unwrap();
        match stream.read(&mut [0]) {
            Ok(0) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
                ) => {}
            result => panic!("cancellation did not stop loopback read: {result:?}"),
        }
    });
    let control = Arc::new(Cancellation::default());
    let worker_control = Arc::clone(&control);
    let worker = std::thread::spawn(move || read_version(&host, &worker_control));
    request.recv_timeout(Duration::from_secs(3)).unwrap();
    control.cancel();
    assert!(worker.join().unwrap().is_err());
    server.join().unwrap();
}
