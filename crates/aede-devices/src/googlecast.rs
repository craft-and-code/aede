//! Explicit Cast V2 sender for original-file queues and caller-owned live HLS on the Default Media Receiver.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, timeout};

use super::{CastLiveReport, CastOptions, DeviceTrack, cast_tls, cast_wire};
use crate::cast_report::{PlayerState, Rejection};
use cast_wire::Message;

const CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const MEDIA: &str = "urn:x-cast:com.google.cast.media";
const APPLICATION: &str = "CC1AD845";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);

pub(super) fn endpoint(value: &str) -> Result<SocketAddrV4, String> {
    let address = if let Ok(ip) = value.parse::<Ipv4Addr>() {
        SocketAddrV4::new(ip, 8009)
    } else {
        value.parse::<SocketAddrV4>().map_err(
            |_| "Google Cast --device needs a literal IPv4 address, optionally followed by :PORT",
        )?
    };
    super::validate_ip(*address.ip())?;
    if address.port() == 0 {
        return Err("Google Cast needs a nonzero control port".into());
    }
    Ok(address)
}

pub(super) fn preflight(tracks: &[DeviceTrack]) -> Result<(), String> {
    for track in tracks {
        let p = &track.properties;
        let supported = matches!(
            (p.container.as_str(), p.codec.as_str()),
            ("flac", "flac")
                | ("mp3", "mp3")
                | ("ogg", "vorbis" | "opus")
                | ("opus", "opus")
                | ("wav" | "wave", "pcm")
                | ("mp4" | "m4a", "aac")
                | ("aac" | "adts", "aac")
        );
        let lossless = matches!(p.codec.as_str(), "flac" | "pcm");
        let maximum_rate = if lossless { 96_000 } else { 48_000 };
        if !supported
            || !matches!(p.channels, Some(1 | 2))
            || !p
                .sample_rate
                .is_some_and(|rate| rate > 0 && rate <= maximum_rate)
            || (lossless && !p.bit_depth.is_some_and(|bits| bits > 0 && bits <= 24))
        {
            return Err("selection exceeds the initial Google Cast mono/stereo codec, rate or precision profile; the requested network format is not supported".into());
        }
    }
    Ok(())
}

struct ReaderTask(tokio::task::JoinHandle<()>);
impl Drop for ReaderTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

// Summarize only owned media statuses, without retaining receiver payloads or URLs.
struct LoadProgress {
    sent: Instant,
    statuses: u32,
    last: Option<PlayerState>,
    has_played: bool,
    rebuffering_count: u32,
}

impl LoadProgress {
    fn observe(&mut self, status: &Value) {
        self.statuses = self.statuses.saturating_add(1);
        let state = PlayerState::from_status(status);
        if self.has_played && state == PlayerState::Buffering && self.last != Some(state) {
            self.rebuffering_count = self.rebuffering_count.saturating_add(1);
        }
        self.has_played |= state == PlayerState::Playing;
        self.last = Some(state);
    }
}

struct Controller {
    telemetry: Option<std::sync::Arc<crate::NetworkTelemetry>>,
    writer: mpsc::Sender<(Message, oneshot::Sender<Result<(), String>>)>,
    messages: mpsc::Receiver<Result<Message, String>>,
    sender: String,
    request: u32,
    application: Option<String>,
    media_identity: Option<String>,
    session: Option<u64>,
    owns_application: bool,
    live_load: Option<LoadProgress>,
    rejection: Option<Rejection>,
    next_ping: Instant,
    last_pong: Instant,
    _reader: ReaderTask,
    _writer: ReaderTask,
}

impl Controller {
    fn new<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(stream: S, sender: String) -> Self {
        let (mut reader, mut writer) = tokio::io::split(stream);
        let (outgoing, mut writes) =
            mpsc::channel::<(Message, oneshot::Sender<Result<(), String>>)>(16);
        let writer_task = tokio::spawn(async move {
            while let Some((message, done)) = writes.recv().await {
                let result = timeout(
                    Duration::from_secs(2),
                    cast_wire::write(&mut writer, &message),
                )
                .await
                .unwrap_or_else(|_| Err("Cast write timed out".into()));
                let failed = result.is_err();
                let _ = done.send(result);
                if failed {
                    break;
                }
            }
        });
        let (tx, messages) = mpsc::channel(16);
        let task = tokio::spawn(async move {
            let mut window = Instant::now();
            let mut count = 0;
            loop {
                // One reader owns partial frames even while timers and cancellation
                // fire in the controller; dropping read_exact would lose framing.
                let message =
                    match timeout(Duration::from_secs(30), cast_wire::read(&mut reader)).await {
                        Ok(result) => result,
                        Err(_) => Err("Cast frame read timed out".into()),
                    };
                if window.elapsed() >= Duration::from_secs(1) {
                    window = Instant::now();
                    count = 0;
                }
                count += 1;
                if count > 256 {
                    let _ = tx
                        .send(Err("Cast message rate exceeds its limit".into()))
                        .await;
                    break;
                }
                let failed = message.is_err();
                if tx.send(message).await.is_err() || failed {
                    break;
                }
            }
        });
        Self {
            telemetry: None,
            writer: outgoing,
            messages,
            sender,
            request: 0,
            application: None,
            media_identity: None,
            session: None,
            owns_application: false,
            live_load: None,
            rejection: None,
            next_ping: Instant::now(),
            last_pong: Instant::now(),
            _reader: ReaderTask(task),
            _writer: ReaderTask(writer_task),
        }
    }

    async fn send(
        &mut self,
        destination: &str,
        namespace: &str,
        payload: Value,
    ) -> Result<(), String> {
        let (done, result) = oneshot::channel();
        timeout(Duration::from_secs(3), async {
            self.writer
                .send((
                    Message {
                        source: self.sender.clone(),
                        destination: destination.into(),
                        namespace: namespace.into(),
                        payload,
                    },
                    done,
                ))
                .await
                .map_err(|_| "Cast writer disconnected")?;
            result.await.map_err(|_| "Cast writer disconnected")?
        })
        .await
        .map_err(|_| "Cast write timed out".to_owned())?
    }

    async fn request(
        &mut self,
        destination: &str,
        namespace: &str,
        mut payload: Value,
    ) -> Result<u32, String> {
        self.request = self
            .request
            .checked_add(1)
            .ok_or("Cast request budget exhausted")?;
        payload["requestId"] = self.request.into();
        self.send(destination, namespace, payload).await?;
        Ok(self.request)
    }

    async fn next(&mut self, deadline: Instant) -> Result<Option<Message>, String> {
        loop {
            if Instant::now() >= deadline {
                return Ok(None);
            }
            if self.last_pong.elapsed() > Duration::from_secs(20) {
                return Err("Cast heartbeat timed out".into());
            }
            if Instant::now() >= self.next_ping {
                self.send("receiver-0", HEARTBEAT, json!({"type":"PING"}))
                    .await?;
                self.next_ping = Instant::now() + Duration::from_secs(5);
            }
            let message = tokio::select! {
                message = self.messages.recv() => message.ok_or("Cast receiver disconnected")??,
                _ = tokio::time::sleep_until(self.next_ping.min(deadline)) => continue,
            };
            if message.destination != self.sender && message.destination != "*" {
                continue;
            }
            let platform = message.source == "receiver-0";
            let application = self.application.as_deref() == Some(message.source.as_str());
            if message.namespace == HEARTBEAT && platform {
                match message.payload["type"].as_str() {
                    Some("PING") => {
                        self.send("receiver-0", HEARTBEAT, json!({"type":"PONG"}))
                            .await?;
                    }
                    Some("PONG") => self.last_pong = Instant::now(),
                    _ => return Err("invalid Cast heartbeat".into()),
                }
                continue;
            }
            if message.namespace == CONNECTION
                && (platform || application)
                && message.payload["type"] == "CLOSE"
            {
                return Err("Cast receiver closed the channel".into());
            }
            if (message.namespace == RECEIVER && platform)
                || (message.namespace == MEDIA && application)
            {
                return Ok(Some(message));
            }
        }
    }

    async fn reply(
        &mut self,
        id: u32,
        namespace: &str,
        kind: &str,
        deadline: Instant,
        expected_content: Option<&str>,
    ) -> Result<Value, String> {
        for _ in 0..256 {
            let message = self.next(deadline).await?.ok_or("Cast status timed out")?;
            let correlated = message.payload["requestId"].as_u64() == Some(u64::from(id));
            if message.namespace == MEDIA
                && message.payload["type"] == "MEDIA_STATUS"
                && (message.destination == "*" || correlated)
            {
                // Broadcast IDs can belong to another sender. Retain explicit content
                // across unchanged repeats, but never let an old unicast poll replace it.
                if let Ok(status) = media_status(&message.payload) {
                    if let Some(media) = media_field(status, "media") {
                        self.media_identity = media["contentId"].as_str().map(str::to_owned);
                    }
                } else {
                    self.media_identity = None;
                }
            }
            if message.namespace != namespace || !correlated {
                continue;
            }
            if message.payload["type"] != kind {
                return Err(self.receiver_error(
                    &message.payload,
                    "Cast receiver rejected the requested operation",
                ));
            }
            if expected_content.is_some_and(|url| self.media_identity.as_deref() != Some(url)) {
                let status = media_status(&message.payload)?;
                if media_field(status, "media").is_some() {
                    self.owns_application = false;
                    return Err("Cast media identity changed".into());
                }
                // An identity-free broadcast cannot assign a session to this LOAD.
                continue;
            }
            return Ok(message.payload);
        }
        Err("Cast status message budget exceeded".into())
    }

    fn receiver_error(&mut self, payload: &Value, context: &str) -> String {
        let rejection = Rejection::receiver(payload);
        self.rejection = Some(rejection);
        format!("{context} ({rejection})")
    }

    async fn connect_application(&mut self, transport: &str) -> Result<(), String> {
        self.application = Some(transport.to_owned());
        self.media_identity = None;
        self.send(
            transport,
            CONNECTION,
            json!({"type":"CONNECT", "origin":{}}),
        )
        .await
    }

    async fn play(
        &mut self,
        tracks: &[DeviceTrack],
        urls: &[String],
        replace: bool,
        live: bool,
        started: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<(), String> {
        self.send(
            "receiver-0",
            CONNECTION,
            json!({"type":"CONNECT", "origin":{}}),
        )
        .await?;
        let id = self
            .request("receiver-0", RECEIVER, json!({"type":"GET_STATUS"}))
            .await?;
        let status = self
            .reply(
                id,
                RECEIVER,
                "RECEIVER_STATUS",
                Instant::now() + REQUEST_TIMEOUT,
                None,
            )
            .await?;
        let apps = applications(&status)?;
        let occupied = "Google Cast already has an application session; use --replace only to explicitly replace its playback";
        let transport = if !apps.is_empty() && !replace {
            if apps.len() != 1 || apps[0]["appId"] != APPLICATION {
                return Err(occupied.into());
            }
            let transport = routing_id(&apps[0]["transportId"])?;
            self.connect_application(&transport).await?;
            let id = self
                .request(&transport, MEDIA, json!({"type":"GET_STATUS"}))
                .await?;
            let status = self
                .reply(
                    id,
                    MEDIA,
                    "MEDIA_STATUS",
                    Instant::now() + REQUEST_TIMEOUT,
                    None,
                )
                .await?;
            if !idle_receiver(&status) {
                return Err(occupied.into());
            }
            // A failed/stopped LOAD can leave the Default Media Receiver open with no playback.
            // Reuse that idle transport without relaunching an app or stopping a foreign session.
            transport
        } else {
            let id = self
                .request(
                    "receiver-0",
                    RECEIVER,
                    json!({"type":"LAUNCH", "appId": APPLICATION}),
                )
                .await?;
            // From this point LAUNCH may have taken effect even if its reply is lost.
            // Never STOP receiver-0 indiscriminately: it may now host somebody else.
            let status = self
                .reply(
                    id,
                    RECEIVER,
                    "RECEIVER_STATUS",
                    Instant::now() + Duration::from_secs(30),
                    None,
                )
                .await?;
            let app = applications(&status)?
                .iter()
                .find(|app| app["appId"] == APPLICATION)
                .ok_or("Cast Default Media Receiver did not launch")?;
            let transport = routing_id(&app["transportId"])?;
            self.connect_application(&transport).await?;
            transport
        };
        // Only polls allocate IDs between LOADs, so one range per occurrence
        // retains correlation without growing with playback duration.
        let mut retired_polls: Vec<(u32, u32)> = Vec::new();
        for (index, (track, url)) in tracks.iter().zip(urls).enumerate() {
            if let Some(t) = &self.telemetry {
                t.clear();
            }
            self.session = None;
            self.owns_application = true;
            let mut load = json!({
                "type":"LOAD", "autoplay":true,
                "media": {"contentId":url, "contentType":track.mime, "streamType":if live { "LIVE" } else { "BUFFERED" },
                    "metadata":{"metadataType":if live { 0 } else { 3 }, "title":track.title}}
            });
            if live {
                // The native source muxes both tracks in fragmented MP4, not transport streams.
                load["media"]["hlsSegmentFormat"] = "fmp4".into();
                load["media"]["hlsVideoSegmentFormat"] = "fmp4".into();
                load["media"]["duration"] = (-1).into();
                // Omitting currentTime starts at the live edge after the rolling window has advanced.
            } else {
                load["currentTime"] = 0.into();
            }
            let id = self.request(&transport, MEDIA, load).await?;
            if live {
                self.live_load = Some(LoadProgress {
                    sent: Instant::now(),
                    statuses: 0,
                    last: None,
                    has_played: false,
                    rebuffering_count: 0,
                });
            }
            let startup_deadline = Instant::now() + Duration::from_secs(30);
            let status = self
                .reply(id, MEDIA, "MEDIA_STATUS", startup_deadline, Some(url))
                .await?;
            let first = media_status(&status)?;
            let session = media_field(first, "mediaSessionId")
                .and_then(Value::as_u64)
                .filter(|id| *id > 0)
                .ok_or("Cast media session ID is missing")?;
            if let Err(error) = check_content(first, url) {
                self.owns_application = false;
                return Err(error);
            }
            self.session = Some(session);
            if let Some(progress) = &mut self.live_load {
                progress.observe(first);
            }
            let mut playing = first["playerState"] == "PLAYING";
            if playing && let Some(started) = started {
                started.store(true, std::sync::atomic::Ordering::Release);
            }
            let mut finished = playback_state(first, &mut self.rejection)?;
            if let Some(t) = &self.telemetry {
                t.confirm(index, observed_state(first));
            }
            let mut next_poll = Instant::now() + Duration::from_secs(2);
            let mut last_status = Instant::now();
            let mut polls = None;
            while !finished {
                if !playing && Instant::now() >= startup_deadline {
                    return Err(if live {
                        "Cast live start timed out before PLAYING acknowledgement".into()
                    } else {
                        "Cast start timed out before PLAYING acknowledgement".into()
                    });
                }
                if Instant::now() >= next_poll {
                    let id = self
                        .request(
                            &transport,
                            MEDIA,
                            json!({"type":"GET_STATUS", "mediaSessionId":session}),
                        )
                        .await?;
                    polls.get_or_insert((id, id)).1 = id;
                    next_poll = Instant::now() + Duration::from_secs(2);
                }
                let mut deadline = next_poll.min(last_status + REQUEST_TIMEOUT);
                if !playing {
                    deadline = deadline.min(startup_deadline);
                }
                let message = match self.next(deadline).await? {
                    Some(message) => message,
                    None if last_status.elapsed() >= REQUEST_TIMEOUT => {
                        return Err("Cast media status timed out".into());
                    }
                    None => continue,
                };
                if message.namespace == RECEIVER {
                    if !applications(&message.payload)?
                        .iter()
                        .any(|app| app["appId"] == APPLICATION && app["transportId"] == transport)
                    {
                        self.owns_application = false;
                        return Err("another controller changed the Cast application".into());
                    }
                    continue;
                }
                // Broadcasts can carry another sender's colliding request ID;
                // only unicast replies identify our retired occurrence polls.
                if message.destination == self.sender
                    && message.payload["requestId"].as_u64().is_some_and(|id| {
                        retired_polls.iter().any(|(first, last)| {
                            (u64::from(*first)..=u64::from(*last)).contains(&id)
                        })
                    })
                {
                    continue;
                }
                if message.payload["type"] != "MEDIA_STATUS" {
                    return Err(self
                        .receiver_error(&message.payload, "Cast receiver reported a media error"));
                }
                let status = media_status(&message.payload)?;
                if media_field(status, "mediaSessionId").and_then(Value::as_u64) != Some(session) {
                    self.owns_application = false;
                    return Err("another controller changed the Cast media session".into());
                }
                if check_content(status, url).is_err() {
                    self.owns_application = false;
                    return Err("another controller changed the Cast media".into());
                }
                if let Some(progress) = &mut self.live_load {
                    progress.observe(status);
                }
                last_status = Instant::now();
                if status["playerState"] == "PLAYING" {
                    playing = true;
                    if let Some(started) = started {
                        started.store(true, std::sync::atomic::Ordering::Release);
                    }
                }
                finished = playback_state(status, &mut self.rejection)?;
                if let Some(t) = &self.telemetry {
                    t.confirm(index, observed_state(status));
                }
            }
            if let Some(polls) = polls {
                retired_polls.push(polls);
            }
        }
        self.owns_application = false;
        Ok(())
    }

    async fn stop(&mut self) -> Result<(), String> {
        if !self.owns_application {
            return Ok(());
        }
        if let (Some(transport), Some(session)) = (self.application.clone(), self.session) {
            let id = self
                .request(
                    &transport,
                    MEDIA,
                    json!({"type":"STOP", "mediaSessionId":session}),
                )
                .await?;
            let reply = self
                .reply(
                    id,
                    MEDIA,
                    "MEDIA_STATUS",
                    Instant::now() + Duration::from_secs(2),
                    None,
                )
                .await?;
            let status = media_status(&reply)?;
            if status["mediaSessionId"].as_u64() != Some(session) || status["playerState"] != "IDLE"
            {
                return Err("Cast receiver did not confirm Stop for the owned session".into());
            }
        } else {
            return Err(
                "Cast load may have started, but no media session is available to confirm Stop"
                    .into(),
            );
        }
        Ok(())
    }
}

fn applications(payload: &Value) -> Result<&[Value], String> {
    let status = payload
        .get("status")
        .filter(|status| status.is_object())
        .ok_or("invalid Cast receiver status")?;
    match status.get("applications") {
        None => Ok(&[]),
        Some(value) => value
            .as_array()
            .filter(|apps| apps.len() <= 16)
            .map(Vec::as_slice)
            .ok_or_else(|| "invalid Cast application list".into()),
    }
}

fn routing_id(value: &Value) -> Result<String, String> {
    let text = value.as_str().ok_or("missing Cast application transport")?;
    if text.is_empty()
        || text.len() > 128
        || !text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        || text == "receiver-0"
        || text == "*"
    {
        return Err("invalid Cast application transport".into());
    }
    Ok(text.into())
}

fn idle_receiver(payload: &Value) -> bool {
    match payload["status"].as_array().map(Vec::as_slice) {
        Some([]) => true,
        Some([status]) => {
            status["playerState"] == "IDLE"
                && [
                    "loadingItemId",
                    "preloadedItemId",
                    "currentItemId",
                    "items",
                    "queueData",
                    "extendedStatus",
                ]
                .iter()
                .all(|key| status.get(key).is_none_or(Value::is_null))
        }
        _ => false,
    }
}

fn media_status(payload: &Value) -> Result<&Value, String> {
    let statuses = payload["status"]
        .as_array()
        .filter(|statuses| statuses.len() == 1)
        .ok_or("Cast media status must describe exactly one session")?;
    statuses
        .first()
        .filter(|status| status.is_object())
        .ok_or_else(|| "invalid Cast media status".into())
}

fn media_field<'a>(status: &'a Value, field: &str) -> Option<&'a Value> {
    // CAF overlays these fields while the main status may still describe the old media.
    (status["playerState"] == "IDLE" && status["extendedStatus"]["playerState"] == "LOADING")
        .then_some(&status["extendedStatus"])
        .and_then(|extended| extended.get(field))
        .or_else(|| status.get(field))
}

fn check_content(status: &Value, url: &str) -> Result<(), String> {
    if let Some(media) = media_field(status, "media")
        && media["contentId"].as_str() != Some(url)
    {
        return Err("Cast media identity changed".into());
    }
    Ok(())
}

fn playback_state(status: &Value, rejection: &mut Option<Rejection>) -> Result<bool, String> {
    match status["playerState"].as_str() {
        Some("PLAYING" | "BUFFERING" | "PAUSED") => Ok(false),
        // CAF's extended LOADING state overrides IDLE and its previous idleReason.
        Some("IDLE") if status["extendedStatus"]["playerState"] == "LOADING" => Ok(false),
        Some("IDLE") if status["idleReason"] == "FINISHED" => Ok(true),
        Some("IDLE") => {
            let idle = Rejection::idle(status);
            *rejection = Some(idle);
            Err(format!(
                "Cast playback ended without a FINISHED acknowledgement ({idle})"
            ))
        }
        _ => Err("invalid Cast playback state".into()),
    }
}

async fn cancelled(signal: &mut watch::Receiver<bool>) {
    loop {
        if *signal.borrow() || signal.changed().await.is_err() {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_observed(
    bind: Ipv4Addr,
    target: &str,
    pin: &str,
    tracks: &[DeviceTrack],
    urls: &[String],
    replace: bool,
    mut shutdown: watch::Receiver<bool>,
    telemetry: Option<std::sync::Arc<crate::NetworkTelemetry>>,
) -> Result<(), String> {
    preflight(tracks)?;
    let peer = endpoint(target)?;
    let stream = tokio::select! {
        biased;
        _ = cancelled(&mut shutdown) => return Ok(()),
        result = cast_tls::connect(bind, *peer.ip(), peer.port(), cast_tls::parse_pin(pin)?) => result?,
    };
    run_stream_observed(stream, tracks, urls, replace, shutdown, telemetry).await
}

#[cfg(test)]
async fn run_stream<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
    tracks: &[DeviceTrack],
    urls: &[String],
    replace: bool,
    shutdown: watch::Receiver<bool>,
) -> Result<(), String> {
    run_stream_observed(stream, tracks, urls, replace, shutdown, None).await
}
async fn run_stream_observed<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
    tracks: &[DeviceTrack],
    urls: &[String],
    replace: bool,
    mut shutdown: watch::Receiver<bool>,
    telemetry: Option<std::sync::Arc<crate::NetworkTelemetry>>,
) -> Result<(), String> {
    if tracks.is_empty() || tracks.len() > 64 || tracks.len() != urls.len() {
        return Err("Cast playback needs one to 64 tracks and matching media URLs".into());
    }
    let sender = format!("sender-{}", aede_core::accounts::random_token()?);
    let mut controller = Controller::new(stream, sender);
    controller.telemetry = telemetry;
    let result = tokio::select! {
        biased;
        _ = cancelled(&mut shutdown) => Ok(()),
        result = controller.play(tracks, urls, replace, false, None) => result,
    };
    if let Some(t) = &controller.telemetry {
        t.clear();
    }
    match timeout(Duration::from_secs(3), controller.stop()).await {
        Ok(Ok(())) => result,
        stop => {
            let error = match stop {
                Ok(Err(error)) => error,
                _ => "Cast Stop timed out".into(),
            };
            match result {
                Ok(()) => Err(error),
                Err(playback) => Err(format!("{playback}; {error}")),
            }
        }
    }
}

#[cfg(test)]
#[path = "googlecast_tests.rs"]
mod tests;

/// Reuse ownership, TLS pinning, heartbeat and bounded Stop for an explicitly supplied live HLS source.
pub(super) async fn live(
    options: &CastOptions,
    url: &str,
    mut shutdown: watch::Receiver<bool>,
    started: &std::sync::atomic::AtomicBool,
    report: &mut CastLiveReport,
) -> Result<(), String> {
    let peer = endpoint(&options.device)?;
    let pin = options
        .certificate_sha256
        .as_deref()
        .ok_or("missing Cast certificate pin")?;
    let stream = tokio::select! {
        biased;
        _ = cancelled(&mut shutdown) => return Ok(()),
        result = cast_tls::connect(options.bind, *peer.ip(), peer.port(), cast_tls::parse_pin(pin)?) => result?,
    };
    let mut controller = Controller::new(
        stream,
        format!("sender-{}", aede_core::accounts::random_token()?),
    );
    let tracks = [DeviceTrack {
        path: std::path::PathBuf::new(),
        title: "Phémios".into(),
        mime: "application/vnd.apple.mpegurl",
        properties: Default::default(),
    }];
    let urls = [url.to_owned()];
    let result = tokio::select! {
        biased;
        _ = cancelled(&mut shutdown) => Ok(()),
        result = controller.play(&tracks, &urls, options.replace, true, Some(started)) => result,
    };
    report.playback = controller.rejection.take();
    let result = if let Some(progress) = &controller.live_load {
        let elapsed = u64::try_from(progress.sent.elapsed().as_millis()).unwrap_or(u64::MAX);
        report.elapsed_ms = Some(elapsed);
        report.media_status_count = Some(progress.statuses);
        report.last_player_state = progress.last;
        report.rebuffering_count = Some(progress.rebuffering_count);
        result.map_err(|error| {
            let last = progress
                .last
                .map_or_else(|| "none".to_owned(), |state| state.to_string());
            format!(
                "{error} [{elapsed} ms after LOAD, MEDIA_STATUS={}, last={last}]",
                progress.statuses
            )
        })
    } else {
        result
    };
    let stop = timeout(Duration::from_secs(3), controller.stop()).await;
    report.stop = controller.rejection;
    report.stop_unconfirmed = !matches!(stop, Ok(Ok(())));
    match stop {
        Ok(Ok(())) => result,
        stop => {
            let stop = match stop {
                Ok(Err(error)) => format!("Cast live Stop was not confirmed: {error}"),
                _ => "Cast live Stop was not confirmed: timed out".into(),
            };
            match result {
                Ok(()) => Err(stop),
                Err(playback) => Err(format!("{playback}; {stop}")),
            }
        }
    }
}

fn observed_state(status: &Value) -> &'static str {
    match status["playerState"].as_str() {
        Some("PLAYING") => "playing",
        Some("PAUSED") => "paused",
        _ => "pending",
    }
}
