use super::{test_support::*, *};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
fn dict(fields: impl IntoIterator<Item = (&'static str, plist::Value)>) -> plist::Value {
    plist::Value::Dictionary(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn command(peer: &mut Peer) -> (Message, plist::Value) {
    let request = peer.media_message();
    assert_eq!(
        request.first, "POST /command HTTP/1.1",
        "modern receivers must not receive legacy /play or /playback-info"
    );
    assert_eq!(request.headers["x-apple-streamid"], "73");
    let outer = wire::plist(&request.body).unwrap();
    let data = outer.as_dictionary().unwrap()["params"]
        .as_dictionary()
        .unwrap()["data"]
        .as_data()
        .unwrap();
    let value = wire::plist(data).unwrap();
    (request, value)
}
fn event(peer: &mut Peer, state: &str) {
    let nested = dict([
        ("type", "playbackState".into()),
        ("params", dict([("playbackState", state.into())])),
    ]);
    let body = wire::encode(&dict([(
        "params",
        dict([("data", plist::Value::Data(wire::encode(&nested).unwrap()))]),
    )]))
    .unwrap();
    let mut bytes = format!(
        "POST /event HTTP/1.1\r\nContent-Length: {}\r\nCSeq: 77\r\n\r\n",
        body.len()
    )
    .into_bytes();
    bytes.extend(body);
    peer.send(&bytes);
    assert_eq!(peer.message().headers["cseq"], "77");
}
#[test]
fn modern_receiver_uses_its_control_stream_and_real_events_instead_of_legacy_status() {
    const PIN: &str = "0123";
    let (listener, endpoint) = listener();
    let (events, _) = test_support::listener();
    let stopped = Arc::new(AtomicBool::new(false));
    let started = Arc::new(AtomicBool::new(false));
    let stop = stopped.clone();
    let observed = started.clone();
    let worker = std::thread::spawn(move || {
        let (id, key) = pair_with_pin(&mut Peer::accept(&listener), PairReply::Valid, PIN).unwrap();
        let mut peer = Peer::accept(&listener);
        let secret = verify(&mut peer, &id, &key, false);
        let setup = peer.message();
        assert!(setup.first.starts_with("SETUP rtsp://"));
        peer.reply(
            &setup,
            &plist_dictionary([(
                "eventPort",
                u64::from(events.local_addr().unwrap().port()).into(),
            )]),
        );
        let mut channel = Peer::accept(&events);
        channel.encrypt(&secret, true);
        let info = peer.media_message();
        assert_eq!(info.first, "GET /info RTSP/1.0");
        peer.reply(
            &info,
            &plist_dictionary([("features", (1u64 << 38).into())]),
        );
        let record = peer.media_message();
        assert!(record.first.starts_with("RECORD rtsp://"));
        peer.reply(&record, &[]);
        let stream = peer.media_message();
        assert!(stream.first.starts_with("SETUP rtsp://"));
        let value = wire::plist(&stream.body).unwrap();
        let streams = value.as_dictionary().unwrap()["streams"]
            .as_array()
            .unwrap();
        assert_eq!(streams.len(), 1);
        assert_eq!(
            streams[0].as_dictionary().unwrap()["type"].as_unsigned_integer(),
            Some(130)
        );
        peer.reply(
            &stream,
            &plist_dictionary([(
                "streams",
                plist::Value::Array(vec![dict([
                    ("type", 130u64.into()),
                    ("streamID", 73u64.into()),
                ])]),
            )]),
        );
        let mut item = None;
        for kind in [
            "insertPlayQueueItem",
            "setProperty",
            "setProperty",
            "setRate",
        ] {
            let (request, value) = command(&mut peer);
            let value = value.as_dictionary().unwrap();
            assert_eq!(value["type"].as_string(), Some(kind));
            if kind == "insertPlayQueueItem" {
                let entry = value["item"].as_dictionary().unwrap();
                assert_eq!(
                    entry["Content-Location"].as_string(),
                    Some("http://127.0.0.1:54321/private-capability/index.m3u8")
                );
                assert_eq!(entry["mediaType"].as_string(), Some("streaming"));
                assert!(!entry.contains_key("Start-Position"));
                assert!(!entry.contains_key("Start-Position-Seconds"));
                for key in ["timeToPausePlayback", "timeToPauseBuffering"] {
                    let time = entry[key].as_dictionary().unwrap();
                    assert_eq!(time.len(), 4);
                    for field in ["flags", "value", "epoch", "timescale"] {
                        assert_eq!(time[field].as_unsigned_integer(), Some(0));
                    }
                }
                item = Some(entry["uuid"].clone());
            }
            if value.get("property").and_then(plist::Value::as_string)
                == Some("isInterestedInDateRange")
            {
                assert_eq!(
                    value["item"].as_dictionary().unwrap().get("uuid"),
                    item.as_ref()
                );
            }
            peer.reply(&request, &plist_dictionary([("status", "NoError".into())]));
        }
        event(&mut channel, "loading");
        assert!(!observed.load(Ordering::Acquire));
        event(&mut channel, "readyToPlay");
        assert!(!observed.load(Ordering::Acquire));
        event(&mut channel, "playing");
        let deadline = Instant::now() + Duration::from_secs(2);
        while !observed.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(observed.load(Ordering::Acquire));
        stop.store(true, Ordering::Release);
        let (request, value) = command(&mut peer);
        assert_eq!(
            value.as_dictionary().unwrap()["type"].as_string(),
            Some("stop")
        );
        peer.reply(&request, &plist_dictionary([("status", "NoError".into())]));
        let teardown = peer.media_message();
        assert!(teardown.first.starts_with("TEARDOWN rtsp://"));
        peer.reply(&teardown, &[]);
    });
    let credentials = Pairing::begin(std::net::Ipv4Addr::LOCALHOST, &endpoint, stopped.clone())
        .unwrap()
        .finish(PIN)
        .unwrap();
    let mut report = LiveReport::default();
    let result = play_hls(
        std::net::Ipv4Addr::LOCALHOST,
        &endpoint,
        "http://127.0.0.1:54321/private-capability/index.m3u8",
        &credentials,
        stopped,
        started,
        &mut report,
    );
    worker.join().unwrap();
    result.unwrap();
    assert!(report.started && report.stop_confirmed);
}

#[test]
fn playback_events_require_real_playing_and_retain_buffering_and_completion_evidence() {
    let mut events = queue::Events::default();
    let report = |state: &str| {
        wire::encode(&dict([
            ("type", "playbackState".into()),
            ("name", state.into()),
        ]))
        .unwrap()
    };
    for state in ["idle", "stopped", "loading", "readyToPlay", "paused"] {
        events.observe(&report(state)).unwrap();
        assert!(!events.started && !events.ended);
    }
    events.observe(&report("Playing")).unwrap();
    assert!(events.started && !events.ended);
    events.observe(&report("loading")).unwrap();
    assert!(
        events.started && !events.ended,
        "buffering is not a completed item"
    );
    events.observe(&report("Stopped")).unwrap();
    assert!(
        events.started && events.ended,
        "a quick playing-to-ended transition cannot be lost between polls"
    );
    assert!(events.observe(&report("error")).is_err());
    assert!(events.observe(b"invalid plist").is_err());
}
