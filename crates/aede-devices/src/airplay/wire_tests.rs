use super::*;
#[test]
fn optional_feedback_never_hides_authentication_or_server_failures() {
    for (status, supported) in [
        (200, Some(true)),
        (204, Some(true)),
        (404, Some(false)),
        (405, Some(false)),
        (501, Some(false)),
        (401, None),
        (403, None),
        (500, None),
    ] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = listener.local_addr().unwrap().to_string();
        let worker = std::thread::spawn(move || {
            let mut peer = super::super::test_support::Peer::accept(&listener);
            let request = peer.message();
            assert_eq!(request.first, "POST /feedback RTSP/1.0");
            peer.send(
                format!(
                    "RTSP/1.0 {status} Fixture\r\nCSeq: {}\r\nContent-Length: 0\r\n\r\n",
                    request.headers["cseq"]
                )
                .as_bytes(),
            );
            if supported.is_some() {
                let state = peer.message();
                assert_eq!(state.first, "GET /playback-info HTTP/1.1");
                peer.reply(&state, &[]);
            }
        });
        let mut wire = Wire::connect(
            Ipv4Addr::LOCALHOST,
            &endpoint,
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        match supported {
            Some(supported) => {
                assert_eq!(wire.feedback().unwrap(), supported);
                wire.checked("GET", "/playback-info", &[], &[]).unwrap();
            }
            None => assert!(
                wire.feedback()
                    .unwrap_err()
                    .contains(&format!("status {status}"))
            ),
        }
        worker.join().unwrap();
    }
}
#[test]
fn untrusted_property_lists_have_byte_collection_and_depth_budgets() {
    let value = plist::Value::Dictionary(
        [(
            "name".to_owned(),
            plist::Value::String("Test receiver".into()),
        )]
        .into_iter()
        .collect(),
    );
    assert_eq!(plist(&encode(&value).unwrap()).unwrap(), value);
    assert!(plist(&vec![0; BODY + 1]).is_err());
    let nested = format!(
        "<plist>{}{}{}</plist>",
        "<array>".repeat(17),
        "<string>x</string>",
        "</array>".repeat(17)
    );
    assert!(plist(nested.as_bytes()).is_err());
}
#[test]
fn an_invalid_exchange_cannot_acknowledge_stop_with_a_leftover_response() {
    for response in [
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nCSeq: 99\r\n\r\n",
        "HTTP/1.1 100 Continue\r\nContent-Length: 0\r\n\r\n",
    ] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = listener.local_addr().unwrap().to_string();
        let response = response.to_string();
        let worker = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                assert!(request.len() < 4096);
                let mut byte = [0];
                socket.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let mut response = response.into_bytes();
            // A late HTTP answer need not echo CSeq. It must never become a Stop ACK.
            response.extend(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            socket.write_all(&response).unwrap();
            match socket.read(&mut [0; 4096]) {
                Ok(count) => count,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::WouldBlock
                    ) =>
                {
                    0
                }
                Err(error) => panic!("unexpected fixture read error: {error}"),
            }
        });
        let mut wire = Wire::connect(
            Ipv4Addr::LOCALHOST,
            &endpoint,
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        assert!(wire.checked("GET", "/info", &[], &[]).is_err());
        wire.begin_cleanup();
        let stop = wire.checked("POST", "/stop", &[], &[]);
        let teardown = wire.checked("TEARDOWN", "rtsp://127.0.0.1/fixture", &[], &[]);
        drop(wire);
        let extra = worker.join().unwrap();
        assert!(stop.is_err(), "an old response cannot confirm owned Stop");
        assert!(teardown.is_err());
        assert_eq!(
            extra, 0,
            "a failed control stream must not send more requests"
        );
    }
}
#[test]
fn a_complete_receiver_refusal_still_allows_owned_stop_and_teardown() {
    let (listener, endpoint) = super::super::test_support::listener();
    let worker = std::thread::spawn(move || {
        let mut peer = super::super::test_support::Peer::accept(&listener);
        let request = peer.message();
        assert_eq!(request.first, "GET /playback-info HTTP/1.1");
        peer.send(
            format!(
                "HTTP/1.1 500 Refused\r\nCSeq: {}\r\nContent-Length: 0\r\n\r\n",
                request.headers["cseq"]
            )
            .as_bytes(),
        );
        let stop = peer.message();
        assert_eq!(stop.first, "POST /stop HTTP/1.1");
        peer.reply(&stop, &[]);
        let teardown = peer.message();
        assert_eq!(teardown.first, "TEARDOWN rtsp://127.0.0.1/fixture RTSP/1.0");
        peer.reply(&teardown, &[]);
    });
    let mut wire = Wire::connect(
        Ipv4Addr::LOCALHOST,
        &endpoint,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    let failure = wire.checked("GET", "/playback-info", &[], &[]).unwrap_err();
    assert!(failure.contains("500"));
    wire.begin_cleanup();
    wire.checked("POST", "/stop", &[], &[]).unwrap();
    wire.checked("TEARDOWN", "rtsp://127.0.0.1/fixture", &[], &[])
        .unwrap();
    worker.join().unwrap();
}
#[test]
fn a_timed_out_response_cannot_be_reused_as_stop_confirmation() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = listener.local_addr().unwrap().to_string();
    let (release, delayed) = std::sync::mpsc::channel();
    let (queued, ready) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            assert!(request.len() < 4096);
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        // Release the old reply only after the caller's real deadline has elapsed.
        delayed
            .recv_timeout(TIMEOUT + Duration::from_secs(10))
            .unwrap();
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        queued.send(()).unwrap();
        match socket.read(&mut [0]) {
            Ok(0) => true,
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => true,
            _ => false,
        }
    });
    let mut wire = Wire::connect(
        Ipv4Addr::LOCALHOST,
        &endpoint,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    let failure = wire.checked("GET", "/playback-info", &[], &[]).unwrap_err();
    assert!(failure.contains("timed out"));
    release.send(()).unwrap();
    ready.recv_timeout(Duration::from_secs(4)).unwrap();
    wire.begin_cleanup();
    let stop = wire.checked("POST", "/stop", &[], &[]);
    drop(wire);
    assert!(
        worker.join().unwrap(),
        "no request may follow a timed-out exchange"
    );
    assert!(stop.is_err(), "the late reply must not confirm Stop");
}
#[test]
fn receiver_refusals_name_the_protocol_step_without_private_targets_or_response_bodies() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = listener.local_addr().unwrap().to_string();
    let worker = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            assert!(request.len() < 4096);
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        socket
            .write_all(b"RTSP/1.0 500 Internal Server Error\r\nContent-Length: 7\r\n\r\nprivate")
            .unwrap();
    });
    let mut wire = Wire::connect(
        Ipv4Addr::LOCALHOST,
        &endpoint,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    let error = wire
        .checked("SETUP", "rtsp://127.0.0.1/private-capability", &[], &[])
        .unwrap_err();
    assert!(error.contains("SETUP") && error.contains("500"));
    assert!(!error.contains("private") && !error.contains("127.0.0.1"));
    worker.join().unwrap();
}
