//! Scripted test-only receiver with the same bounded Cast envelope as the sender.

use super::*;

#[derive(Clone, Copy)]
pub(super) enum Scenario {
    Finish,
    Busy,
    Existing(&'static str),
    Refuse,
    Foreign,
    InitialForeign,
    Wait,
    Live,
    LiveLoading,
    Buffering { live: bool },
    LiveRefuse,
    LiveRefuseAfterLoading,
}

pub(super) async fn receiver<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    scenario: Scenario,
    loaded: Option<tokio::sync::oneshot::Sender<()>>,
) -> Vec<String> {
    receiver_with_original(stream, scenario, loaded, None).await
}

pub(super) async fn receiver_with_original<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    scenario: Scenario,
    loaded: Option<tokio::sync::oneshot::Sender<()>>,
    original: Option<Vec<u8>>,
) -> Vec<String> {
    let mut events = Vec::new();
    let mut occurrence = 0;
    let mut loaded = loaded;
    loop {
        let message = match timeout(Duration::from_secs(4), cast_wire::read(&mut stream)).await {
            Ok(Ok(message)) => message,
            Ok(Err(_)) => break,
            Err(_) => panic!("sender stopped making progress: {events:?}"),
        };
        let kind = message.payload["type"].as_str().unwrap().to_owned();
        let id = message.payload["requestId"].clone();
        let sender = message.source.clone();
        let (namespace, source, payload) = match kind.as_str() {
            "CONNECT" => {
                events.push(format!("CONNECT:{}", message.destination));
                continue;
            }
            "PING" => (HEARTBEAT, "receiver-0", json!({"type":"PONG"})),
            "PONG" => continue,
            "GET_STATUS" if message.namespace == RECEIVER => {
                let apps = if matches!(scenario, Scenario::Busy) {
                    json!([{"appId":"OTHER", "transportId":"web-old"}])
                } else if matches!(scenario, Scenario::Existing(_)) {
                    json!([{ "appId": APPLICATION, "transportId":"web-test" }])
                } else {
                    json!([])
                };
                (
                    RECEIVER,
                    "receiver-0",
                    json!({"type":"RECEIVER_STATUS", "requestId":id, "status":{"applications":apps}}),
                )
            }
            "LAUNCH" => {
                assert_eq!(message.payload["appId"], APPLICATION);
                events.push("LAUNCH".into());
                (
                    RECEIVER,
                    "receiver-0",
                    json!({"type":"RECEIVER_STATUS", "requestId":id,
                    "status":{"applications":[{"appId":APPLICATION, "transportId":"web-test"}]}}),
                )
            }
            "LOAD" => {
                assert_eq!(message.destination, "web-test");
                assert_eq!(message.namespace, MEDIA);
                assert_eq!(message.payload["autoplay"], true);
                if matches!(
                    scenario,
                    Scenario::Live
                        | Scenario::LiveLoading
                        | Scenario::Buffering { live: true }
                        | Scenario::LiveRefuse
                        | Scenario::LiveRefuseAfterLoading
                ) {
                    assert_eq!(
                        message.payload["media"]["contentType"],
                        "application/vnd.apple.mpegurl"
                    );
                    assert_eq!(message.payload["media"]["streamType"], "LIVE");
                    assert_eq!(message.payload["media"]["duration"], -1);
                    if matches!(scenario, Scenario::Live) {
                        assert_eq!(message.payload["media"]["hlsSegmentFormat"], "fmp4");
                        assert_eq!(message.payload["media"]["hlsVideoSegmentFormat"], "fmp4");
                        assert!(message.payload.get("currentTime").is_none());
                    }
                    assert_eq!(message.payload["media"]["metadata"]["metadataType"], 0);
                } else {
                    assert_eq!(message.payload["media"]["contentType"], "audio/flac");
                    assert_eq!(message.payload["currentTime"], 0);
                    assert!(message.payload["media"].get("hlsSegmentFormat").is_none());
                    assert!(
                        message.payload["media"]
                            .get("hlsVideoSegmentFormat")
                            .is_none()
                    );
                }
                if let Some(expected) = &original {
                    let url = message.payload["media"]["contentId"].as_str().unwrap();
                    let (address, path) = url
                        .strip_prefix("http://")
                        .unwrap()
                        .split_once('/')
                        .unwrap();
                    let mut http = tokio::net::TcpStream::connect(address).await.unwrap();
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    http.write_all(format!("GET /{path} HTTP/1.1\r\nHost: {address}\r\nOrigin: https://www.gstatic.com\r\n\r\n").as_bytes()).await.unwrap();
                    let mut body = Vec::new();
                    timeout(Duration::from_secs(3), http.read_to_end(&mut body))
                        .await
                        .unwrap()
                        .unwrap();
                    assert!(body.starts_with(b"HTTP/1.1 200"));
                    let at = body
                        .windows(4)
                        .position(|part| part == b"\r\n\r\n")
                        .unwrap()
                        + 4;
                    assert_eq!(&body[at..], expected);
                }
                events.push(format!(
                    "LOAD:{}",
                    message.payload["media"]["contentId"].as_str().unwrap()
                ));
                occurrence += 1;
                if matches!(scenario, Scenario::Refuse | Scenario::LiveRefuse) {
                    (
                        MEDIA,
                        "web-test",
                        json!({
                            "type":"LOAD_FAILED", "requestId":id, "detailedErrorCode":104,
                            "reason":"http://127.0.0.1/private-cap/index.m3u8",
                            "error":{"detailedErrorCode":999, "playerErrorCode":4001, "message":"private-cap"}
                        }),
                    )
                } else {
                    let mut status = json!({"type":"MEDIA_STATUS", "requestId":id,
                        "status":[{"mediaSessionId":occurrence, "playerState":if matches!(scenario, Scenario::Buffering { .. }) { "BUFFERING" } else { "PLAYING" }, "media":message.payload["media"]}]});
                    if matches!(
                        scenario,
                        Scenario::LiveLoading | Scenario::LiveRefuseAfterLoading
                    ) {
                        status["status"][0]["playerState"] = "IDLE".into();
                        status["status"][0]["idleReason"] = "INTERRUPTED".into();
                        status["status"][0]["extendedStatus"] = json!({
                            "playerState":"LOADING", "mediaSessionId":occurrence,
                            "media":message.payload["media"]
                        });
                        status["status"][0]["mediaSessionId"] = (occurrence + 100).into();
                        status["status"][0]["media"]["contentId"] =
                            "http://127.0.0.1/previous".into();
                    }
                    if matches!(scenario, Scenario::InitialForeign) {
                        status["status"][0]["media"]["contentId"] =
                            json!("http://127.0.0.1/foreign");
                    }
                    cast_wire::write(
                        &mut stream,
                        &Message {
                            source: "web-test".into(),
                            destination: sender.clone(),
                            namespace: MEDIA.into(),
                            payload: status,
                        },
                    )
                    .await
                    .unwrap();
                    match scenario {
                        Scenario::LiveRefuseAfterLoading => (
                            MEDIA,
                            "web-test",
                            json!({
                                "type":"LOAD_FAILED", "requestId":id, "reason":"GENERIC_LOAD_ERROR",
                                "detailedErrorCode":411, "playerErrorCode":4017, "severity":2,
                                "customData":{"source":"private-cap"}
                            }),
                        ),
                        Scenario::Wait
                        | Scenario::Live
                        | Scenario::LiveLoading
                        | Scenario::Buffering { .. }
                        | Scenario::InitialForeign => continue,
                        Scenario::Foreign => (
                            MEDIA,
                            "web-test",
                            json!({"type":"MEDIA_STATUS", "status":[{"mediaSessionId":999, "playerState":"PLAYING"}]}),
                        ),
                        _ => (
                            MEDIA,
                            "web-test",
                            json!({"type":"MEDIA_STATUS", "status":[{"mediaSessionId":occurrence, "playerState":"IDLE", "idleReason":"FINISHED"}]}),
                        ),
                    }
                }
            }
            "GET_STATUS" if occurrence == 0 && matches!(scenario, Scenario::Existing(_)) => {
                let Scenario::Existing(state) = scenario else {
                    unreachable!()
                };
                events.push("CHECK_EXISTING".into());
                let status = match state {
                    "EMPTY" => json!([]),
                    "MALFORMED" => json!([{}]),
                    "MULTIPLE" => json!([{"playerState":"IDLE"}, {"playerState":"PLAYING"}]),
                    "QUEUED" => json!([{"playerState":"IDLE", "loadingItemId":2}]),
                    _ => json!([{"mediaSessionId":77, "playerState":state}]),
                };
                (
                    MEDIA,
                    "web-test",
                    json!({"type":"MEDIA_STATUS", "requestId":id, "status":status}),
                )
            }
            "GET_STATUS" => {
                if matches!(scenario, Scenario::LiveLoading) {
                    events.push("PLAYING_STATUS".into());
                }
                if let Some(signal) = loaded.take() {
                    let _ = signal.send(());
                }
                (
                    MEDIA,
                    "web-test",
                    json!({"type":"MEDIA_STATUS", "requestId":id,
                    "status":[{"mediaSessionId":occurrence, "playerState":if matches!(scenario, Scenario::Buffering { .. }) { "BUFFERING" } else { "PLAYING" }}]}),
                )
            }
            "STOP" => {
                assert_eq!(message.payload["mediaSessionId"], occurrence);
                events.push("STOP".into());
                if matches!(scenario, Scenario::LiveRefuseAfterLoading) {
                    (
                        MEDIA,
                        "web-test",
                        json!({"type":"INVALID_REQUEST","requestId":id,"reason":"INVALID_MEDIA_SESSION_ID"}),
                    )
                } else {
                    (
                        MEDIA,
                        "web-test",
                        json!({"type":"MEDIA_STATUS", "requestId":id,
                    "status":[{"mediaSessionId":occurrence, "playerState":"IDLE", "idleReason":"CANCELLED"}]}),
                    )
                }
            }
            _ => panic!("unexpected Cast command: {kind}"),
        };
        cast_wire::write(
            &mut stream,
            &Message {
                source: source.into(),
                destination: sender,
                namespace: namespace.into(),
                payload,
            },
        )
        .await
        .unwrap();
    }
    events
}

pub(super) async fn tls_receiver(
    scenario: Scenario,
) -> (String, String, tokio::task::JoinHandle<Vec<String>>) {
    use std::sync::Arc;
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
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = listener.local_addr().unwrap().to_string();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let tls = tokio_rustls::TlsAcceptor::from(Arc::new(config))
            .accept(socket)
            .await
            .unwrap();
        receiver(tls, scenario, None).await
    });
    (endpoint, pin, server)
}
