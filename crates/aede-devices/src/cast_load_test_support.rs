//! LOAD ownership evidence exercised through the real Cast envelope and controller.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Case {
    AmbiguousCancelled,
    AmbiguousThenOwn,
    AmbiguousThenLoading,
    BroadcastOwn,
    RepeatBroadcastWithoutMedia,
    RepeatUnicastWithoutMedia,
    RepeatBroadcastOwn,
    RepeatForeignInterleaving,
}
impl Case {
    fn ambiguous(self) -> bool {
        matches!(
            self,
            Self::AmbiguousCancelled | Self::AmbiguousThenOwn | Self::AmbiguousThenLoading
        )
    }
    fn repeated(self) -> bool {
        matches!(
            self,
            Self::RepeatBroadcastWithoutMedia
                | Self::RepeatUnicastWithoutMedia
                | Self::RepeatBroadcastOwn
                | Self::RepeatForeignInterleaving
        )
    }
}
#[derive(Debug, Default)]
pub(super) struct Observation {
    pub(super) before_identity: Option<(bool, bool)>,
    pub(super) after_identity: Option<(bool, bool)>,
    pub(super) loads: Vec<String>,
    pub(super) stops: Vec<u64>,
}
async fn emit<S: AsyncWrite + Unpin>(
    stream: &mut S,
    source: &str,
    destination: &str,
    namespace: &str,
    payload: Value,
) -> Result<(), String> {
    cast_wire::write(
        stream,
        &Message {
            source: source.into(),
            destination: destination.into(),
            namespace: namespace.into(),
            payload,
        },
    )
    .await
}
async fn probe<S: AsyncWrite + Unpin>(stream: &mut S, sender: &str) -> Result<(), String> {
    emit(
        stream,
        "receiver-0",
        sender,
        HEARTBEAT,
        json!({"type":"PING"}),
    )
    .await
}
async fn status<S: AsyncWrite + Unpin>(
    stream: &mut S,
    destination: &str,
    id: u64,
    row: Value,
) -> Result<(), String> {
    emit(
        stream,
        "web-test",
        destination,
        MEDIA,
        json!({"type":"MEDIA_STATUS", "requestId":id, "status":[row]}),
    )
    .await
}
async fn receiver<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    case: Case,
    live: bool,
    stop: watch::Sender<bool>,
    started: Arc<AtomicBool>,
    telemetry: Arc<crate::NetworkTelemetry>,
) -> Observation {
    let mut observation = Observation::default();
    let mut unproven = false;
    let mut media = Value::Null;
    let mut load_id = 0;
    let mut session = 0_u64;
    loop {
        let message = match timeout(Duration::from_secs(4), cast_wire::read(&mut stream)).await {
            Ok(Ok(message)) => message,
            _ => break,
        };
        let sender = message.source;
        let id = message.payload["requestId"].as_u64().unwrap_or(0);
        let sent = match message.payload["type"].as_str().unwrap() {
            "CONNECT" => continue,
            "PING" => emit(&mut stream, "receiver-0", &sender, HEARTBEAT, json!({"type":"PONG"})).await,
            "GET_STATUS" if message.namespace == RECEIVER => emit(&mut stream, "receiver-0", &sender, RECEIVER, json!({"type":"RECEIVER_STATUS", "requestId":id, "status":{"applications":[]}})).await,
            "LAUNCH" => emit(&mut stream, "receiver-0", &sender, RECEIVER, json!({"type":"RECEIVER_STATUS", "requestId":id, "status":{"applications":[{"appId":APPLICATION,"transportId":"web-test"}]}})).await,
            "LOAD" => {
                session += 1;
                load_id = id;
                media = message.payload["media"].clone();
                observation.loads.push(media["contentId"].as_str().unwrap().into());
                if case.ambiguous() || (case == Case::RepeatForeignInterleaving && session == 2) {
                    unproven = true;
                    if case == Case::RepeatForeignInterleaving {
                        // A different sender's broadcast invalidates the remembered URL
                        // before a colliding LOAD reply omits unchanged MediaInformation.
                        if status(&mut stream, "*", id + 1000, json!({"mediaSessionId":999,"playerState":"PLAYING","media":{"contentId":"http://127.0.0.1/foreign"}})).await.is_err() { break; }
                    }
                    if status(&mut stream, "*", id, json!({"mediaSessionId":999,"playerState":"PLAYING"})).await.is_err() { break; }
                } else {
                    let mut row = json!({"mediaSessionId":session,"playerState":"PLAYING"});
                    let omit = session == 2 && matches!(case, Case::RepeatBroadcastWithoutMedia | Case::RepeatUnicastWithoutMedia);
                    if !omit { row["media"] = media.clone(); }
                    let destination = if session == 2 && case == Case::RepeatUnicastWithoutMedia { sender.as_str() } else { "*" };
                    if status(&mut stream, destination, id, row).await.is_err() { break; }
                    if case.repeated() && session == 1 {
                        if status(&mut stream, "*", 0, json!({"mediaSessionId":session,"playerState":"IDLE","idleReason":"FINISHED"})).await.is_err() { break; }
                        continue;
                    }
                }
                probe(&mut stream, &sender).await
            }
            "PONG" => {
                // The probe followed the tested status on one ordered stream.
                // Its PONG proves that status was processed before this observation.
                let evidence = (started.load(Ordering::Acquire), telemetry.snapshot().is_some());
                if unproven {
                    observation.before_identity = Some(evidence);
                    unproven = false;
                    if case == Case::AmbiguousCancelled {
                        let _ = stop.send(true);
                        continue;
                    }
                    let row = if case == Case::AmbiguousThenLoading {
                        json!({"mediaSessionId":999,"playerState":"IDLE","idleReason":"INTERRUPTED","media":{"contentId":"http://127.0.0.1/previous"},"extendedStatus":{"playerState":"LOADING","mediaSessionId":session,"media":media}})
                    } else { json!({"mediaSessionId":session,"playerState":"PLAYING","media":media}) };
                    if status(&mut stream, "*", load_id, row).await.is_err() { break; }
                    if case == Case::AmbiguousThenLoading && status(&mut stream, "*", 0, json!({"mediaSessionId":session,"playerState":"PLAYING"})).await.is_err() { break; }
                    probe(&mut stream, &sender).await
                } else {
                    observation.after_identity = Some(evidence);
                    if live {
                        status(&mut stream, "*", 0, json!({"mediaSessionId":session,"playerState":"IDLE","idleReason":"FINISHED"})).await
                    } else {
                        let _ = stop.send(true);
                        continue;
                    }
                }
            }
            "GET_STATUS" => status(&mut stream, &sender, id, json!({"mediaSessionId":session,"playerState":"PLAYING","media":media})).await,
            "STOP" => {
                let stopped = message.payload["mediaSessionId"].as_u64().unwrap();
                observation.stops.push(stopped);
                status(&mut stream, &sender, id, json!({"mediaSessionId":stopped,"playerState":"IDLE"})).await
            }
            kind => panic!("unexpected Cast command: {kind}"),
        };
        if sent.is_err() {
            break;
        }
    }
    observation
}

pub(super) async fn exercise(case: Case, live: bool) -> (Result<(), String>, Observation) {
    let count = if case.repeated() { 2 } else { 1 };
    let telemetry = Arc::new(crate::NetworkTelemetry::default());
    telemetry.prepare(vec![json!({"scope":"original_file"}); count]);
    // Prefetched bytes cannot establish ownership without a matching Cast status.
    for index in 0..count {
        telemetry.sent(index, 32);
    }
    let started = Arc::new(AtomicBool::new(false));
    let (stream, peer) = tokio::io::duplex(8192);
    let (stop, signal) = watch::channel(false);
    let peer = tokio::spawn(receiver(
        peer,
        case,
        live,
        stop,
        started.clone(),
        telemetry.clone(),
    ));
    let mut track = crate::test_support::track();
    if live {
        track.mime = "application/vnd.apple.mpegurl";
    }
    let tracks = vec![track; count];
    let urls = vec![
        if live {
            "http://127.0.0.1:8123/cap/live.m3u8".into()
        } else {
            "http://127.0.0.1:8123/cap/original".into()
        };
        count
    ];
    let result = if live {
        // This is the same acquisition path used by live() after pinned TLS admission.
        let mut controller = Controller::new(stream, "sender-live-test".into());
        controller.telemetry = Some(telemetry);
        let result = timeout(
            Duration::from_secs(8),
            controller.play(&tracks, &urls, false, true, Some(&started)),
        )
        .await
        .unwrap();
        drop(controller);
        result
    } else {
        timeout(
            Duration::from_secs(8),
            run_stream_observed(stream, &tracks, &urls, false, signal, Some(telemetry)),
        )
        .await
        .unwrap()
    };
    (result, peer.await.unwrap())
}
