use super::*;

#[test]
fn m1_audit_a_merged_entity_redirect_waits_before_the_canonical_http_request() {
    use std::io::{Read, Write};
    let original = "11111111-1111-4111-8111-111111111111";
    let canonical = "22222222-2222-4222-8222-222222222222";
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let mut arrivals = Vec::new();
        for id in [original, canonical] {
            let deadline = Instant::now() + Duration::from_secs(3);
            let (mut stream, _) = loop {
                match listener.accept() {
                    Ok(connection) => break connection,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            Instant::now() < deadline,
                            "the redirect target was never requested"
                        );
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(error) => panic!("fixture accept failed: {error}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = Vec::new();
            while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                let mut chunk = [0; 1024];
                let length = stream.read(&mut chunk).unwrap();
                assert!(length > 0);
                request.extend_from_slice(&chunk[..length]);
                assert!(request.len() < 8192);
            }
            assert!(
                String::from_utf8(request)
                    .unwrap()
                    .starts_with(&format!("GET /ws/2/artist/{id}?fmt=json HTTP/1.1"))
            );
            arrivals.push(Instant::now());
            if id == original {
                write!(stream, "HTTP/1.1 301 Moved Permanently\r\nLocation: http://{address}/ws/2/artist/{canonical}?fmt=json\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            } else {
                let body = format!(r#"{{"id":"{canonical}","name":"An artist"}}"#);
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        }
        arrivals[1].duration_since(arrivals[0])
    });
    let interval = Duration::from_millis(250);
    let mut client = Client::new("Aede redirect fixture", interval);
    let reply = client.get_json(&format!("http://{address}/ws/2/artist/{original}?fmt=json"));
    let gap = server.join().unwrap();
    let found = crate::musicbrainz::artist(&reply.unwrap()).unwrap();
    assert_eq!(found.mbid, canonical, "the merged lookup remains usable");
    assert!(
        gap >= interval - Duration::from_millis(50),
        "redirect requests started only {gap:?} apart"
    );
}

#[test]
fn m1_audit_a_pooled_proxy_redirect_cannot_send_after_its_total_budget_expires() {
    use std::io::{Read, Write};
    for expires in [true, false] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let read_head = |stream: &mut std::net::TcpStream| {
                let mut bytes = Vec::new();
                while !bytes.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                    let mut chunk = [0; 1024];
                    let length = stream.read(&mut chunk)?;
                    if length == 0 {
                        return Ok::<_, std::io::Error>(None);
                    }
                    bytes.extend_from_slice(&chunk[..length]);
                    assert!(bytes.len() < 8192);
                }
                Ok(Some(String::from_utf8(bytes).unwrap()))
            };
            assert!(
                read_head(&mut stream)
                    .unwrap()
                    .unwrap()
                    .starts_with("CONNECT fixture.invalid:80 HTTP/1.1")
            );
            write!(stream, "HTTP/1.1 200 Connection Established\r\n\r\n").unwrap();
            assert!(
                read_head(&mut stream)
                    .unwrap()
                    .unwrap()
                    .starts_with("GET /warm HTTP/1.1")
            );
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\n{{}}").unwrap();
            assert!(
                read_head(&mut stream)
                    .unwrap()
                    .unwrap()
                    .starts_with("GET /alias HTTP/1.1")
            );
            if expires {
                std::thread::sleep(Duration::from_millis(400));
            }
            write!(stream, "HTTP/1.1 301 Moved Permanently\r\nLocation: /canonical\r\nContent-Length: 0\r\nConnection: keep-alive\r\n\r\n").unwrap();
            match read_head(&mut stream) {
                Ok(Some(request)) => {
                    assert!(request.starts_with("GET /canonical HTTP/1.1"));
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").unwrap();
                    true
                }
                Ok(None) => false,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    false
                }
                Err(error) => panic!("proxy fixture read failed: {error}"),
            }
        });
        let interval = Duration::from_millis(300);
        let mut client = Client::new("Aede budget fixture", interval);
        client.agent = ureq::Agent::with_parts(
            ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(3)))
                .proxy(Some(
                    ureq::Proxy::new(&format!("http://{address}")).unwrap(),
                ))
                .build(),
            BudgetConnector::new(client.timing.clone()),
            ThrottledResolver {
                inner: DefaultResolver::default(),
                interval,
                timing: client.timing.clone(),
            },
        );
        client.get_json("http://fixture.invalid/warm").unwrap();
        let response = if expires {
            // Model a delay between Aède starting its budget and ureq starting
            // its own clock. Expiring one deadline must also stop pooled writes.
            client.wait_turn();
            client.timing.lock().unwrap().deadline =
                Some(Instant::now() + Duration::from_millis(600));
            client
                .agent
                .get("http://fixture.invalid/alias")
                .call()
                .map_err(from_ureq)
                .and_then(|mut response| read_json_body(response.body_mut()))
        } else {
            client.get_json("http://fixture.invalid/alias")
        };
        drop(client);
        let canonical_was_requested = server.join().unwrap();
        if expires {
            assert!(
                matches!(&response, Err(Error::Network(detail)) if detail.contains("timeout")),
                "{response:?}"
            );
            assert!(
                !canonical_was_requested,
                "the expired call must not send its canonical request"
            );
        } else {
            assert!(
                response.is_ok(),
                "a relative redirect over the pooled proxy remains readable: {response:?}"
            );
            assert!(canonical_was_requested);
        }
    }
}

#[test]
fn m1_audit_credentialed_gets_and_fixed_providers_do_not_follow_redirects() {
    use std::io::{Read, Write};
    for authenticated in [true, false] {
        let destination = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        destination.set_nonblocking(true).unwrap();
        let redirect = destination.local_addr().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = Vec::new();
            while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                let mut chunk = [0; 1024];
                let length = stream.read(&mut chunk).unwrap();
                assert!(length > 0);
                request.extend_from_slice(&chunk[..length]);
                assert!(request.len() < 8192);
            }
            let request = String::from_utf8(request).unwrap();
            assert!(request.starts_with("GET /provider HTTP/1.1"));
            assert_eq!(
                request
                    .to_ascii_lowercase()
                    .contains("authorization: bearer fictional-token"),
                authenticated
            );
            write!(stream, "HTTP/1.1 302 Found\r\nLocation: http://{redirect}/unrequested\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let mut client = if authenticated {
            Client::new("Aede credential fixture", Duration::ZERO)
        } else {
            Client::fixed_provider("Aede fixed fixture", Duration::from_secs(2))
        };
        assert!(
            client
                .get_json_with_auth(
                    &format!("http://{address}/provider"),
                    authenticated.then_some("Bearer fictional-token")
                )
                .is_err()
        );
        server.join().unwrap();
        assert_eq!(
            destination.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}

#[test]
fn m1_audit_gzip_transport_preserves_decoded_limits_utf8_and_truncation_errors() {
    use std::io::{Read, Write};
    // gzip streams generated from 64/65 x bytes, invalid UTF-8 JSON, and a truncated {} stream.
    let bodies: &[&[u8]] = &[
        &[
            31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 171, 168, 160, 12, 0, 0, 18, 172, 210, 58, 64, 0, 0,
            0,
        ],
        &[
            31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 171, 168, 160, 16, 0, 0, 103, 181, 95, 127, 65, 0,
            0, 0,
        ],
        &[
            31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 171, 86, 202, 75, 204, 77, 85, 178, 82, 250, 175,
            84, 11, 0, 108, 190, 251, 122, 12, 0, 0, 0,
        ],
        &[
            31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 171, 174, 5, 0, 67, 191, 166, 163,
        ],
    ];
    for (index, body) in bodies.iter().enumerate() {
        let body = body.to_vec();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = Vec::new();
            while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                let mut chunk = [0; 1024];
                let length = stream.read(&mut chunk).unwrap();
                assert!(length > 0);
                request.extend_from_slice(&chunk[..length]);
                assert!(request.len() < 8192);
            }
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            stream.write_all(&body).unwrap();
        });
        let mut client = Client::new("Aede gzip fixture", Duration::ZERO);
        let url = format!("http://{address}/body");
        match index {
            0 => assert_eq!(client.get_bytes_limited(&url, 64).unwrap(), vec![b'x'; 64]),
            1 => assert_eq!(
                client.get_bytes_limited(&url, 64),
                Err(Error::BodyTooLarge(64))
            ),
            2 => assert!(matches!(client.get_json(&url), Err(Error::NotJson(_)))),
            _ => assert!(
                client.get_json(&url).is_err(),
                "a valid prefix cannot hide a truncated gzip footer"
            ),
        }
        server.join().unwrap();
    }
}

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
        assert!(
            request
                .to_ascii_lowercase()
                .contains("acoustid-user-key: fictional-user")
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
        assert!(!request.lines().next().unwrap().contains("fictional"));
        assert!(!body.contains("fictional"));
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
                &[
                    ("Acoustid-App-Key", "fictional-key"),
                    ("Acoustid-User-Key", "fictional-user"),
                ]
            )
            .is_err()
    );
    server.join().unwrap();
    assert_eq!(
        destination.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn a_refusal_is_returned_with_the_reason_the_service_gives() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for (status, body) in [("400 Bad Request", "{\"code\":6}"), ("500 Error", "<html>")] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut bytes = [0; 4096];
            let mut text = String::new();
            while !text.contains("a=b") {
                let length = stream.read(&mut bytes).unwrap();
                assert!(length > 0);
                text.push_str(&String::from_utf8_lossy(&bytes[..length]));
            }
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let mut client = Client::new("Aede fixture", Duration::ZERO);
    let mut ask =
        || client.post_form_json_status(&format!("http://{address}/"), &[("a", "b")], &[]);
    let (status, answer) = ask().unwrap();
    assert_eq!((status, answer.field_f64("code")), (400, Some(6.0)));
    assert_eq!(ask(), Err(Error::Status(500)));
    server.join().unwrap();
}
