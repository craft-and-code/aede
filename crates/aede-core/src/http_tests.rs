use super::*;

#[test]
fn the_decoded_response_is_bounded_before_its_remaining_bytes_are_read() {
    let mut decoded = std::io::Cursor::new(vec![b'x'; 1024]);
    assert_eq!(read_limited(&mut decoded, 16), Err(Error::BodyTooLarge(16)));
    assert_eq!(
        decoded.position(),
        17,
        "one byte beyond the limit is enough"
    );
}

#[test]
fn artwork_between_ten_and_thirty_two_mib_is_downloaded() {
    let bytes = vec![0xFF; 10 * 1024 * 1024 + 1];
    let mut body = ureq::Body::builder().data(bytes.clone());
    assert_eq!(read_bytes_body(&mut body).expect("below our limit"), bytes);
}

#[test]
fn the_body_limit_accepts_its_boundary_and_refuses_larger_unknown_length_streams() {
    use std::io::Read;
    let mut exact = ureq::Body::builder().reader(std::io::repeat(b'x').take(MAX_BODY));
    assert_eq!(
        read_bytes_body(&mut exact).expect("at the limit").len() as u64,
        MAX_BODY
    );
    let mut oversized = ureq::Body::builder().reader(std::io::repeat(b'x'));
    assert_eq!(
        read_bytes_body(&mut oversized),
        Err(Error::BodyTooLarge(MAX_BODY))
    );
}

#[test]
fn an_invalid_utf8_json_answer_is_refused_without_replacing_the_source_text() {
    let mut body = ureq::Body::builder()
        .mime_type("text/plain")
        .data(b"{\"name\":\"Bj\xFFrk\"}".to_vec());
    assert!(read_json_body(&mut body).is_err());
}

#[test]
fn the_user_agent_carries_a_way_to_reach_us() {
    // The format MusicBrainz documents. A generic one is throttled as part
    // of a shared pool, so getting this wrong is not a cosmetic mistake.
    let agent = Client::identify("aede", "0.3.0", "https://example.org/aede");
    assert_eq!(agent, "aede/0.3.0 ( https://example.org/aede )");
}

#[test]
fn the_second_request_waits_for_its_turn() {
    // No network involved: the throttle is a clock, and a clock can be
    // tested. This is the one part of the client that has to be right on
    // the first run, because getting it wrong means a 503 for everything.
    let mut client = Client::new("test", Duration::from_millis(120));
    let start = Instant::now();
    client.wait_turn();
    assert!(
        start.elapsed() < Duration::from_millis(50),
        "the first request waits for nobody"
    );
    client.wait_turn();
    assert!(
        start.elapsed() >= Duration::from_millis(120),
        "the second waited: {:?}",
        start.elapsed()
    );
}

#[test]
fn explicit_provider_key_headers_do_not_follow_redirects_or_enter_the_url() {
    use std::io::{Read, Write};
    let destination = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    destination.set_nonblocking(true).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let redirect = destination.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut bytes = vec![0; 4096];
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let length = stream.read(&mut bytes).unwrap();
        bytes.truncate(length);
        loop {
            let text = String::from_utf8_lossy(&bytes);
            if let Some(end) = text.find("\r\n\r\n") {
                let length = text[..end]
                    .lines()
                    .find_map(|line| {
                        line.split_once(':')
                            .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                    })
                    .unwrap();
                if bytes.len() >= end + 4 + length {
                    break;
                }
            }
            let mut chunk = [0; 4096];
            let n = stream.read(&mut chunk).unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&chunk[..n]);
        }
        let request = String::from_utf8_lossy(&bytes);
        assert!(
            request
                .to_ascii_lowercase()
                .contains("acoustid-app-key: fictional-key")
        );
        assert!(request.starts_with("POST /lookup HTTP/1.1"));
        let body = request
            .split_once("\r\n\r\n")
            .unwrap()
            .1
            .to_ascii_lowercase();
        assert!(body.contains("fingerprint=a%2bb"));
        assert!(
            body.contains("meta=recordings+releasegroups")
                || body.contains("meta=recordings%20releasegroups")
        );
        assert!(!request.lines().next().unwrap().contains("fictional-key"));
        write!(stream,"HTTP/1.1 302 Found\r\nLocation: http://{redirect}/leak\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
    });
    let mut client = Client::new("Aede fixture", Duration::ZERO);
    assert!(
        client
            .post_form_json(
                &format!("http://{address}/lookup"),
                &[
                    ("fingerprint", "a+b/c"),
                    ("duration", "123"),
                    ("meta", "recordings releasegroups")
                ],
                &[("Acoustid-App-Key", "fictional-key")]
            )
            .is_err()
    );
    server.join().unwrap();
    assert_eq!(
        destination.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
