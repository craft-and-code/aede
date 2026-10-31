use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
};
fn serve(status: &str, body: &[u8]) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nLocation: http://127.0.0.1:1/never-follow\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let body = body.to_vec();
    let thread = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut data = [0; 4096];
        assert!(socket.read(&mut data).unwrap() > 0);
        socket.write_all(response.as_bytes()).unwrap();
        let _ = socket.write_all(&body);
    });
    (format!("http://{address}/fixture"), thread)
}
fn client() -> Network {
    Network {
        agent: ureq::Agent::config_builder()
            .https_only(false)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(3)))
            .build()
            .into(),
    }
}
#[test]
fn status_errors_and_redirects_do_not_follow_or_publish_other_sources() {
    for status in ["302 Found", "429 Too Many Requests", "503 Unavailable"] {
        let (url, server) = serve(status, b"ignored");
        assert!(client().read(&url, 32).unwrap_err().contains(&status[..3]));
        server.join().unwrap();
    }
    let mut network = Network::new();
    for url in [
        "http://127.0.0.1:1/x",
        "https://example.invalid/data",
        "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/master/results/INDEX.md",
    ] {
        assert!(
            network
                .get(url, 32)
                .unwrap_err()
                .contains("reviewed immutable")
        );
    }
}
#[test]
fn response_limits_apply_even_when_the_server_body_is_successful() {
    let (url, server) = serve("200 OK", b"12345678");
    assert_eq!(client().read(&url, 8).unwrap(), b"12345678");
    server.join().unwrap();
    let (url, server) = serve("200 OK", b"123456789");
    assert!(client().read(&url, 8).is_err());
    server.join().unwrap();
}
