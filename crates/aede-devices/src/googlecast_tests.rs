use super::*;

#[path = "cast_test_support.rs"]
mod fixtures;
use fixtures::{Scenario, receiver};

fn live_options(target: String, pin: String) -> CastOptions {
    CastOptions {
        bind: Ipv4Addr::LOCALHOST,
        device: target,
        certificate_sha256: Some(pin),
        protocol: crate::DeviceProtocol::Googlecast,
        replace: false,
        port: None,
        volume: None,
    }
}

fn playback_state(status: &Value) -> Result<bool, String> {
    super::playback_state(status, &mut None)
}

#[test]
fn live_report_counts_buffering_transitions_after_playback_only() {
    let mut progress = LoadProgress {
        sent: Instant::now(),
        statuses: 0,
        last: None,
        has_played: false,
        rebuffering_count: 0,
    };
    for (state, expected) in [
        ("BUFFERING", 0),
        ("BUFFERING", 0),
        ("PLAYING", 0),
        ("BUFFERING", 1),
        ("BUFFERING", 1),
        ("PLAYING", 1),
        ("BUFFERING", 2),
        ("PLAYING", 2),
    ] {
        progress.observe(&json!({"playerState": state}));
        assert_eq!(progress.rebuffering_count, expected);
    }
    assert_eq!(progress.statuses, 8);
    assert_eq!(progress.last, Some(PlayerState::Playing));
}

#[tokio::test]
async fn a_pinned_tls_receiver_fetches_exact_original_bytes_without_touching_the_source() {
    use std::sync::Arc;
    let file = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-core/tests/playback_fixtures/flac/playback-stereo.flac")
        .canonicalize()
        .unwrap();
    let original = std::fs::read(&file).unwrap();
    let sources = crate::media::prepare(vec![file.clone()]).unwrap();
    let tracks = sources
        .iter()
        .map(|source| source.track.clone())
        .collect::<Vec<_>>();
    let telemetry = Arc::new(crate::NetworkTelemetry::default());
    let media = crate::media::MediaServer::start_observed(
        Ipv4Addr::LOCALHOST,
        Ipv4Addr::LOCALHOST,
        sources,
        Some(telemetry.clone()),
    )
    .await
    .unwrap();
    let (cert, key) = crate::test_support::tls_material();
    let hash = rustls::crypto::ring::cipher_suite::TLS13_AES_128_GCM_SHA256
        .tls13()
        .unwrap()
        .common
        .hash_provider
        .hash(cert.as_ref());
    let pin = hash
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![cert], key)
    .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = listener.local_addr().unwrap().to_string();
    let expected = original.clone();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let tls = acceptor.accept(stream).await.unwrap();
        fixtures::receiver_with_original(tls, Scenario::Wait, None, Some(expected)).await
    });
    let (stop, signal) = watch::channel(false);
    let watching = telemetry.clone();
    let observer = tokio::spawn(async move {
        timeout(Duration::from_secs(3), async move {
            loop {
                if let Some(value) = watching.snapshot() {
                    stop.send(true).unwrap();
                    break value;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap()
    });
    run_observed(
        Ipv4Addr::LOCALHOST,
        &endpoint,
        &pin,
        &tracks,
        media.urls(),
        false,
        signal,
        Some(telemetry.clone()),
    )
    .await
    .unwrap();
    let observed = observer.await.unwrap();
    assert_eq!(observed["scope"], "original_file");
    assert_eq!(observed["precision"], Value::Null);
    assert_eq!(observed["bytesSent"], original.len());
    assert!(
        telemetry.snapshot().is_none(),
        "completed playback cannot retain a live observation"
    );
    assert!(
        server
            .await
            .unwrap()
            .iter()
            .any(|event| event.starts_with("LOAD:"))
    );
    media.stop().await;
    assert_eq!(std::fs::read(file).unwrap(), original);
}

#[tokio::test]
async fn partial_frames_survive_poll_deadlines() {
    use tokio::io::AsyncWriteExt;
    let (stream, mut peer) = tokio::io::duplex(4096);
    let mut controller = Controller::new(stream, "sender-test".into());
    controller.application = Some("web-test".into());
    let packet = cast_wire::encode(&Message {
        source: "web-test".into(),
        destination: "sender-test".into(),
        namespace: MEDIA.into(),
        payload: json!({"type":"MEDIA_STATUS", "status":[]}),
    })
    .unwrap();
    peer.write_u32(packet.len() as u32).await.unwrap();
    peer.write_all(&packet[..1]).await.unwrap();
    assert!(
        controller
            .next(Instant::now() + Duration::from_millis(20))
            .await
            .unwrap()
            .is_none()
    );
    peer.write_all(&packet[1..]).await.unwrap();
    assert_eq!(
        controller
            .next(Instant::now() + Duration::from_secs(1))
            .await
            .unwrap()
            .unwrap()
            .payload["type"],
        "MEDIA_STATUS"
    );
}

#[tokio::test]
async fn cancelling_a_send_never_interleaves_its_partial_frame_with_stop() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (stream, mut peer) = tokio::io::duplex(32);
    let mut controller = Controller::new(stream, "sender-test".into());
    let (prefix, ready) = tokio::sync::oneshot::channel();
    let (resume, proceed) = tokio::sync::oneshot::channel();
    let receiver = tokio::spawn(async move {
        let length = peer.read_u32().await.unwrap();
        prefix.send(()).unwrap();
        proceed.await.unwrap();
        let mut bytes = vec![0; length as usize];
        peer.read_exact(&mut bytes).await.unwrap();
        assert_eq!(cast_wire::decode(&bytes).unwrap().payload["type"], "LOAD");
        assert_eq!(
            cast_wire::read(&mut peer).await.unwrap().payload["type"],
            "STOP"
        );
        peer.flush().await.unwrap();
    });
    {
        let sending = controller.send(
            "web-test",
            MEDIA,
            json!({"type":"LOAD", "large":"x".repeat(1000)}),
        );
        tokio::pin!(sending);
        tokio::select! { result = &mut sending => panic!("frame unexpectedly completed: {result:?}"), _ = ready => {} }
    }
    resume.send(()).unwrap();
    controller
        .send("web-test", MEDIA, json!({"type":"STOP"}))
        .await
        .unwrap();
    receiver.await.unwrap();
}

#[test]
fn cast_endpoints_and_original_format_limits_are_explicit() {
    assert_eq!(endpoint("127.0.0.1").unwrap().port(), 8009);
    assert_eq!(endpoint("192.168.1.20:8010").unwrap().port(), 8010);
    for bad in [
        "localhost",
        "http://127.0.0.1",
        "8.8.8.8",
        "0.0.0.0",
        "127.0.0.1:0",
        "[::1]:8009",
    ] {
        assert!(endpoint(bad).is_err());
    }
    let track = crate::test_support::track();
    assert!(preflight(std::slice::from_ref(&track)).is_ok());
    for (container, codec) in [
        ("mp3", "mp3"),
        ("ogg", "opus"),
        ("ogg", "vorbis"),
        ("mp4", "aac"),
    ] {
        let mut accepted = track.clone();
        accepted.properties.container = container.into();
        accepted.properties.codec = codec.into();
        accepted.properties.lossless = false;
        accepted.properties.bit_depth = None;
        assert!(preflight(&[accepted]).is_ok());
    }
    for change in 0..6 {
        let mut rejected = track.clone();
        match change {
            0 => rejected.properties.channels = Some(6),
            1 => rejected.properties.channels = None,
            2 => {
                rejected.properties.lossless = true;
                rejected.properties.sample_rate = Some(192_000);
            }
            3 => {
                rejected.properties.lossless = true;
                rejected.properties.bit_depth = Some(32);
            }
            4 => rejected.properties.codec = "alac".into(),
            _ => rejected.properties.sample_rate = Some(0),
        }
        assert!(preflight(&[rejected]).is_err(), "{change}");
    }
}

#[tokio::test]
async fn finite_cast_waits_for_each_finish_and_preserves_duplicate_occurrences() {
    let (sender, peer) = tokio::io::duplex(4096);
    let task = tokio::spawn(receiver(peer, Scenario::Finish, None));
    let (_stop, signal) = watch::channel(false);
    let urls = vec![
        "http://127.0.0.1:1234/capability/0".into(),
        "http://127.0.0.1:1234/capability/1".into(),
    ];
    run_stream(
        sender,
        &vec![crate::test_support::track(); 2],
        &urls,
        false,
        signal,
    )
    .await
    .unwrap();
    let events = task.await.unwrap();
    assert_eq!(
        events,
        [
            "CONNECT:receiver-0",
            "LAUNCH",
            "CONNECT:web-test",
            &format!("LOAD:{}", urls[0]),
            &format!("LOAD:{}", urls[1])
        ]
    );
}

#[tokio::test]
async fn an_existing_receiver_session_requires_explicit_replacement() {
    for replace in [false, true] {
        let (sender, peer) = tokio::io::duplex(4096);
        let task = tokio::spawn(receiver(peer, Scenario::Busy, None));
        let (_stop, signal) = watch::channel(false);
        let result = run_stream(
            sender,
            &[crate::test_support::track()],
            &["http://127.0.0.1/cap/0".into()],
            replace,
            signal,
        )
        .await;
        let events = task.await.unwrap();
        if replace {
            assert!(result.is_ok());
            assert!(events.iter().any(|event| event == "LAUNCH"));
        } else {
            assert!(result.unwrap_err().contains("--replace"));
            assert_eq!(events, ["CONNECT:receiver-0"]);
        }
    }
}

#[tokio::test]
async fn load_failure_and_external_takeover_never_finish_or_stop_a_foreign_session() {
    for scenario in [
        Scenario::Refuse,
        Scenario::Foreign,
        Scenario::InitialForeign,
    ] {
        let (sender, peer) = tokio::io::duplex(4096);
        let task = tokio::spawn(receiver(peer, scenario, None));
        let (_stop, signal) = watch::channel(false);
        assert!(
            run_stream(
                sender,
                &[crate::test_support::track()],
                &["http://127.0.0.1/cap/0".into()],
                false,
                signal
            )
            .await
            .is_err()
        );
        assert!(!task.await.unwrap().iter().any(|event| event == "STOP"));
    }
}

#[tokio::test]
async fn cancellation_stops_only_the_owned_media_session() {
    let (sender, peer) = tokio::io::duplex(4096);
    let (loaded, ready) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(receiver(peer, Scenario::Wait, Some(loaded)));
    let (stop, signal) = watch::channel(false);
    let playing = tokio::spawn(async move {
        run_stream(
            sender,
            &[crate::test_support::track()],
            &["http://127.0.0.1/cap/0".into()],
            false,
            signal,
        )
        .await
    });
    timeout(Duration::from_secs(8), ready)
        .await
        .unwrap()
        .unwrap();
    stop.send(true).unwrap();
    timeout(Duration::from_secs(4), playing)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(task.await.unwrap().last().unwrap(), "STOP");
}

#[test]
fn malformed_status_and_cancelled_playback_are_never_successful_completion() {
    for payload in [json!({}), json!({"status":[]}), json!({"status":[{},{}]})] {
        assert!(media_status(&payload).is_err());
    }
    for state in [
        json!({"playerState":"IDLE"}),
        json!({"playerState":"IDLE", "idleReason":"ERROR"}),
        json!({"playerState":"IDLE", "idleReason":"CANCELLED"}),
        json!({"playerState":"unknown"}),
    ] {
        assert!(playback_state(&state).is_err());
    }
    assert!(playback_state(&json!({"playerState":"IDLE", "idleReason":"FINISHED"})).unwrap());
    for value in ["", "receiver-0", "*", "bad\nroute", "x/x"] {
        assert!(routing_id(&json!(value)).is_err());
    }
}

#[path = "cast_poll_test_support.rs"]
mod poll_fixtures;

#[tokio::test]
async fn delayed_prior_occurrence_poll_replies_do_not_abort_owned_cast_playback() {
    let (result, observed) =
        poll_fixtures::exercise(poll_fixtures::StatusCase::DelayedPreviousPoll).await;
    assert_eq!(
        observed.loads,
        ["http://127.0.0.1/cap/0", "http://127.0.0.1/cap/1"]
    );
    assert_eq!(observed.polls.len(), 1);
    assert_eq!(observed.polls[0].0, 1);
    assert_eq!(observed.injected_after_confirmation, Some(2));
    assert!(observed.stops.is_empty(), "{observed:?}");
    assert!(
        result.is_ok(),
        "a delayed own poll reply is stale: {result:?}"
    );
}

#[tokio::test]
async fn cast_current_poll_replies_still_reject_foreign_session_or_content() {
    for case in [
        poll_fixtures::StatusCase::CurrentPollForeignSession,
        poll_fixtures::StatusCase::CurrentPollForeignContent,
        poll_fixtures::StatusCase::CurrentPollLoadingForeignSession,
        poll_fixtures::StatusCase::CurrentPollLoadingForeignContent,
    ] {
        let (result, observed) = poll_fixtures::exercise(case).await;
        assert_eq!(observed.polls.len(), 1, "{case:?}; {observed:?}");
        assert_eq!(observed.injected_after_confirmation, Some(1));
        assert!(observed.stops.is_empty(), "{case:?}; {observed:?}");
        assert!(
            result
                .unwrap_err()
                .contains("another controller changed the Cast media"),
            "{case:?}"
        );
    }
}

#[tokio::test]
async fn cast_unsolicited_or_unknown_status_still_rejects_foreign_session_or_content() {
    for case in [
        poll_fixtures::StatusCase::UnsolicitedForeignSession,
        poll_fixtures::StatusCase::UnsolicitedForeignContent,
        poll_fixtures::StatusCase::UnknownRequestForeignSession,
        poll_fixtures::StatusCase::UnknownRequestForeignContent,
    ] {
        let (result, observed) = poll_fixtures::exercise(case).await;
        assert!(observed.polls.is_empty(), "{case:?}; {observed:?}");
        assert_eq!(observed.injected_after_confirmation, Some(1));
        assert!(observed.stops.is_empty(), "{case:?}; {observed:?}");
        assert!(
            result
                .unwrap_err()
                .contains("another controller changed the Cast media"),
            "{case:?}"
        );
    }
}

#[tokio::test]
async fn cast_broadcast_takeover_cannot_hide_behind_a_retired_own_poll_id() {
    let (result, observed) =
        poll_fixtures::exercise(poll_fixtures::StatusCase::BroadcastWithRetiredPoll).await;
    assert_eq!(observed.loads.len(), 2);
    assert_eq!(observed.polls.len(), 1);
    assert_eq!(observed.polls[0].0, 1);
    assert_eq!(observed.injected_after_confirmation, Some(2));
    assert!(observed.stops.is_empty(), "{observed:?}");
    assert!(
        result
            .unwrap_err()
            .contains("another controller changed the Cast media session")
    );
}

#[tokio::test]
async fn caller_owned_hls_uses_pinned_cast_tls_reports_playing_and_stops_its_own_session() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let (endpoint, pin, server) = fixtures::tls_receiver(Scenario::Live).await;
    let cancelled = Arc::new(AtomicBool::new(false));
    let started = Arc::new(AtomicBool::new(false));
    let stop = cancelled.clone();
    let playing = started.clone();
    let worker = tokio::task::spawn_blocking(move || {
        crate::cast_hls_controlled(
            crate::CastOptions {
                bind: Ipv4Addr::LOCALHOST,
                device: endpoint,
                protocol: crate::DeviceProtocol::Googlecast,
                port: None,
                replace: false,
                volume: None,
                certificate_sha256: Some(pin),
            },
            "http://127.0.0.1:10000/cap/index.m3u8".into(),
            cancelled,
            started,
        )
    });
    timeout(Duration::from_secs(8), async {
        while !playing.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    stop.store(true, Ordering::Release);
    timeout(Duration::from_secs(4), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(server.await.unwrap().last().unwrap(), "STOP");
}

#[tokio::test]
async fn live_load_failure_keeps_the_receiver_code_when_stop_cannot_confirm() {
    let (endpoint, pin, server) = fixtures::tls_receiver(Scenario::LiveRefuse).await;
    let (_stop, signal) = watch::channel(false);
    let started = std::sync::atomic::AtomicBool::new(false);
    let error = live(
        &live_options(endpoint, pin),
        "http://127.0.0.1:10000/private-cap/index.m3u8",
        signal,
        &started,
        &mut CastLiveReport::default(),
    )
    .await
    .unwrap_err();
    assert!(error.contains("LOAD_FAILED"), "{error}");
    assert!(error.contains("code 104"), "{error}");
    assert!(!error.contains("code 999"), "{error}");
    assert!(error.contains("player code 4001"), "{error}");
    assert!(error.contains("reason UNKNOWN"), "{error}");
    assert!(error.contains("MEDIA_STATUS=0, last=none"), "{error}");
    assert!(error.contains("Stop"), "{error}");
    assert!(!error.contains("private-cap"), "{error}");
    assert!(!started.load(std::sync::atomic::Ordering::Acquire));
    assert!(!server.await.unwrap().iter().any(|event| event == "STOP"));
}

#[tokio::test]
async fn live_failure_reports_load_progress_and_distinguishes_the_stop_rejection() {
    let (endpoint, pin, server) = fixtures::tls_receiver(Scenario::LiveRefuseAfterLoading).await;
    let (error, report) = tokio::task::spawn_blocking(move || {
        let mut report = CastLiveReport::default();
        let result = crate::cast_hls_controlled_with_report(
            live_options(endpoint, pin),
            "http://127.0.0.1:10000/private-cap/index.m3u8".into(),
            Default::default(),
            Default::default(),
            &mut report,
        );
        (result.unwrap_err(), report)
    })
    .await
    .unwrap();
    let mut encoded = serde_json::to_value(&report).unwrap();
    let decoded: CastLiveReport = serde_json::from_value(encoded.clone()).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), encoded);
    assert!(
        encoded
            .as_object_mut()
            .unwrap()
            .remove("elapsedMs")
            .unwrap()
            .is_u64()
    );
    assert_eq!(
        encoded,
        json!({
            "mediaStatusCount":1, "lastPlayerState":"IDLE/LOADING", "rebufferingCount":0,
            "playback":{"kind":"LOAD_FAILED","reason":"GENERIC_LOAD_ERROR","detailedErrorCode":411,
                        "playerErrorCode":4017,"severity":"CRITICAL"},
            "stop":{"kind":"INVALID_REQUEST","reason":"INVALID_MEDIA_SESSION_ID"},"stopUnconfirmed":true
        })
    );
    encoded["playback"]["reason"] = "private-cap".into();
    assert!(serde_json::from_value::<CastLiveReport>(encoded).is_err());
    let (load, stop) = error.split_once("; Cast live Stop").unwrap();
    for detail in [
        "LOAD_FAILED",
        "GENERIC_LOAD_ERROR",
        "code 411",
        "player code 4017",
        "CRITICAL",
        "ms after LOAD",
        "MEDIA_STATUS=1",
        "last=IDLE/LOADING",
    ] {
        assert!(load.contains(detail), "{detail}: {load}");
    }
    assert!(stop.contains("INVALID_MEDIA_SESSION_ID"), "{stop}");
    assert!(!error.contains("private-cap"), "{error}");
    assert_eq!(server.await.unwrap().last().unwrap(), "STOP");
}

#[tokio::test]
async fn live_initial_idle_loading_waits_for_playing_before_stopping_its_owned_session() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let (endpoint, pin, server) = fixtures::tls_receiver(Scenario::LiveLoading).await;
    let (stop, signal) = watch::channel(false);
    let started = Arc::new(AtomicBool::new(false));
    let observed = started.clone();
    let worker = tokio::spawn(async move {
        live(
            &live_options(endpoint, pin),
            "http://127.0.0.1:10000/private-cap/index.m3u8",
            signal,
            &started,
            &mut CastLiveReport::default(),
        )
        .await
    });
    timeout(Duration::from_secs(8), async {
        while !observed.load(Ordering::Acquire) {
            assert!(
                !worker.is_finished(),
                "initial LOADING was treated as a terminal failure"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    stop.send(true).unwrap();
    worker.await.unwrap().unwrap();
    let events = server.await.unwrap();
    assert_eq!(&events[events.len() - 2..], ["PLAYING_STATUS", "STOP"]);
}

#[test]
fn loading_is_not_an_idle_receiver_and_terminal_idle_reasons_remain_explicit() {
    let mut status =
        json!({"mediaSessionId":1,"playerState":"IDLE","extendedStatus":{"playerState":"LOADING"}});
    assert_eq!(playback_state(&status), Ok(false));
    assert!(!idle_receiver(&json!({"status":[status.clone()]})));
    for reason in ["ERROR", "CANCELLED", "INTERRUPTED", "FINISHED"] {
        status["idleReason"] = reason.into();
        assert_eq!(playback_state(&status), Ok(false));
    }
    status.as_object_mut().unwrap().remove("extendedStatus");
    for reason in ["ERROR", "CANCELLED", "INTERRUPTED"] {
        status["idleReason"] = reason.into();
        status["detailedErrorCode"] = 104.into();
        let error = playback_state(&status).unwrap_err();
        assert!(error.contains(&format!("IDLE/{reason}")), "{error}");
        assert!(error.contains("code 104"), "{error}");
    }
    status["idleReason"] = "http://127.0.0.1/private-cap/index.m3u8".into();
    let error = playback_state(&status).unwrap_err();
    assert!(error.contains("IDLE/UNKNOWN"), "{error}");
    assert!(!error.contains("private-cap"), "{error}");
    status.as_object_mut().unwrap().remove("idleReason");
    assert!(playback_state(&status).is_err());
    status["idleReason"] = "FINISHED".into();
    assert_eq!(playback_state(&status), Ok(true));
}

#[tokio::test]
async fn live_buffering_cannot_renew_the_initial_playing_deadline_forever() {
    let (endpoint, pin, server) = fixtures::tls_receiver(Scenario::Buffering { live: true }).await;
    let (_stop, signal) = watch::channel(false);
    let started = std::sync::atomic::AtomicBool::new(false);
    let result = timeout(
        Duration::from_secs(35),
        live(
            &live_options(endpoint, pin),
            "http://127.0.0.1:10000/private-cap/index.m3u8",
            signal,
            &started,
            &mut CastLiveReport::default(),
        ),
    )
    .await;
    let error = result
        .expect("buffering renewed the startup deadline")
        .unwrap_err();
    assert!(error.contains("start timed out"), "{error}");
    assert!(!started.load(std::sync::atomic::Ordering::Acquire));
    assert_eq!(server.await.unwrap().last().unwrap(), "STOP");
}

#[tokio::test]
async fn original_cast_buffering_cannot_hold_the_startup_slot_forever() {
    let (sender, peer) = tokio::io::duplex(4096);
    let receiver = tokio::spawn(receiver(peer, Scenario::Buffering { live: false }, None));
    let (_stop, signal) = watch::channel(false);
    let tracks = [crate::test_support::track()];
    let urls = ["http://127.0.0.1/cap/0".into()];
    let error = timeout(
        Duration::from_secs(35),
        run_stream(sender, &tracks, &urls, false, signal),
    )
    .await
    .expect("finite Cast startup kept waiting after the deadline")
    .unwrap_err();
    assert!(error.contains("start timed out"), "{error}");
    assert_eq!(receiver.await.unwrap().last().unwrap(), "STOP");
}

#[tokio::test]
async fn a_default_receiver_left_idle_can_be_reused_without_replacing_playback() {
    for state in [
        "EMPTY",
        "IDLE",
        "PLAYING",
        "PAUSED",
        "BUFFERING",
        "UNKNOWN",
        "MALFORMED",
        "MULTIPLE",
        "QUEUED",
    ] {
        let (sender, peer) = tokio::io::duplex(4096);
        let task = tokio::spawn(receiver(peer, Scenario::Existing(state), None));
        let (_stop, signal) = watch::channel(false);
        let result = run_stream(
            sender,
            &[crate::test_support::track()],
            &["http://127.0.0.1/cap/0".into()],
            false,
            signal,
        )
        .await;
        let events = task.await.unwrap();
        assert!(
            !events
                .iter()
                .any(|event| event == "LAUNCH" || event == "STOP"),
            "{state}: {events:?}"
        );
        if matches!(state, "EMPTY" | "IDLE") {
            assert!(result.is_ok(), "{state}: {result:?}");
            assert_eq!(
                events,
                [
                    "CONNECT:receiver-0",
                    "CONNECT:web-test",
                    "CHECK_EXISTING",
                    "LOAD:http://127.0.0.1/cap/0"
                ]
            );
        } else {
            assert!(
                result
                    .unwrap_err()
                    .starts_with("Google Cast already has an application session"),
                "{state}"
            );
            assert_eq!(
                events,
                ["CONNECT:receiver-0", "CONNECT:web-test", "CHECK_EXISTING"],
                "{state}"
            );
        }
    }
}

#[tokio::test]
async fn replacing_active_default_receiver_playback_still_requires_the_explicit_flag() {
    for state in ["PLAYING", "PAUSED", "BUFFERING"] {
        let (sender, peer) = tokio::io::duplex(4096);
        let task = tokio::spawn(receiver(peer, Scenario::Existing(state), None));
        let (_stop, signal) = watch::channel(false);
        run_stream(
            sender,
            &[crate::test_support::track()],
            &["http://127.0.0.1/cap/0".into()],
            true,
            signal,
        )
        .await
        .unwrap();
        assert!(task.await.unwrap().iter().any(|event| event == "LAUNCH"));
    }
}

#[path = "cast_load_test_support.rs"]
mod load_fixtures;

#[tokio::test]
async fn m4_audit_load_broadcasts_cannot_acquire_a_foreign_session_without_content_evidence() {
    use load_fixtures::Case;
    let mut failures = Vec::new();
    for live in [false, true] {
        for case in [
            Case::AmbiguousThenOwn,
            Case::AmbiguousThenLoading,
            Case::BroadcastOwn,
        ] {
            let (result, observed) = load_fixtures::exercise(case, live).await;
            if matches!(case, Case::AmbiguousThenOwn | Case::AmbiguousThenLoading)
                && observed.before_identity != Some((false, false))
            {
                failures.push(format!(
                    "{case:?} live={live}: unproved started/telemetry: {observed:?}"
                ));
            }
            if observed.after_identity != Some((live, true))
                || result.is_err()
                || observed.stops != if live { vec![] } else { vec![1] }
            {
                failures.push(format!("{case:?} live={live}: proper identity must remain playable/stoppable: {result:?}; {observed:?}"));
            }
        }
    }
    let (result, observed) = load_fixtures::exercise(Case::AmbiguousCancelled, false).await;
    if observed.before_identity != Some((false, false)) || !observed.stops.is_empty() {
        failures.push(format!("cancellation before identity stopped foreign media or exposed telemetry: {result:?}; {observed:?}"));
    }
    for case in [
        Case::RepeatBroadcastWithoutMedia,
        Case::RepeatUnicastWithoutMedia,
        Case::RepeatBroadcastOwn,
        Case::RepeatForeignInterleaving,
    ] {
        let (result, observed) = load_fixtures::exercise(case, false).await;
        if case == Case::RepeatForeignInterleaving
            && observed.before_identity != Some((false, false))
        {
            failures.push(format!("{case:?}: a foreign broadcast must invalidate cached identity before request correlation: {observed:?}"));
        }
        if result.is_err()
            || observed.loads
                != [
                    "http://127.0.0.1:8123/cap/original",
                    "http://127.0.0.1:8123/cap/original",
                ]
            || observed.after_identity != Some((false, true))
            || observed.stops != [2]
        {
            failures.push(format!("{case:?}: a repeated URL must preserve its new occurrence/session: {result:?}; {observed:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
