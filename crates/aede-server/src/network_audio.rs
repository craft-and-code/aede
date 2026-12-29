//! Explicit administrator-owned UPnP sessions, separate from PCM/history acknowledgement.
use super::*;
use std::net::Ipv4Addr;
use std::sync::Mutex as BlockingMutex;
use std::sync::atomic::AtomicBool;

const PLAYBACK_LEASE: Duration = Duration::from_secs(5);

pub(super) struct NetworkAudio {
    run: BlockingMutex<Option<Run>>,
    discovery: Arc<Semaphore>,
}
impl Default for NetworkAudio {
    fn default() -> Self {
        Self {
            run: BlockingMutex::new(None),
            discovery: Arc::new(Semaphore::new(1)),
        }
    }
}
struct CancellationGuard(Arc<AtomicBool>);
impl Drop for CancellationGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
pub(super) struct Run {
    id: u64,
    owner: String,
    cancelled: Arc<AtomicBool>,
    status: &'static str,
    failure: Option<&'static str>,
    last_seen: Instant,
    telemetry: Arc<aede_devices::NetworkTelemetry>,
}
impl Run {
    fn request_stop(&mut self) {
        if self.status == "running" {
            self.cancelled.store(true, Ordering::Release);
            self.status = "stopping";
        }
    }

    fn enforce_lease(&mut self, now: Instant) {
        if self.cancelled.load(Ordering::Acquire)
            || now.duration_since(self.last_seen) >= PLAYBACK_LEASE
        {
            self.request_stop();
        }
    }

    fn summary(&self) -> serde_json::Value {
        let mut value = serde_json::json!({"id": self.id, "status": self.status});
        if let Some(code) = self.failure {
            value["failure"] = code.into();
        }
        if self.status == "running"
            && !self.cancelled.load(Ordering::Acquire)
            && let Some(mut chain) = self.telemetry.snapshot()
        {
            chain["id"] = serde_json::json!(format!("network/{}/{}", self.id, chain["occurrence"]));
            value["audio_chain"] = chain;
        }
        value
    }
}

// Device errors can contain URLs and peer-provided strings. Only fixed categories cross the API.
fn receiver_failure(message: &str) -> &'static str {
    if message.starts_with("Cast TLS:") {
        "tls_failed"
    } else if message.starts_with("Cast connection:") || message.starts_with("device HTTP connect:")
    {
        "unreachable"
    } else if message.starts_with("selection exceeds the initial Google Cast") {
        "unsupported_media"
    } else if message.starts_with("another controller changed") {
        "session_changed"
    } else if message.starts_with("renderer is active;")
        || message.starts_with("Google Cast already has an application session;")
    {
        "receiver_busy"
    } else if message.contains("timed out") {
        "timeout"
    } else if message.starts_with("Cast receiver rejected")
        || message.starts_with("device HTTP status ")
    {
        "receiver_refused"
    } else if message.starts_with("Cast receiver reported a media error")
        || message.starts_with("renderer reported a transport error")
    {
        "media_failed"
    } else {
        "receiver_failed"
    }
}
impl NetworkAudio {
    pub(super) fn maintenance_ready(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, Option<Run>>, ApiError> {
        let held = self.run.lock().map_err(|_| unavailable())?;
        if held
            .as_ref()
            .is_some_and(|run| matches!(run.status, "running" | "stopping"))
        {
            return Err(error(
                StatusCode::CONFLICT,
                "library_restore_busy",
                "stop network playback before restoring",
            ));
        }
        Ok(held)
    }

    fn enforce_lease(&self, id: u64, cancelled: &AtomicBool) {
        if let Ok(mut held) = self.run.lock()
            && let Some(run) = held.as_mut().filter(|run| run.id == id)
        {
            run.enforce_lease(Instant::now());
        } else {
            cancelled.store(true, Ordering::Release);
        }
    }
    fn stop(&self, owner: &str, id: u64) -> Result<serde_json::Value, ApiError> {
        let mut held = self.run.lock().map_err(|_| unavailable())?;
        let run = held
            .as_mut()
            .filter(|run| run.id == id && run.owner == owner)
            .ok_or_else(|| {
                error(
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "network session not found",
                )
            })?;
        run.request_stop();
        Ok(run.summary())
    }
    fn snapshot(&self, owner: &str) -> Result<serde_json::Value, ApiError> {
        let mut run = self.run.lock().map_err(|_| unavailable())?;
        Ok(match run.as_mut().filter(|run| run.owner == owner) {
            Some(run) => {
                let now = Instant::now();
                run.enforce_lease(now);
                if run.status == "running" {
                    run.last_seen = now;
                }
                run.summary()
            }
            None => serde_json::Value::Null,
        })
    }
}
fn unavailable() -> ApiError {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "network_audio_unavailable",
        "network audio unavailable",
    )
}
fn shutting_down() -> ApiError {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "server_shutdown",
        "server is shutting down",
    )
}
fn owner(state: &ApiState, request: &Request) -> Result<auth::Principal, ApiError> {
    require_admin(state, request)?;
    let principal = auth::request_principal(request)?;
    if principal.role != aede_core::accounts::Role::Administrator {
        return Err(auth::unauthorized());
    }
    if request.uri().query().is_some_and(|query| !query.is_empty()) {
        return Err(super::invalid_query(
            "network audio accepts no query parameters",
        ));
    }
    Ok(principal)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Discovery {
    bind: Ipv4Addr,
    #[serde(default)]
    all: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inspection {
    bind: Ipv4Addr,
    device: String,
}
#[path = "network_audio_profile.rs"]
mod profile;
use profile::Playback;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stop {
    id: u64,
}
fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, ApiError> {
    serde_json::from_slice(bytes).map_err(|_| super::invalid_query("invalid network audio request"))
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/admin/v1/network-audio", get(status))
        .route("/api/admin/v1/network-audio/discover", post(discover))
        .route("/api/admin/v1/network-audio/play", post(play))
        .route("/api/admin/v1/network-audio/inspect", post(inspect))
        .route("/api/admin/v1/network-audio/stop", post(stop))
}
async fn status(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let principal = owner(&state, &request)?;
    super::jobs::administrative_body(&state, request, 0).await?;
    Ok(Json(
        state
            .network_audio
            .snapshot(auth::session_token(&principal))?,
    ))
}
async fn discover(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let principal = owner(&state, &request)?;
    let (_, bytes) = super::jobs::administrative_body(&state, request, 1024).await?;
    let input: Discovery = decode(&bytes)?;
    let permit = state
        .network_audio
        .discovery
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            error(
                StatusCode::CONFLICT,
                "network_audio_busy",
                "device discovery is busy",
            )
        })?;
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut items = Vec::new();
        let mut failures = Vec::new();
        match aede_devices::discover(input.bind) {
            Ok(rows) => {
                for row in rows {
                    for protocol in row.protocols {
                        if protocol == "upnp" || (input.all && protocol == "openhome") {
                            items.push(serde_json::json!({"name": row.name, "endpoint":row.location, "protocol":protocol}));
                        }
                    }
                }
            }
            Err(_) => failures.push("UPnP/OpenHome discovery failed"),
        }
        if input.all {
            match aede_devices::discover_cast(input.bind) {
                Ok(rows) => items.extend(rows.into_iter().map(|row| serde_json::json!({"name":row.name,"endpoint":row.location,"protocol":"googlecast"}))),
                Err(_) => failures.push("Cast discovery failed"),
            }
        }
        if items.is_empty() && !failures.is_empty() { return Err("discovery failed"); }
        Ok(serde_json::json!({"items":items,"errors":failures}))
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(|_| {
        error(
            StatusCode::BAD_REQUEST,
            "network_audio_discovery_failed",
            "network audio discovery failed; check the selected LAN interface",
        )
    })?;
    auth::recheck(&state, &principal)?;
    Ok(Json(result))
}
async fn inspect(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let principal = owner(&state, &request)?;
    let (_, bytes) = super::jobs::administrative_body(&state, request, 8192).await?;
    let input: Inspection = decode(&bytes)?;
    let _permit = state
        .network_audio
        .discovery
        .clone()
        .try_acquire_owned()
        .map_err(|_| unavailable())?;
    if input.device.len() > 4096 {
        return Err(super::invalid_query("invalid Cast endpoint"));
    }
    let fingerprint = tokio::task::spawn_blocking(move || {
        let _permit = _permit;
        aede_devices::inspect_cast_certificate(input.bind, &input.device)
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(|_| super::invalid_query("Cast certificate inspection failed"))?;
    auth::recheck(&state, &principal)?;
    Ok(Json(serde_json::json!({"sha256": fingerprint})))
}
async fn play(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut shutdown = state.shutdown.subscribe();
    let principal = owner(&state, &request)?;
    let (_, bytes) = super::jobs::administrative_body(
        &state,
        request,
        aede_audio::playback::MAX_PROFILE_BYTES + 1024 * 1024,
    )
    .await?;
    let input: Playback = decode(&bytes)?;
    if input.tracks.is_empty() || input.tracks.len() > 64 || input.device.len() > 4096 {
        return Err(super::invalid_query(
            "select 1 to 64 catalog tracks and one UPnP device",
        ));
    }
    // Keep source selection and session admission on one side of any complete restore.
    let _reload = tokio::select! {
        biased;
        _ = shutdown.recv() => return Err(shutting_down()),
        gate = state.reload_gate.lock() => gate,
    };
    auth::recheck(&state, &principal)?;
    let options = input
        .options()
        .map_err(|_| super::invalid_query("invalid network device options"))?;
    let processing = input
        .processing()
        .map_err(|_| super::invalid_query("invalid network DSP settings"))?;
    let sources = {
        let catalog = tokio::select! {
            biased;
            _ = shutdown.recv() => return Err(shutting_down()),
            catalog = state.catalog.read() => catalog,
        };
        let catalog = catalog.as_ref().ok_or_else(unavailable)?;
        input
            .tracks
            .iter()
            .map(|raw| {
                if raw.len() > 16384 {
                    return Err(super::invalid_query("invalid track reference"));
                }
                let reference = EntityRef::parse_token(raw)
                    .ok_or_else(|| super::invalid_query("invalid track reference"))?;
                super::playback_api::source_from_catalog(catalog, &reference).map_err(|_| {
                    super::invalid_query("track source unavailable; rescan the library")
                })
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    if sources
        .iter()
        .any(|s| s.sacd.is_some() || s.image_member.is_some())
    {
        return Err(super::invalid_query(
            "individual SACD tracks require native PCM or DoP playback",
        ));
    }
    // Source validation performs filesystem IO off the async executor.
    let sources = tokio::task::spawn_blocking(move || {
        sources
            .iter()
            .map(|source| {
                let expected = aede_core::user::PlaybackSource {
                    size: source.file.size,
                    mtime: source.file.mtime,
                    mtime_ns: Some(source.mtime_subseconds),
                };
                aede_devices::SelectedSource::from_expected(source.path.clone(), &expected)
                    .map_err(|_| "track source changed")
            })
            .collect::<Result<Vec<_>, &str>>()
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(|_| super::invalid_query("track source changed; rescan the library"))?;
    auth::recheck(&state, &principal)?;
    if !matches!(
        shutdown.try_recv(),
        Err(broadcast::error::TryRecvError::Empty)
    ) {
        return Err(shutting_down());
    }
    let id = state.next_task_id.fetch_add(1, Ordering::Relaxed);
    let cancelled = Arc::new(AtomicBool::new(false));
    {
        let mut held = state.network_audio.run.lock().map_err(|_| unavailable())?;
        if held
            .as_ref()
            .is_some_and(|run| matches!(run.status, "running" | "stopping"))
        {
            return Err(error(
                StatusCode::CONFLICT,
                "network_audio_busy",
                "a network session is already active",
            ));
        }
        *held = Some(Run {
            id,
            owner: auth::session_token(&principal).into(),
            cancelled: cancelled.clone(),
            status: "running",
            failure: None,
            last_seen: Instant::now(),
            telemetry: Arc::default(),
        });
    }
    tokio::spawn(supervise(
        state.clone(),
        principal,
        id,
        cancelled,
        (options, processing),
        sources,
        shutdown,
    ));
    Ok(Json(serde_json::json!({"id":id,"status":"running"})))
}
fn supervise(
    state: ApiState,
    principal: auth::Principal,
    id: u64,
    cancelled: Arc<AtomicBool>,
    output: (
        aede_devices::CastOptions,
        Option<aede_core::playback::network::PlaybackProfile>,
    ),
    sources: Vec<aede_devices::SelectedSource>,
    mut shutdown: crate::shutdown::Receiver,
) -> impl Future<Output = ()> + Send {
    // Keep the receiver captured before source preparation, including signals
    // delivered before this future receives its first poll.
    let cancel_on_drop = CancellationGuard(cancelled.clone());
    async move {
        let _cancel_on_drop = cancel_on_drop;
        if !matches!(
            shutdown.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ) {
            cancelled.store(true, Ordering::Release);
        }
        let (options, processing) = output;
        let flag = cancelled.clone();
        let telemetry = state.network_audio.run.lock().ok().and_then(|held| {
            held.as_ref()
                .filter(|run| run.id == id)
                .map(|run| run.telemetry.clone())
        });
        let Some(telemetry) = telemetry else {
            return;
        };
        let mut worker = tokio::task::spawn_blocking(move || {
            aede_devices::cast_selected_observed(options, sources, processing, flag, telemetry)
        });
        let identity = auth::SocketIdentity {
            session: Some(principal),
            administrative: false,
        };
        let authorization = async {
            let mut interval = tokio::time::interval(Duration::from_millis(500));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                if !auth::socket_live(&state, &identity).await {
                    return;
                }
            }
        };
        tokio::pin!(authorization);
        // A queued credential read cannot suspend shutdown or lease expiry.
        let mut lease = tokio::time::interval(Duration::from_millis(500));
        lease.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut shutdown_seen = false;
        let outcome = loop {
            tokio::select! {
                result = &mut worker => break result,
                _ = shutdown.recv(), if !shutdown_seen => { shutdown_seen = true; cancelled.store(true, Ordering::Release); },
                _ = &mut authorization, if !cancelled.load(Ordering::Acquire) => {
                    cancelled.store(true, Ordering::Release);
                }
                _ = lease.tick() => state.network_audio.enforce_lease(id, &cancelled),
            }
        };
        if let Ok(mut held) = state.network_audio.run.lock()
            && let Some(run) = held.as_mut().filter(|run| run.id == id)
        {
            run.failure = match &outcome {
                Ok(Ok(())) => None,
                Ok(Err(message)) => Some(receiver_failure(message)),
                Err(_) => Some("worker_failed"),
            };
            run.status = match (
                matches!(outcome, Ok(Ok(()))),
                cancelled.load(Ordering::Acquire),
            ) {
                (true, true) => "stopped",
                (true, false) => "completed",
                (false, true) => "stop_unconfirmed",
                (false, false) => "failed",
            };
        }
    }
}
async fn stop(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let principal = owner(&state, &request)?;
    let (_, bytes) = super::jobs::administrative_body(&state, request, 1024).await?;
    let input: Stop = decode(&bytes)?;
    Ok(Json(
        state
            .network_audio
            .stop(auth::session_token(&principal), input.id)?,
    ))
}

#[cfg(test)]
#[path = "network_audio_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "network_audio_identity_tests.rs"]
mod identity_tests;
