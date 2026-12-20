//! Bounded original or shared-DSP media transport, without claiming a transfer was played.
//! Client-declared scrobbles use the separate personal-store contract.

use std::fs::{self, File, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use aede_core::clock;
use aede_core::user::EntityRef;
use aede_devices::original::ByteRange;
pub(super) use aede_devices::original::{content_type, suffix};
use axum::body::Body;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use hyper::body::{Body as HttpBody, Bytes, Frame, SizeHint};
use tokio::sync::{OwnedSemaphorePermit, mpsc};

use super::authentication::{self, Identity};
use super::{ProtocolError, transcode};
use crate::ApiState;
use crate::playback_api::{TrackSource, source_from_catalog, validate_source};

/// Original exports share transport limits while keeping their credential type distinct.
pub(crate) enum MediaIdentity {
    Key(Identity),
    Session(crate::auth::Principal),
    SelectedExport {
        principal: crate::auth::Principal,
        track: EntityRef,
    },
}
impl From<Identity> for MediaIdentity {
    fn from(identity: Identity) -> Self {
        Self::Key(identity)
    }
}
impl MediaIdentity {
    async fn recheck(&self, state: &ApiState) -> Result<(), ProtocolError> {
        match self {
            Self::Key(identity) => authentication::recheck(state, identity).await,
            Self::Session(identity)
            | Self::SelectedExport {
                principal: identity,
                ..
            } => {
                let for_check = state.clone();
                let identity = identity.clone();
                // A cancelled HTTP waiter cannot release queued credential and
                // policy reads before their filesystem worker actually exits.
                crate::parental::blocking(state, move || {
                    crate::exports::admit(&for_check, &identity)
                })
                .await
                .map_err(|_| ProtocolError::new(40, "export authorization could not be confirmed"))
            }
        }
    }

    async fn confirm_response(&self, state: &ApiState) -> Result<(), ProtocolError> {
        if let Self::SelectedExport { principal, track } = self {
            let for_check = state.clone();
            let principal = principal.clone();
            let track = track.clone();
            crate::parental::blocking(state, move || {
                crate::exports::admit_selected(&for_check, &principal, &track)
            })
            .await
            .map_err(|_| ProtocolError::new(40, "export selection could not be confirmed"))
        } else {
            self.recheck(state).await
        }
    }
}

const CHUNK_BYTES: usize = 32 * 1024;
const QUEUED_CHUNKS: usize = 2;
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);
const AUTH_INTERVAL: Duration = Duration::from_secs(1);
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
const SOURCE_PROGRESS_TIMEOUT: Duration = Duration::from_secs(10);

fn requested_range(headers: &HeaderMap, size: u64) -> Result<Option<ByteRange>, ProtocolError> {
    aede_devices::original::requested_range(headers, size)
        .map_err(|message| ProtocolError::new(10, message))
}

fn unavailable() -> ProtocolError {
    ProtocolError::new(
        70,
        "Media source is unavailable or changed; refresh the catalog",
    )
}

fn shutting_down() -> ProtocolError {
    ProtocolError::new(0, "server is shutting down")
}

fn valid_opened(source: &TrackSource, metadata: &Metadata) -> bool {
    metadata.is_file()
        && metadata.len() == source.file.size
        && clock::mtime_seconds(metadata) == source.file.mtime
        && clock::mtime_subseconds(metadata) == source.mtime_subseconds
}

pub(super) fn same_file(left: &Metadata, right: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        left.dev() == right.dev() && left.ino() == right.ino()
    }
    #[cfg(not(unix))]
    {
        left.len() == right.len()
            && matches!((left.modified(), right.modified()), (Ok(left), Ok(right)) if left == right)
    }
}

struct Opened {
    file: File,
    image_member: Option<aede_core::data_image::Reader>,
    generated: Option<aede_audio::dsd::sacd_export::Reader>,
    rendered_file: Option<File>,
    rendition: Option<aede_core::playback::network::Rendition>,
    transcoded: Option<transcode::Encoded>,
    source: TrackSource,
    _permit: Arc<OwnedSemaphorePermit>,
}

struct Processing {
    profile: aede_core::playback::network::PlaybackProfile,
    transcode: Option<transcode::Options>,
}

fn open_source(source: TrackSource, permit: OwnedSemaphorePermit) -> Result<Opened, ProtocolError> {
    open_export_source(source, permit, false, None)
}
fn payload_length(source: &TrackSource) -> Result<u64, ProtocolError> {
    if let Some(member) = &source.image_member {
        return Ok(member.size);
    }
    match source.sacd {
        Some(selection) => aede_core::copy::sacd_size(selection, source.file.properties.channels)
            .map_err(|_| unavailable()),
        None => Ok(source.file.size),
    }
}
fn open_export_source(
    source: TrackSource,
    permit: OwnedSemaphorePermit,
    selected_export: bool,
    expected_stamp: Option<&str>,
) -> Result<Opened, ProtocolError> {
    if source.image_member.is_some() && source.sacd.is_some() {
        return Err(unavailable());
    }
    if source.sacd.is_some() && !selected_export {
        return Err(ProtocolError::new(
            70,
            "Individual SACD tracks require native PCM or DoP playback",
        ));
    }
    validate_source(&source).map_err(|_| unavailable())?;
    let before = fs::symlink_metadata(&source.path).map_err(|_| unavailable())?;
    let file = File::open(&source.path).map_err(|_| unavailable())?;
    let metadata = file.metadata().map_err(|_| unavailable())?;
    if !valid_opened(&source, &metadata) || !same_file(&before, &metadata) {
        return Err(unavailable());
    }
    if let Some(expected) = expected_stamp
        && expected != source_stamp_metadata(&source, &metadata)
    {
        return Err(unavailable());
    }
    validate_source(&source).map_err(|_| unavailable())?;
    let image_member = source
        .image_member
        .as_ref()
        .map(|member| {
            aede_core::data_image::Reader::from_file(
                file.try_clone().map_err(|_| unavailable())?,
                &member.selection(),
            )
            .map_err(|_| unavailable())
        })
        .transpose()?;
    let generated = source
        .sacd
        .map(|selection| {
            let reader = aede_audio::dsd::sacd_export::Reader::new(
                file.try_clone().map_err(|_| unavailable())?,
                selection.native(),
            )
            .map_err(|_| unavailable())?;
            if reader.len() != payload_length(&source)?
                || Some(reader.info().sample_rate) != source.file.properties.sample_rate
                || Some(reader.info().channels as u16) != source.file.properties.channels
            {
                return Err(unavailable());
            }
            Ok(reader)
        })
        .transpose()?;
    Ok(Opened {
        file,
        image_member,
        generated,
        rendered_file: None,
        rendition: None,
        transcoded: None,
        source,
        _permit: Arc::new(permit),
    })
}

/// Retrieve the exact catalogued original, without DSP or listening mutations.
pub(super) async fn response(
    state: ApiState,
    identity: Identity,
    track: EntityRef,
    headers: HeaderMap,
    download: bool,
) -> Result<Response, ProtocolError> {
    authentication::require_audio(&identity)?;
    response_for(
        state,
        MediaIdentity::Key(identity),
        track,
        headers,
        download,
        None,
    )
    .await
}

pub(crate) fn source_stamp(source: &TrackSource) -> Result<String, ProtocolError> {
    validate_source(source).map_err(|_| unavailable())?;
    let metadata = fs::symlink_metadata(&source.path).map_err(|_| unavailable())?;
    if !valid_opened(source, &metadata) {
        return Err(unavailable());
    }
    Ok(source_stamp_metadata(source, &metadata))
}

fn source_stamp_metadata(source: &TrackSource, metadata: &Metadata) -> String {
    use aede_core::integrity_sources::{key, native_change_evidence};
    let physical = key((
        &source.path,
        metadata.len(),
        metadata.modified().ok(),
        native_change_evidence(metadata),
    ));
    if let Some(member) = &source.image_member {
        let member_stamp = key((&member.path, member.size));
        return format!("{physical}:image-v1:{member_stamp}");
    }
    match source.sacd {
        Some(s) => format!(
            "{physical}:sacd-dff-v1:{}:{}:{}:{}",
            s.area, s.track, s.first_frame, s.frames
        ),
        None => physical,
    }
}

pub(crate) async fn response_for(
    state: ApiState,
    identity: MediaIdentity,
    track: EntityRef,
    headers: HeaderMap,
    download: bool,
    expected_stamp: Option<String>,
) -> Result<Response, ProtocolError> {
    response_for_mode(
        state,
        identity,
        track,
        headers,
        download,
        expected_stamp,
        None,
    )
    .await
}

pub(super) async fn stream_response(
    state: ApiState,
    identity: Identity,
    track: EntityRef,
    headers: HeaderMap,
    force_wav: bool,
) -> Result<Response, ProtocolError> {
    stream_response_with(state, identity, track, headers, force_wav, None).await
}

pub(super) async fn transcode_response(
    state: ApiState,
    identity: Identity,
    track: EntityRef,
    headers: HeaderMap,
    options: transcode::Options,
) -> Result<Response, ProtocolError> {
    stream_response_with(state, identity, track, headers, true, Some(options)).await
}

async fn stream_response_with(
    state: ApiState,
    identity: Identity,
    track: EntityRef,
    headers: HeaderMap,
    force_wav: bool,
    transcoding: Option<transcode::Options>,
) -> Result<Response, ProtocolError> {
    authentication::require_audio(&identity)?;
    let owner = identity.owner.clone();
    let data_dir = state.data_dir.clone();
    let profile = crate::parental::blocking(&state, move || {
        let _lock = aede_core::store_lock::StoreLock::try_read(&data_dir)
            .map_err(|_| crate::unavailable())?;
        let data = aede_core::user::load(&aede_core::user::user_path(&data_dir))
            .map_err(|_| crate::unavailable())?
            .unwrap_or_default();
        let mut profile = None;
        if let Some(row) = data
            .client_preferences
            .iter()
            .find(|p| p.owner == owner && p.key == "phemios.audio.v1")
        {
            let audio: serde_json::Value =
                serde_json::from_str(&row.value).map_err(|_| crate::unavailable())?;
            if audio["policy"] == "dsp" {
                let controls = audio.get("dsp").cloned().unwrap_or_else(
                    || serde_json::json!({"normalize":"album","bass":0,"treble":0,"preamp":0}),
                );
                profile = Some(
                    aede_core::playback::network::PlaybackProfile::parse(&controls).map_err(
                        |_| crate::invalid_query("invalid account network DSP settings"),
                    )?,
                );
            }
        }
        Ok(profile)
    })
    .await
    .map_err(|_| unavailable())?;
    let profile = match profile {
        Some(profile) => profile,
        None if force_wav => aede_core::playback::network::PlaybackProfile::neutral(),
        None => return response(state, identity, track, headers, false).await,
    };
    response_for_mode(
        state,
        MediaIdentity::Key(identity),
        track,
        headers,
        false,
        None,
        Some(Processing {
            profile,
            transcode: transcoding,
        }),
    )
    .await
}

async fn response_for_mode(
    state: ApiState,
    identity: MediaIdentity,
    track: EntityRef,
    headers: HeaderMap,
    download: bool,
    expected_stamp: Option<String>,
    processing: Option<Processing>,
) -> Result<Response, ProtocolError> {
    // Retain shutdown through admission/catalogue waits, not only file opening.
    let mut shutdown = state.shutdown.subscribe();
    tokio::select! {
        biased;
        _ = shutdown.recv() => return Err(shutting_down()),
        confirmed = identity.recheck(&state) => confirmed?,
    }
    let selected_export = download
        && matches!(
            &identity,
            MediaIdentity::Session(_) | MediaIdentity::SelectedExport { .. }
        );
    let source = if selected_export {
        let source_state = state.clone();
        tokio::select! {
            biased;
            _ = shutdown.recv() => return Err(shutting_down()),
            source = crate::parental::blocking(&state, move || {
                crate::runtime::track_source(&source_state, &track, |catalog| {
                    source_from_catalog(catalog, &track).map_err(|_| crate::unavailable())
                })
            }) => source.map_err(|_| unavailable())?,
        }
    } else {
        let catalog = tokio::select! {
            biased;
            _ = shutdown.recv() => return Err(shutting_down()),
            catalog = state.catalog.read() => catalog,
        };
        let catalog = catalog.as_ref().ok_or_else(unavailable)?;
        source_from_catalog(catalog, &track).map_err(|_| unavailable())?
    };
    if expected_stamp
        .as_ref()
        .is_some_and(|stamp| stamp.len() > 128)
    {
        return Err(unavailable());
    }
    if source.sacd.is_some() && !selected_export {
        return Err(unavailable());
    }
    let permit = state
        .playback_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| ProtocolError::new(0, "Too many active audio transfers; retry later"))?;
    struct Preparation(Arc<AtomicBool>);
    impl Drop for Preparation {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let cancelled = Preparation(Arc::new(AtomicBool::new(false)));
    let worker_cancelled = cancelled.0.clone();
    let processed = processing.is_some();
    let opening = tokio::time::timeout(
        if processed {
            Duration::from_secs(120)
        } else {
            OPEN_TIMEOUT
        },
        tokio::task::spawn_blocking(move || {
            let mut opened = if selected_export {
                open_export_source(source, permit, true, expected_stamp.as_deref())
            } else {
                open_source(source, permit)
            }?;
            if let Some(Processing {
                profile,
                transcode: transcoding,
            }) = processing
            {
                if opened.source.image_member.is_some() {
                    return Err(ProtocolError::new(
                        70,
                        "network DSP for image members is unavailable; request raw",
                    ));
                }
                let expected = aede_core::user::PlaybackSource::from_metadata(
                    &opened.file.metadata().map_err(|_| unavailable())?,
                )
                .map_err(|_| unavailable())?;
                let mut checked = std::time::Instant::now();
                let rendition = aede_core::playback::network::render(
                    &opened.source.path,
                    &expected,
                    profile,
                    aede_core::playback::network::MAX_RENDITION_BYTES,
                    || {
                        if worker_cancelled.load(Ordering::Acquire) {
                            return Err("network DSP preparation cancelled".into());
                        }
                        if checked.elapsed() >= AUTH_INTERVAL {
                            validate_source(&opened.source)
                                .map_err(|_| "network DSP source changed")?;
                            checked = std::time::Instant::now();
                        }
                        Ok(())
                    },
                )
                .map_err(|_| {
                    ProtocolError::new(70, "network DSP rendition failed or exceeded its budget")
                })?;
                if let Some(options) = transcoding {
                    let encoded = transcode::encode(&rendition, options, || {
                        if worker_cancelled.load(Ordering::Acquire) {
                            return Err("audio transcoding was cancelled".into());
                        }
                        if checked.elapsed() >= AUTH_INTERVAL {
                            validate_source(&opened.source)
                                .map_err(|_| "audio source changed during transcoding")?;
                            checked = std::time::Instant::now();
                        }
                        Ok(())
                    })
                    .map_err(|message| ProtocolError::new(0, message))?;
                    opened.rendered_file =
                        Some(File::open(encoded.path()).map_err(|_| unavailable())?);
                    opened.transcoded = Some(encoded);
                } else {
                    opened.rendered_file =
                        Some(File::open(rendition.path()).map_err(|_| unavailable())?);
                    opened.rendition = Some(rendition);
                }
                validate_source(&opened.source).map_err(|_| unavailable())?;
                if !same_file(
                    &opened.file.metadata().map_err(|_| unavailable())?,
                    &fs::symlink_metadata(&opened.source.path).map_err(|_| unavailable())?,
                ) {
                    return Err(unavailable());
                }
            }
            Ok::<_, ProtocolError>(opened)
        }),
    );
    tokio::pin!(opening);
    let mut auth_tick = tokio::time::interval(AUTH_INTERVAL);
    let opened = loop {
        tokio::select! {
            biased;
            _ = shutdown.recv() => return Err(shutting_down()),
            opened = &mut opening => break opened.map_err(|_| unavailable())?.map_err(|_| unavailable())??,
            _ = auth_tick.tick() => {
                tokio::time::timeout(AUTH_TIMEOUT, identity.recheck(&state)).await.map_err(|_| ProtocolError::new(40,"authorization timed out"))??;
            }
        }
    };
    let size = match (&opened.transcoded, &opened.rendition) {
        (Some(encoded), _) => encoded.len,
        (_, Some(r)) => r.len(),
        _ => payload_length(&opened.source)?,
    };
    let range = requested_range(&headers, size)?;
    // Finish selection checks before the blocking reader can fill its bounded queues.
    tokio::select! {
        biased;
        _ = shutdown.recv() => return Err(shutting_down()),
        confirmation = tokio::time::timeout(AUTH_TIMEOUT, identity.confirm_response(&state)) => {
            confirmation.map_err(|_| ProtocolError::new(40, "API key could not be confirmed"))??;
        }
    }
    // Preparation evidence only; a streamed response cannot establish receiver playback or DAC format.
    let evidence = opened.transcoded.as_ref().map(|encoded| encoded.observation.clone())
        .or_else(|| opened.rendition.as_ref().map(|r| r.observation.clone())).unwrap_or_else(||
        serde_json::json!({"version":1,"scope":"original_file","precision":null,"receiverOutputMeasured":false}));
    let mut response = Response::builder()
        .header("x-aede-audio-chain", evidence.to_string())
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_TYPE,
            if let Some(encoded) = &opened.transcoded {
                encoded.options.content_type()
            } else if processed {
                "audio/wav"
            } else if opened.generated.is_some() {
                "audio/x-dff"
            } else {
                content_type(&opened.source.file.properties)
            },
        )
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    let Some(range) = range else {
        return response
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{size}"))
            .header(header::CONTENT_LENGTH, "0")
            .body(Body::empty())
            .map_err(|_| ProtocolError::new(0, "Media response could not be prepared"));
    };
    if range.partial {
        response = response.status(StatusCode::PARTIAL_CONTENT).header(
            header::CONTENT_RANGE,
            format!(
                "bytes {}-{}/{}",
                range.start,
                range.start + range.length - 1,
                size
            ),
        );
    }
    if download {
        response = response.header(
            header::CONTENT_DISPOSITION,
            format!(
                "attachment; filename=\"audio.{}\"",
                if opened.generated.is_some() {
                    "dff"
                } else if let Some(member) = &opened.source.image_member {
                    Path::new(&member.path)
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("audio")
                } else {
                    suffix(&opened.source.file.properties)
                }
            ),
        );
    }
    let body = original_body(opened, range, state, identity, shutdown);
    response
        .header(header::CONTENT_LENGTH, range.length.to_string())
        .body(Body::new(body))
        .map_err(|_| ProtocolError::new(0, "Media response could not be prepared"))
}

fn read_original(
    opened: &mut Opened,
    range: ByteRange,
    sender: mpsc::Sender<io::Result<Bytes>>,
    cancelled: Arc<AtomicBool>,
) -> io::Result<()> {
    // The permit belongs to the real filesystem worker, not the HTTP waiter.
    // Dropping a timed-out response therefore cannot admit unbounded reads.
    match (
        &mut opened.rendered_file,
        &mut opened.generated,
        &mut opened.image_member,
    ) {
        (Some(file), _, _) => file.seek(SeekFrom::Start(range.start))?,
        (_, Some(reader), _) => reader.seek(SeekFrom::Start(range.start))?,
        (_, _, Some(reader)) => reader.seek(SeekFrom::Start(range.start))?,
        _ => opened.file.seek(SeekFrom::Start(range.start))?,
    };
    let mut remaining = range.length;
    while remaining > 0 {
        if cancelled.load(Ordering::Acquire) {
            return Ok(());
        }
        let count = usize::try_from(remaining.min(CHUNK_BYTES as u64))
            .map_err(|_| io::Error::other("invalid media chunk size"))?;
        let mut bytes = vec![0; count];
        match (
            &mut opened.rendered_file,
            &mut opened.generated,
            &mut opened.image_member,
        ) {
            (Some(file), _, _) => file.read_exact(&mut bytes)?,
            (_, Some(reader), _) => reader.read_exact(&mut bytes)?,
            (_, _, Some(reader)) => reader.read_exact(&mut bytes)?,
            _ => opened.file.read_exact(&mut bytes)?,
        };
        remaining -= count as u64;
        if remaining == 0 {
            let metadata = opened.file.metadata()?;
            if !valid_opened(&opened.source, &metadata)
                || validate_source(&opened.source).is_err()
                || !same_file(&fs::symlink_metadata(&opened.source.path)?, &metadata)
            {
                return Err(io::Error::other("media source changed during transfer"));
            }
        }
        if sender.blocking_send(Ok(Bytes::from(bytes))).is_err() {
            return Ok(());
        }
    }
    Ok(())
}

type MediaChunk = io::Result<Bytes>;

fn original_body(
    opened: Opened,
    range: ByteRange,
    state: ApiState,
    identity: impl Into<MediaIdentity> + Send + 'static,
    shutdown: crate::shutdown::Receiver,
) -> OriginalBody {
    let identity = identity.into();
    let cancelled = Arc::new(AtomicBool::new(false));
    let permit = opened._permit.clone();
    let (producer, chunks) = mpsc::channel(QUEUED_CHUNKS);
    let worker_cancelled = cancelled.clone();
    tokio::task::spawn_blocking(move || {
        let mut opened = opened;
        if let Err(failure) = read_original(&mut opened, range, producer.clone(), worker_cancelled)
        {
            let _ = producer.blocking_send(Err(failure));
        }
    });
    guarded_body(
        chunks,
        permit,
        range.length,
        cancelled,
        state,
        identity,
        shutdown,
    )
}

/// Supervise an already validated in-memory original or derived artwork.
/// Its transfer slot remains held through consumer completion or cancellation.
pub(super) fn buffered_body(
    mut bytes: Bytes,
    permit: Arc<OwnedSemaphorePermit>,
    state: ApiState,
    identity: Identity,
    shutdown: crate::shutdown::Receiver,
) -> Body {
    let length = bytes.len() as u64;
    let cancelled = Arc::new(AtomicBool::new(false));
    let (producer, chunks) = mpsc::channel(QUEUED_CHUNKS);
    let worker_cancelled = cancelled.clone();
    let worker_permit = permit.clone();
    tokio::spawn(async move {
        let _permit = worker_permit;
        while !bytes.is_empty() && !worker_cancelled.load(Ordering::Acquire) {
            let chunk = bytes.split_to(bytes.len().min(CHUNK_BYTES));
            if producer.send(Ok(chunk)).await.is_err() {
                break;
            }
        }
    });
    Body::new(guarded_body(
        chunks, permit, length, cancelled, state, identity, shutdown,
    ))
}

fn guarded_body(
    chunks: mpsc::Receiver<MediaChunk>,
    permit: Arc<OwnedSemaphorePermit>,
    length: u64,
    cancelled: Arc<AtomicBool>,
    state: ApiState,
    identity: impl Into<MediaIdentity> + Send + 'static,
    shutdown: crate::shutdown::Receiver,
) -> OriginalBody {
    let identity = identity.into();
    let (output, receiver) = mpsc::channel(QUEUED_CHUNKS);
    tokio::spawn(forward_original(
        chunks,
        output,
        cancelled.clone(),
        state,
        identity,
        shutdown,
    ));
    OriginalBody {
        receiver,
        cancelled,
        remaining: length,
        ended: false,
        _permit: permit,
    }
}

async fn forward_original(
    mut chunks: mpsc::Receiver<MediaChunk>,
    output: mpsc::Sender<MediaChunk>,
    cancelled: Arc<AtomicBool>,
    state: ApiState,
    identity: impl Into<MediaIdentity> + Send + 'static,
    mut shutdown: crate::shutdown::Receiver,
) {
    let identity = identity.into();
    let mut authorization =
        tokio::time::interval_at(tokio::time::Instant::now() + AUTH_INTERVAL, AUTH_INTERVAL);
    authorization.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut pending = None;
    let mut source_finished = false;
    let mut source_progress = tokio::time::Instant::now();
    loop {
        let source_timeout = tokio::time::sleep_until(source_progress + SOURCE_PROGRESS_TIMEOUT);
        tokio::pin!(source_timeout);
        tokio::select! {
            _ = shutdown.recv() => break,
            _ = output.closed() => break,
            _ = &mut source_timeout, if pending.is_none() && !source_finished => break,
            _ = authorization.tick() => {
                let confirmation = tokio::select! {
                    _ = shutdown.recv() => break,
                    _ = output.closed() => break,
                    confirmation = tokio::time::timeout(AUTH_TIMEOUT, identity.recheck(&state)) => confirmation,
                };
                if !matches!(confirmation, Ok(Ok(()))) {
                    break;
                }
            }
            chunk = chunks.recv(), if pending.is_none() && !source_finished => match chunk {
                Some(Ok(chunk)) => {
                    source_progress = tokio::time::Instant::now();
                    pending = Some(chunk);
                }
                Some(Err(_)) => break,
                // Authorization must outlive the reader: small originals may
                // already be buffered while the HTTP consumer is still idle.
                None => source_finished = true,
            },
            // Reserving is cancellation-safe. Keeping the bytes outside this
            // future prevents an authorization tick from losing file data.
            reservation = output.reserve(), if pending.is_some() => match reservation {
                Ok(slot) => {
                    if let Some(chunk) = pending.take() {
                        slot.send(Ok(chunk));
                        source_progress = tokio::time::Instant::now();
                    }
                }
                Err(_) => break,
            },
        }
    }
    cancelled.store(true, Ordering::Release);
}

struct OriginalBody {
    receiver: mpsc::Receiver<MediaChunk>,
    cancelled: Arc<AtomicBool>,
    remaining: u64,
    ended: bool,
    _permit: Arc<OwnedSemaphorePermit>,
}

impl Drop for OriginalBody {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

impl HttpBody for OriginalBody {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<io::Result<Frame<Bytes>>>> {
        let body = self.get_mut();
        if body.ended || body.remaining == 0 {
            body.ended = true;
            return Poll::Ready(None);
        }
        if body.cancelled.load(Ordering::Acquire) {
            body.ended = true;
            return Poll::Ready(Some(Err(io::Error::other("media transfer stopped"))));
        }
        match body.receiver.poll_recv(context) {
            Poll::Ready(Some(Ok(bytes))) => {
                let count = bytes.len() as u64;
                if count > body.remaining {
                    body.ended = true;
                    return Poll::Ready(Some(Err(io::Error::other(
                        "media transfer exceeded its range",
                    ))));
                }
                body.remaining -= count;
                Poll::Ready(Some(Ok(Frame::data(bytes))))
            }
            Poll::Ready(Some(Err(failure))) => {
                body.ended = true;
                Poll::Ready(Some(Err(failure)))
            }
            Poll::Ready(None) => {
                body.ended = true;
                if body.remaining == 0 {
                    Poll::Ready(None)
                } else {
                    Poll::Ready(Some(Err(io::Error::other("media transfer ended early"))))
                }
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.ended || self.remaining == 0
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.remaining)
    }
}

#[cfg(test)]
#[path = "media_tests.rs"]
mod tests;
