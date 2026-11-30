use super::{test_support::*, *};
use std::{
    net::UdpSocket,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
#[test]
fn pin_pairing_authenticated_events_timing_url_start_and_owned_stop_work_without_format_rewrites() {
    enum Scenario {
        CancelPlaying,
        CancelStateRead,
        Rebuffer,
        UnsupportedFeedback,
    }
    for scenario in [
        Scenario::CancelPlaying,
        Scenario::CancelStateRead,
        Scenario::Rebuffer,
        Scenario::UnsupportedFeedback,
    ] {
        let cancel_during_state_read = matches!(scenario, Scenario::CancelStateRead);
        let rebuffer = matches!(scenario, Scenario::Rebuffer);
        let unsupported_feedback = matches!(scenario, Scenario::UnsupportedFeedback);
        let (listener, endpoint) = listener();
        let (events, _) = test_support::listener();
        let stopped = Arc::new(AtomicBool::new(false));
        let started = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        let observed = started.clone();
        let url = "http://127.0.0.1:54321/private-capability/index.m3u8";
        let worker = std::thread::spawn(move || {
            let (id, key) = pair(&mut Peer::accept(&listener), PairReply::Valid).unwrap();
            let mut peer = Peer::accept(&listener);
            let secret = verify(&mut peer, &id, &key, false);
            let setup = peer.message();
            assert!(setup.first.starts_with("SETUP rtsp://127.0.0.1/"));
            assert!(!setup.headers.contains_key("x-apple-session-id"));
            let sender = setup
                .headers
                .get("dacp-id")
                .expect("AirPlay RTSP sender identity")
                .clone();
            assert_eq!(setup.headers.get("client-instance"), Some(&sender));
            assert!(
                setup
                    .headers
                    .get("active-remote")
                    .and_then(|v| v.parse::<u32>().ok())
                    .is_some()
            );
            let settings = wire::plist(&setup.body).unwrap();
            let settings = settings.as_dictionary().unwrap();
            let session = settings["sessionUUID"].as_string().unwrap().to_owned();
            assert_eq!(settings["timingProtocol"].as_string(), Some("NTP"));
            assert!(!settings.contains_key("streams"));
            let timing = settings["timingPort"].as_unsigned_integer().unwrap() as u16;
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut packet = [0; 32];
            packet[0] = 0x80;
            packet[1] = 0xd2;
            packet[24..32].copy_from_slice(&[7; 8]);
            socket
                .send_to(&packet, (std::net::Ipv4Addr::LOCALHOST, timing))
                .unwrap();
            let mut reply = [0; 32];
            socket.recv_from(&mut reply).unwrap();
            assert_eq!(&reply[8..16], &[7; 8]);
            assert_eq!(reply[1], 0xd3);
            peer.reply(
                &setup,
                &plist_dictionary([(
                    "eventPort",
                    u64::from(events.local_addr().unwrap().port()).into(),
                )]),
            );
            let event_worker = std::thread::spawn(move || {
                let mut peer = Peer::accept(&events);
                peer.encrypt(&secret, true);
                peer.send(b"POST /event RTSP/1.0\r\nCSeq: 77\r\nContent-Length: 0\r\n\r\n");
                let reply = peer.message();
                assert_eq!(reply.first, "RTSP/1.0 200 OK");
                assert_eq!(reply.headers["cseq"], "77");
                peer
            });
            let info = peer.message();
            assert_eq!(info.first, "GET /info RTSP/1.0");
            peer.reply(&info, &plist_dictionary([("features", 0u64.into())]));
            let record = peer.message();
            assert!(record.first.starts_with("RECORD rtsp://"));
            peer.reply(&record, &[]);
            let play = peer.message();
            assert_eq!(play.first, "POST /play HTTP/1.1");
            assert_eq!(play.headers["x-apple-session-id"], session);
            let body = wire::plist(&play.body).unwrap();
            let body = body.as_dictionary().unwrap();
            assert_eq!(body["Content-Location"].as_string(), Some(url));
            assert!(!body.contains_key("audioFormat"));
            assert_eq!(body.get("SenderMACAddress"), settings.get("macAddress"));
            assert_eq!(body.get("model"), settings.get("model"));
            peer.reply(&play, &[]);
            let rate = peer.message();
            assert_eq!(rate.first, "POST /rate?value=1.000000 RTSP/1.0");
            peer.reply(&rate, &[]);
            let state = peer.message();
            assert_eq!(state.first, "GET /playback-info HTTP/1.1");
            assert!(
                !state.headers.contains_key("x-apple-session-id"),
                "the playback-info query must not carry a private RTSP session scope"
            );
            assert!(!observed.load(Ordering::Acquire));
            if cancel_during_state_read {
                stop.store(true, Ordering::Release);
                std::thread::sleep(Duration::from_millis(40));
            }
            peer.reply(
                &state,
                &plist_dictionary([("rate", 1.0.into()), ("readyToPlay", true.into())]),
            );
            let deadline = Instant::now() + Duration::from_secs(2);
            while !cancel_during_state_read
                && !observed.load(Ordering::Acquire)
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(observed.load(Ordering::Acquire), !cancel_during_state_read);
            let mut reads = 1;
            if unsupported_feedback {
                let mut refused = false;
                for _ in 0..10 {
                    let request = peer.message();
                    if request.first == "POST /feedback RTSP/1.0" {
                        peer.send(
                            format!(
                                "RTSP/1.0 501 Not Implemented\r\nCSeq: {}\r\nContent-Length: 0\r\n\r\n",
                                request.headers["cseq"]
                            )
                            .as_bytes(),
                        );
                        refused = true;
                        break;
                    }
                    assert_eq!(request.first, "GET /playback-info HTTP/1.1");
                    peer.reply(
                        &request,
                        &plist_dictionary([("rate", 1.0.into()), ("readyToPlay", true.into())]),
                    );
                    reads += 1;
                }
                assert!(
                    refused,
                    "the loaded session must send bounded periodic feedback"
                );
                let state = peer.message();
                assert_eq!(
                    state.first, "GET /playback-info HTTP/1.1",
                    "unsupported optional feedback must not stop loaded media"
                );
                peer.reply(
                    &state,
                    &plist_dictionary([("rate", 1.0.into()), ("readyToPlay", true.into())]),
                );
                reads += 1;
            }
            if rebuffer {
                let waiting = peer.media_message();
                assert_eq!(waiting.first, "GET /playback-info HTTP/1.1");
                peer.reply(
                    &waiting,
                    &plist_dictionary([
                        ("rate", 0.0.into()),
                        ("readyToPlay", false.into()),
                        ("duration", 120.0.into()),
                    ]),
                );
                let resumed = peer.media_message();
                assert_eq!(
                    resumed.first, "GET /playback-info HTTP/1.1",
                    "a loaded item becoming unready must not tear down its live session"
                );
                peer.reply(
                    &resumed,
                    &plist_dictionary([
                        ("rate", 1.0.into()),
                        ("readyToPlay", true.into()),
                        ("duration", 120.0.into()),
                    ]),
                );
                let ended = peer.media_message();
                assert_eq!(ended.first, "GET /playback-info HTTP/1.1");
                peer.reply(&ended, &[]);
                reads += 3;
            }
            if !rebuffer {
                stop.store(true, Ordering::Release);
            }
            // Receiver events/timing still belong to this session until owned teardown.
            std::thread::sleep(Duration::from_millis(250));
            socket
                .send_to(&packet, (std::net::Ipv4Addr::LOCALHOST, timing))
                .unwrap();
            socket
                .recv_from(&mut reply)
                .expect("timing channel must survive pending Stop");
            let mut events = event_worker.join().unwrap();
            events.send(b"POST /event RTSP/1.0\r\nCSeq: 78\r\nContent-Length: 0\r\n\r\n");
            let answer = events.message();
            assert_eq!(answer.headers["cseq"], "78");
            if !rebuffer {
                let request = peer.media_message();
                assert_eq!(request.first, "POST /stop HTTP/1.1");
                assert!(!request.headers.contains_key("x-apple-session-id"));
                peer.reply(&request, &[]);
            }
            let teardown = peer.media_message();
            assert!(teardown.first.starts_with("TEARDOWN rtsp://"));
            assert!(!teardown.headers.contains_key("x-apple-session-id"));
            peer.reply(&teardown, &[]);
            drop(events);
            reads
        });
        let pairing =
            Pairing::begin(std::net::Ipv4Addr::LOCALHOST, &endpoint, stopped.clone()).unwrap();
        let credentials = pairing.finish("1234").unwrap();
        let mut report = LiveReport::default();
        play_hls(
            std::net::Ipv4Addr::LOCALHOST,
            &endpoint,
            url,
            &credentials,
            stopped,
            started,
            &mut report,
        )
        .unwrap();
        let reads = worker.join().unwrap();
        assert_eq!(report.started, !cancel_during_state_read);
        assert!(report.stop_confirmed);
        assert_eq!(report.status_reads, reads);
    }
}
#[test]
fn wrong_pin_and_untrusted_pairing_proofs_never_publish_credentials() {
    for (pin, reply) in [
        ("0000", PairReply::Valid),
        ("1234", PairReply::BadProof),
        ("1234", PairReply::BadSignature),
    ] {
        let (listener, endpoint) = listener();
        let worker = std::thread::spawn(move || {
            pair(&mut Peer::accept(&listener), reply);
        });
        let pairing = Pairing::begin(
            std::net::Ipv4Addr::LOCALHOST,
            &endpoint,
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        assert!(pairing.finish(pin).is_err());
        worker.join().unwrap();
    }
}
#[test]
fn a_changed_receiver_signature_is_refused_before_setup_or_media_requests() {
    let (listener, endpoint) = listener();
    let worker = std::thread::spawn(move || {
        let (id, key) = pair(&mut Peer::accept(&listener), PairReply::Valid).unwrap();
        verify(&mut Peer::accept(&listener), &id, &key, true);
    });
    let cancel = Arc::new(AtomicBool::new(false));
    let pairing = Pairing::begin(std::net::Ipv4Addr::LOCALHOST, &endpoint, cancel.clone()).unwrap();
    let credentials = pairing.finish("1234").unwrap();
    assert!(
        credentials
            .verify(std::net::Ipv4Addr::LOCALHOST, &endpoint, cancel)
            .unwrap_err()
            .contains("signature")
    );
    worker.join().unwrap();
}
