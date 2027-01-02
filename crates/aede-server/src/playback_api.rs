//! Authenticated, bounded PCM or original-DSD playback for remote clients.
//!
//! PCM is the default; the explicit DoP mode transports original DSD words.
//! It never owns a device or frames encoded words as float PCM. Controls manage source positioning,
//! queue revisions and private checkpoints; decoding, stereo
//! downmix, normalization, tone controls, rate conversion, and the final
//! output guard come from `aede-core` and `aede-dsp`, just as they do for local
//! playback. The client acknowledges cumulative output frames, so listening
//! history represents audio it consumed rather than audio the server merely
//! wrote to a socket buffer.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

use aede_core::clock;
use aede_core::model::{AudioFile, EntityKind};
use aede_core::playback::gain_plan::ReadyNormalization;
use aede_core::playback::normalization::Mode;
use aede_core::store;
use aede_core::store_lock::StoreLock;
use aede_core::user::{self, EntityRef, Play, UserData};
use aede_dsp::ToneControls;
use axum::Router;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::routing::get;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use super::*;

#[path = "playback_album_normalization.rs"]
mod album_normalization;
#[path = "playback_album_profiles.rs"]
mod album_profiles;
use super::playback_profile_input as source_profile_input;

const MAX_CONTROL_MESSAGE_BYTES: usize = 4 * 1024;
const MAX_QUEUE_TRACKS: usize = 64;
const MAX_AUDIO_BYTES: usize = 32 * 1024;
const PRODUCER_EVENTS: usize = 4;
const MIN_SAMPLE_RATE: u32 = 8_000;
const MAX_SAMPLE_RATE: u32 = 384_000;
const MAX_UNACKNOWLEDGED_MILLISECONDS: u64 = 1_000;
const START_TIMEOUT: Duration = Duration::from_secs(10);
const SOURCE_READY_TIMEOUT: Duration = Duration::from_secs(10);
const ACK_TIMEOUT: Duration = Duration::from_secs(10);
const PRODUCER_PROGRESS_TIMEOUT: Duration = Duration::from_secs(10);
const AUTH_RECHECK_INTERVAL: Duration = Duration::from_secs(1);
const AUTH_CHECK_TIMEOUT: Duration = Duration::from_secs(2);
const HISTORY_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const WORKER_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_CLOSE_MESSAGES: usize = 64;
const MAX_CLOSE_BYTES: usize = 4 * MAX_CONTROL_MESSAGE_BYTES;

/// Registers the account-scoped remote playback transport.
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/playback", get(playback))
}

async fn playback(
    ws: WebSocketUpgrade,
    State(state): State<ApiState>,
    request: Request,
) -> Result<Response, ApiError> {
    personal::no_query(&request)?;
    let principal = auth::request_principal(&request)?;
    // Playback creates private listening history, so the explicit read-only
    // role must be refused before the protocol is upgraded.
    auth::require_mutation(&principal)?;
    let permit = inspection::playback_slot(&state, state.playback_slots.clone())
        .await
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "playback_busy",
                "too many active playback streams; retry shortly",
            )
        })?;
    // A replaced queue may wait for the preceding socket to retire. Credentials
    // can change during that wait; no upgrade may adopt the stale login.
    let accounts = auth::current_accounts(&state).await?.ok_or_else(|| {
        error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "the session is no longer available",
        )
    })?;
    let live = auth::principal(
        &state,
        &accounts,
        auth::session_token(&principal),
        false,
        Instant::now(),
    )?;
    auth::require_mutation(&live)?;
    let shutdown = state.shutdown.subscribe();
    Ok(ws
        .max_message_size(MAX_CONTROL_MESSAGE_BYTES)
        .max_frame_size(MAX_CONTROL_MESSAGE_BYTES)
        .on_upgrade(move |socket| async move {
            playback_stream(socket, state, principal, permit, shutdown).await;
        }))
}

/// The source owner either renders the correction, or supplies it to an admitted client renderer.
#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AlbumDelivery {
    #[default]
    Off,
    Server,
    Client,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum InitialFrame {
    Start {
        #[serde(default, deserialize_with = "non_null_field")]
        track: Option<String>,
        #[serde(default, deserialize_with = "non_null_field")]
        tracks: Option<Vec<String>>,
        #[serde(default)]
        normalize: Normalize,
        #[serde(default)]
        dsd_output: DsdOutput,
        sample_rate: Option<u32>,
        bass: Option<f64>,
        treble: Option<f64>,
        #[serde(default)]
        interactive: bool,
        #[serde(default)]
        client_dsp: bool,
        #[serde(default)]
        prepare_album_normalization: bool,
        #[serde(default, deserialize_with = "non_null_field")]
        measure_album_normalization: Option<bool>,
        #[serde(default)]
        album_dsp: AlbumDelivery,
        #[serde(default)]
        assume_alac_layout: bool,
        #[serde(default, deserialize_with = "non_null_field")]
        dsd_pcm_rate: Option<u32>,
        profile: Option<String>,
        #[serde(default, deserialize_with = "non_null_field")]
        pcm_window_ms: Option<u32>,
        #[serde(default, deserialize_with = "non_null_field")]
        target_lufs: Option<f64>,
        #[serde(default, deserialize_with = "non_null_field")]
        pcm_encoding: Option<String>,
        #[serde(default, deserialize_with = "source_profile_input::deserialize")]
        pre_downmix: Option<serde_json::Value>,
        #[serde(default)]
        native_channels: bool,
    },
    Resume {
        profile: String,
        #[serde(default, deserialize_with = "non_null_field")]
        pcm_encoding: Option<String>,
    },
}

fn non_null_field<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Normalize {
    Off,
    #[default]
    Track,
    Album,
}

/// A separate original-bit stream, never a PCM sample representation.
#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DsdOutput {
    #[default]
    Pcm,
    Dop,
}

impl Normalize {
    fn mode(self) -> Mode {
        match self {
            Self::Off => Mode::Off,
            Self::Track => Mode::Track,
            Self::Album => Mode::Album,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum ClientFrame {
    Ack { frames: u64 },
}

struct Start {
    prepare_album_normalization: bool,
    measure_album_normalization: bool,
    pre_downmix: Option<std::sync::Arc<aede_dsp::multichannel::Profile>>,
    native_channels: bool,
    integer_pcm: bool,
    float64: bool,
    target_lufs: f64,
    pcm_window_ms: u32,
    dsd_pcm_rate: u32,
    assume_alac_layout: bool,
    client_dsp: bool,
    album_dsp: AlbumDelivery,
    references: Vec<EntityRef>,
    queue: bool,
    normalize: Mode,
    dsd_output: DsdOutput,
    output_rate: Option<u32>,
    tone: ToneControls,
    interactive: bool,
    profile: Option<String>,
    resume: bool,
}

impl Start {
    fn parse(input: &str) -> Result<Self, StreamFailure> {
        let initial = serde_json::from_str(input).map_err(|_| StreamFailure::INVALID_START)?;
        let InitialFrame::Start {
            track,
            tracks,
            normalize,
            dsd_output,
            sample_rate,
            bass,
            treble,
            interactive,
            client_dsp,
            prepare_album_normalization,
            measure_album_normalization,
            album_dsp,
            assume_alac_layout,
            dsd_pcm_rate,
            profile,
            pcm_window_ms,
            target_lufs,
            pcm_encoding,
            pre_downmix,
            native_channels,
        } = initial
        else {
            let InitialFrame::Resume {
                profile,
                pcm_encoding,
            } = initial
            else {
                return Err(StreamFailure::INVALID_START);
            };
            if pcm_encoding
                .as_deref()
                .is_some_and(|value| value != "f64le")
            {
                return Err(StreamFailure::INVALID_START);
            }
            return Ok(Self {
                prepare_album_normalization: false,
                measure_album_normalization: false,
                pre_downmix: None,
                native_channels: false,
                integer_pcm: false,
                float64: pcm_encoding.is_some(),
                dsd_pcm_rate: 88200,
                assume_alac_layout: false,
                client_dsp: false,
                album_dsp: AlbumDelivery::Off,
                references: Vec::new(),
                queue: true,
                normalize: Mode::Track,
                dsd_output: DsdOutput::Pcm,
                output_rate: None,
                tone: ToneControls::FLAT,
                interactive: true,
                profile: Some(profile),
                resume: true,
                pcm_window_ms: user::PlaybackSettings::DEFAULT_PCM_WINDOW_MS,
                target_lufs: aede_audio::playback::TARGET_LUFS,
            });
        };
        if album_dsp == AlbumDelivery::Client
            && (!interactive || tracks.is_some() || sample_rate.is_some() || profile.is_some())
        {
            return Err(StreamFailure::INVALID_START);
        }
        if (profile.is_some() && !interactive) || (client_dsp && profile.is_some()) {
            return Err(StreamFailure::INVALID_START);
        }
        let (tracks, queue) = match (track, tracks) {
            (Some(track), None) => (vec![track], false),
            (None, Some(tracks)) if !tracks.is_empty() && tracks.len() <= MAX_QUEUE_TRACKS => {
                (tracks, true)
            }
            _ => return Err(StreamFailure::INVALID_START),
        };
        if pcm_window_ms.is_some_and(|v| !user::PlaybackSettings::PCM_WINDOW_MS_RANGE.contains(&v))
            || pcm_window_ms.is_some() && (!interactive || queue || dsd_output == DsdOutput::Dop)
        {
            return Err(StreamFailure::INVALID_START);
        }
        if target_lufs.is_some()
            && (!interactive || queue || !client_dsp || dsd_output == DsdOutput::Dop)
        {
            return Err(StreamFailure::INVALID_START);
        }
        let target_lufs = aede_audio::playback::RenderSettings::admit_target(
            target_lufs.unwrap_or(aede_audio::playback::TARGET_LUFS),
        )
        .map_err(|_| StreamFailure::INVALID_START)?;
        let references = tracks
            .iter()
            .map(|track| {
                EntityRef::parse_token(track)
                    .filter(|reference| {
                        reference.kind == EntityKind::Track && !reference.key.is_empty()
                    })
                    .ok_or(StreamFailure::INVALID_START)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if dsd_pcm_rate.is_some_and(|rate| !matches!(rate, 88200 | 176400 | 352800))
            || (dsd_pcm_rate.is_some() && dsd_output == DsdOutput::Dop)
        {
            return Err(StreamFailure::INVALID_START);
        }
        if (assume_alac_layout && dsd_output == DsdOutput::Dop)
            || (client_dsp && (queue || dsd_output == DsdOutput::Dop))
        {
            return Err(StreamFailure::INVALID_START);
        }
        if sample_rate.is_some_and(|rate| !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&rate)) {
            return Err(StreamFailure::INVALID_START);
        }
        let bass = bass.unwrap_or(0.0);
        let treble = treble.unwrap_or(0.0);
        let tone = ToneControls::new(bass, treble).map_err(|_| StreamFailure::INVALID_START)?;
        if client_dsp && (sample_rate.is_some() || !tone.is_flat()) {
            return Err(StreamFailure::INVALID_START);
        }
        if dsd_output == DsdOutput::Dop
            && (!matches!(normalize, Normalize::Off)
                || sample_rate.is_some()
                || bass != 0.0
                || treble != 0.0
                || pcm_encoding.is_some()
                || album_dsp != AlbumDelivery::Off
                || profile.is_some())
        {
            return Err(StreamFailure::INVALID_START);
        }
        let pre_downmix = aede_audio::playback::parse_pre_downmix(pre_downmix.as_ref())
            .map_err(|_| StreamFailure::INVALID_START)?;
        let float64 = pcm_encoding.as_deref() == Some("f64le");
        let integer_pcm = pcm_encoding.is_some() && !float64;
        if pre_downmix.is_some()
            && (!client_dsp || !interactive || queue || integer_pcm || dsd_output == DsdOutput::Dop)
        {
            return Err(StreamFailure::INVALID_START);
        }
        if measure_album_normalization.is_some() && !prepare_album_normalization {
            return Err(StreamFailure::INVALID_START);
        }
        if prepare_album_normalization
            && (!client_dsp
                || queue
                || !matches!(normalize, Normalize::Album)
                || dsd_output != DsdOutput::Pcm
                || integer_pcm
                || profile.is_some())
        {
            return Err(StreamFailure::INVALID_START);
        }
        if integer_pcm
            && (pcm_encoding.as_deref() != Some(aede_audio::integer_transport::ENCODING)
                || queue
                || !matches!(normalize, Normalize::Off)
                || dsd_output == DsdOutput::Dop
                || sample_rate.is_some()
                || !tone.is_flat()
                || client_dsp
                || album_dsp != AlbumDelivery::Off
                || assume_alac_layout
                || dsd_pcm_rate.is_some()
                || profile.is_some()
                || target_lufs != aede_audio::playback::TARGET_LUFS)
        {
            return Err(StreamFailure::INVALID_START);
        }
        if native_channels
            && (!interactive
                || queue
                || integer_pcm
                || dsd_output != DsdOutput::Pcm
                || sample_rate.is_some()
                || profile.is_some())
        {
            return Err(StreamFailure::INVALID_START);
        }
        Ok(Self {
            prepare_album_normalization,
            measure_album_normalization: measure_album_normalization.unwrap_or(true),
            native_channels,
            pre_downmix,
            integer_pcm,
            float64,
            target_lufs,
            pcm_window_ms: pcm_window_ms.unwrap_or(user::PlaybackSettings::DEFAULT_PCM_WINDOW_MS),
            dsd_pcm_rate: dsd_pcm_rate.unwrap_or(88200),
            assume_alac_layout,
            client_dsp,
            album_dsp,
            references,
            queue,
            normalize: normalize.mode(),
            dsd_output,
            output_rate: sample_rate,
            tone,
            interactive,
            profile,
            resume: false,
        })
    }
}

#[derive(Clone)]
pub(super) struct TrackSource {
    pub(super) album: Option<EntityRef>,
    pub(super) album_dsp: Option<Arc<aede_audio::playback::AlbumProfile>>,
    pub(super) image_member: Option<aede_core::data_image::Entry>,
    pub(super) sacd: Option<aede_core::sacd::Selection>,
    pub(super) reference: EntityRef,
    pub(super) path: PathBuf,
    pub(super) file: AudioFile,
    pub(super) mtime_subseconds: u32,
}

pub(super) fn source_from_catalog(
    catalog: &Catalog,
    requested: &EntityRef,
) -> Result<TrackSource, StreamFailure> {
    if requested.kind != EntityKind::Track {
        return Err(StreamFailure::TRACK_NOT_FOUND);
    }
    let track_id = requested
        .resolve(catalog)
        .ok_or(StreamFailure::TRACK_NOT_FOUND)?;
    let track = catalog
        .track(track_id)
        .ok_or(StreamFailure::TRACK_NOT_FOUND)?;
    let file = catalog
        .file(track.file_id)
        .ok_or(StreamFailure::TRACK_NOT_FOUND)?;
    let mtime_subseconds = catalog
        .file_mtime_subseconds
        .get(&file.path)
        .copied()
        // A legacy whole-second identity is not precise enough to safely
        // attribute a remote listen. A normal scan upgrades it.
        .ok_or(StreamFailure::SOURCE_CHANGED)?;
    let reference = EntityRef::of(catalog, EntityKind::Track, track_id)
        .ok_or(StreamFailure::TRACK_NOT_FOUND)?;
    let member = catalog.image_entry(track);
    if track.image_member.is_some() && member.is_none() {
        return Err(StreamFailure::SOURCE_CHANGED);
    }
    Ok(TrackSource {
        album: track
            .release_id
            .and_then(|id| EntityRef::of(catalog, EntityKind::Release, id)),
        album_dsp: None,
        image_member: member
            .map(aede_core::data_image::Entry::for_playback)
            .transpose()
            .map_err(|_| StreamFailure::INVALID_START)?,
        sacd: track.sacd,
        reference,
        path: PathBuf::from(&file.path),
        // Raw lyrics/tags can be large. Repeated queue references need only
        // source identity and technical properties, never copies of those tags.
        file: AudioFile {
            id: file.id,
            path: file.path.clone(),
            size: file.size,
            mtime: file.mtime,
            fingerprint: file.fingerprint.clone(),
            properties: {
                let mut properties =
                    member.map_or_else(|| file.properties.clone(), |e| e.tags.properties.clone());
                if let Some(selection) = track.sacd {
                    properties.duration_ms = Some(selection.duration_ms());
                }
                properties
            },
            ..AudioFile::default()
        },
        mtime_subseconds,
    })
}

type CatalogSnapshot = tokio::sync::OwnedRwLockReadGuard<Option<Catalog>>;
type SelectionSnapshot = (
    CatalogSnapshot,
    Option<Arc<tokio::sync::OwnedSemaphorePermit>>,
);

/// Reclaim a snapshot if cancellation happens before the blocking worker starts.
/// Once selection is running, the worker owns the guard until that work finishes.
struct PendingCatalog(Arc<std::sync::Mutex<Option<SelectionSnapshot>>>);

impl Drop for PendingCatalog {
    fn drop(&mut self) {
        if let Ok(mut snapshot) = self.0.lock() {
            snapshot.take();
        }
    }
}

async fn current_sources(
    state: &ApiState,
    requested: &[EntityRef],
) -> Result<(Vec<TrackSource>, Catalog), StreamFailure> {
    current_sources_with_album(state, requested, false, None).await
}

async fn current_sources_with_album(
    state: &ApiState,
    requested: &[EntityRef],
    album: bool,
    preparation: Option<Arc<tokio::sync::OwnedSemaphorePermit>>,
) -> Result<(Vec<TrackSource>, Catalog), StreamFailure> {
    // A catalog publisher may still own the write lock. Wait asynchronously
    // so shutdown/deadlines do not depend on that writer, and cancellation
    // cannot strand blocking workers queued behind it.
    let mut shutdown = state.shutdown.subscribe();
    if state.sqlite_scan.read().await.is_some() {
        // Reuse the retained analyses when another operation already loaded the graph.
        if !crate::parental::supervised(state)
            && !album
            && state.catalog.try_read().is_ok_and(|graph| graph.is_none())
        {
            let state = state.clone();
            let requested = requested.to_vec();
            let mut worker = tokio::task::spawn_blocking(move || {
                runtime::sqlite_page(&state, |reader| {
                    let catalog = reader
                        .track_sources_with_analyses(&requested, &state.data_dir)
                        .map_err(runtime::sqlite_read_failed)?;
                    Ok(selected_sources(&state, &catalog, &requested))
                })
            });
            let selected = tokio::select! {
                biased;
                _ = shutdown.recv() => {
                    worker.abort();
                    return Err(StreamFailure::SERVER_SHUTDOWN);
                },
                selected = &mut worker => selected
                    .map_err(|_| StreamFailure::STREAM_FAILED)?
                    .map_err(|_| StreamFailure::CATALOG_UNAVAILABLE)?,
            };
            if let Some(selected) = selected {
                return selected;
            }
        }
        // Resolve complete album or supervised membership before admitting any source.
        tokio::select! {
            biased;
            _ = shutdown.recv() => return Err(StreamFailure::SERVER_SHUTDOWN),
            graph = tokio::time::timeout(SOURCE_READY_TIMEOUT, runtime::ensure_graph(state)) => graph
                .map_err(|_| StreamFailure::SOURCE_UNAVAILABLE)?
                .map_err(|_| StreamFailure::CATALOG_UNAVAILABLE)?,
        }
    }
    let source_catalog = if album {
        state
            .parental_scope
            .as_ref()
            .map_or(&state.catalog, |scope| &scope.shared_catalog)
    } else {
        &state.catalog
    };
    let catalog = tokio::select! {
        biased;
        _ = shutdown.recv() => return Err(StreamFailure::SERVER_SHUTDOWN),
        catalog = tokio::time::timeout(SOURCE_READY_TIMEOUT, source_catalog.clone().read_owned()) => {
            catalog.map_err(|_| StreamFailure::SOURCE_UNAVAILABLE)?
        }
    };
    // Track references and selected analyses can each scan a large catalog.
    // The socket's playback permit bounds this work independently of HTTP
    // workers; keep it away from Tokio's network and acknowledgement threads.
    let state = state.clone();
    let requested = requested.to_vec();
    // A queued task must not keep a read lock after its caller is cancelled:
    // catalogue publication must not depend on blocking-pool availability.
    // Album admission follows the same handoff until a running selector exits.
    let pending = PendingCatalog(Arc::new(std::sync::Mutex::new(Some((
        catalog,
        preparation,
    )))));
    let for_worker = pending.0.clone();
    let mut worker = tokio::task::spawn_blocking(move || {
        let (catalog, _preparation) = for_worker
            .lock()
            .map_err(|_| StreamFailure::STREAM_FAILED)?
            .take()
            .ok_or(StreamFailure::STREAM_FAILED)?;
        let catalog = catalog.as_ref().ok_or(StreamFailure::CATALOG_UNAVAILABLE)?;
        let requested = if album {
            album_normalization::references(catalog, &requested)?
        } else {
            requested
        };
        selected_sources(&state, catalog, &requested)
    });
    tokio::select! {
        biased;
        _ = shutdown.recv() => {
            // Abort can prevent queued work from starting. PendingCatalog also
            // releases its snapshot without relying on the blocking pool to run.
            // An already running selection retains its own guard until it exits.
            worker.abort();
            Err(StreamFailure::SERVER_SHUTDOWN)
        },
        result = &mut worker => result.map_err(|_| StreamFailure::STREAM_FAILED)?,
    }
}

fn selected_sources(
    state: &ApiState,
    catalog: &Catalog,
    requested: &[EntityRef],
) -> Result<(Vec<TrackSource>, Catalog), StreamFailure> {
    let visible = crate::parental::visible(state, catalog)
        .map_err(|_| StreamFailure::parental("parental_policy_unavailable"))?;
    let held_visible = visible.as_ref().map(|view| view.blocking_read());
    let catalog = match held_visible.as_ref() {
        Some(held) => held.as_ref().ok_or(StreamFailure::CATALOG_UNAVAILABLE)?,
        None => catalog,
    };
    if crate::parental::supervised(state)
        && requested
            .iter()
            .any(|reference| reference.resolve(catalog).is_none())
    {
        return Err(StreamFailure::parental("parental_artist_blocked"));
    }
    let sources = requested
        .iter()
        .map(|reference| source_from_catalog(catalog, reference))
        .collect::<Result<Vec<_>, _>>()?;
    let paths: BTreeSet<_> = sources
        .iter()
        .map(|source| source.file.path.as_str())
        .collect();
    // ReadyNormalization needs catalog analyses only for the selected files.
    // Retaining the full graph here would copy a potentially huge library per
    // active client, so keep just analyses that can describe this exact file.
    let normalization_catalog = Catalog {
        analyses: catalog
            .analyses
            .iter()
            .filter(|analysis| paths.contains(analysis.path.as_str()))
            .cloned()
            .collect(),
        ..Catalog::default()
    };
    Ok((sources, normalization_catalog))
}

/// File identity is checked around opening and decoding. This cannot make a
/// pathname-based decoder immune to every operating-system race, but it
/// refuses relative/traversing paths, links and special files, never accepts a
/// caller-supplied path, and detects a replacement before it can become an
/// acknowledged listen.
pub(super) fn validate_source(source: &TrackSource) -> Result<(), StreamFailure> {
    validated_source_metadata(source).map(|_| ())
}

pub(super) fn validated_source_metadata(
    source: &TrackSource,
) -> Result<fs::Metadata, StreamFailure> {
    if !source.path.is_absolute()
        || source
            .path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(StreamFailure::SOURCE_CHANGED);
    }
    let metadata = fs::symlink_metadata(&source.path).map_err(|failure| {
        if failure.kind() == ErrorKind::NotFound {
            StreamFailure::SOURCE_UNAVAILABLE
        } else {
            StreamFailure::SOURCE_CHANGED
        }
    })?;
    let identity = user::PlaybackSource {
        size: source.file.size,
        mtime: source.file.mtime,
        mtime_ns: Some(source.mtime_subseconds),
    };
    if metadata.file_type().is_symlink() || !identity.matches_metadata(&metadata) {
        return Err(StreamFailure::SOURCE_CHANGED);
    }
    Ok(metadata)
}

fn validate_playback_source(source: &TrackSource) -> Result<(), StreamFailure> {
    validate_source(source)?;
    if let Some(member) = &source.image_member {
        member
            .validate_timed_source(&source.path)
            .map_err(|message| {
                eprintln!("playback source validation failed: {message}");
                StreamFailure::SOURCE_CHANGED
            })?;
    }
    Ok(())
}

struct ProducerSettings {
    prepared_album: Option<album_normalization::Prepared>,
    pre_downmix: Option<std::sync::Arc<aede_dsp::multichannel::Profile>>,
    native_channels: bool,
    integer_pcm: bool,
    float64: bool,
    transport_epoch: u64,
    target_lufs: f64,
    pcm_window_ms: u32,
    dsd_pcm_rate: u32,
    assume_alac_layout: bool,
    client_dsp: bool,
    album_client: bool,
    queue: bool,
    dsd_output: DsdOutput,
    interactive: bool,
    first_position_ms: u64,
    first_position_samples: Option<u64>,
    output_rate: Option<u32>,
    tone: ToneControls,
    normalize: Mode,
    normalization_catalog: Catalog,
    data_dir: PathBuf,
}

fn settings(normalization_catalog: Catalog, data_dir: PathBuf, start: &Start) -> ProducerSettings {
    ProducerSettings {
        prepared_album: None,
        pre_downmix: start.pre_downmix.clone(),
        native_channels: start.native_channels,
        integer_pcm: start.integer_pcm,
        float64: start.float64,
        transport_epoch: 0,
        target_lufs: start.target_lufs,
        pcm_window_ms: start.pcm_window_ms,
        dsd_pcm_rate: start.dsd_pcm_rate,
        assume_alac_layout: start.assume_alac_layout,
        client_dsp: start.client_dsp,
        album_client: start.album_dsp == AlbumDelivery::Client,
        queue: start.queue,
        dsd_output: start.dsd_output,
        interactive: start.interactive,
        first_position_ms: 0,
        first_position_samples: None,
        output_rate: start.output_rate,
        tone: start.tone,
        normalize: start.normalize,
        normalization_catalog,
        data_dir,
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct StreamFailure {
    code: &'static str,
    message: &'static str,
}

impl StreamFailure {
    pub(super) fn parental(code: &str) -> Self {
        let code = match code {
            "parental_outside_schedule" => "parental_outside_schedule",
            "parental_daily_limit" => "parental_daily_limit",
            "parental_weekly_limit" => "parental_weekly_limit",
            "parental_artist_blocked" => "parental_artist_blocked",
            "parental_conflict" => "parental_conflict",
            _ => "parental_policy_unavailable",
        };
        Self {
            code,
            message: "playback is restricted by this account's parental policy",
        }
    }
    const INVALID_START: Self = Self {
        code: "invalid_start",
        message: "the first message must be a valid playback start request",
    };
    const INVALID_SEEK: Self = Self {
        code: "invalid_seek",
        message: "the requested source position is outside this track",
    };
    const INVALID_CONTROL: Self = Self {
        code: "invalid_control",
        message: "the interactive control, epoch or queue revision is invalid",
    };
    const STATE_FAILED: Self = Self {
        code: "state_failed",
        message: "the private playback checkpoint could not be saved or restored",
    };
    const STATE_CONFLICT: Self = Self {
        code: "state_conflict",
        message: "another playback session owns this saved profile",
    };
    const ALBUM_PROFILE_BUSY: Self = Self {
        code: "album_profile_busy",
        message: "album DSP profiles remained busy; retry shortly",
    };
    const ENRICHMENT_PLAYBACK_BUSY: Self = Self {
        code: "enrichment_playback_busy",
        message: "enrichment is running for this library; wait until it finishes before starting playback",
    };
    const ALBUM_PROFILE_UNAVAILABLE: Self = Self {
        code: "album_profile_unavailable",
        message: "album DSP profiles could not be read; retain the private store and check server logs",
    };
    const INVALID_ACK: Self = Self {
        code: "invalid_ack",
        message: "an acknowledgement must be monotonic and cannot exceed sent frames",
    };
    const TRACK_NOT_FOUND: Self = Self {
        code: "track_not_found",
        message: "the requested catalog track is unavailable",
    };
    const CATALOG_UNAVAILABLE: Self = Self {
        code: "catalog_unavailable",
        message: "the catalog is not available for playback",
    };
    const SOURCE_CHANGED: Self = Self {
        code: "source_changed",
        message: "the catalogued audio source changed; scan it again before streaming",
    };
    const SOURCE_UNAVAILABLE: Self = Self {
        code: "source_unavailable",
        message: "the catalogued audio source is unavailable",
    };
    const DSD_UNSUPPORTED: Self = Self {
        code: "unsupported_dsd_output",
        message: "original DSD transport requires uncompressed DSD64/128/256/512 mono/stereo with one source clock per stream",
    };
    const DECODE_FAILED: Self = Self {
        code: "decode_failed",
        message: "the catalogued audio source could not be decoded",
    };
    const PROCESSING_FAILED: Self = Self {
        code: "processing_failed",
        message: "the audio stream could not be processed safely",
    };
    const AUTHENTICATION_EXPIRED: Self = Self {
        code: "authentication_expired",
        message: "the account session expired, was revoked, or no longer permits playback",
    };
    const ACK_TIMEOUT: Self = Self {
        code: "ack_timeout",
        message: "the client did not acknowledge audio consumption in time",
    };
    const HISTORY_FAILED: Self = Self {
        code: "history_failed",
        message: "the listening history could not be saved",
    };
    const HISTORY_SOURCE: Self = Self {
        code: "history_failed",
        message: "history source changed or became unavailable; rescan the library",
    };
    const HISTORY_BUSY: Self = Self {
        code: "history_failed",
        message: "history storage remained busy; saving was not confirmed",
    };
    const HISTORY_READ: Self = Self {
        code: "history_failed",
        message: "private history storage could not be read; retain the file and check the server log",
    };
    const HISTORY_WRITE: Self = Self {
        code: "history_failed",
        message: "private history storage could not be written; check disk space and permissions",
    };
    const HISTORY_TIMEOUT: Self = Self {
        code: "history_failed",
        message: "history saving timed out; its final status is uncertain",
    };
    const SERVER_SHUTDOWN: Self = Self {
        code: "server_shutdown",
        message: "the server is shutting down",
    };
    const STREAM_FAILED: Self = Self {
        code: "stream_failed",
        message: "the playback worker stopped unexpectedly",
    };
}

/// Exact original-bit timeline; absent for PCM, independent of carrier padding.
#[derive(Clone, Copy, Serialize)]
struct DsdFacts {
    source_rate: u32,
    source_samples: u64,
    position_samples: u64,
}

#[derive(Serialize)]
struct FormatFrame {
    #[serde(skip_serializing_if = "Option::is_none")]
    source_precision: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    album_normalization: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    album_dsp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_mask: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    integer_pcm: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pcm_integrity: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    normalization_reference_lufs: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dsd_pcm_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_dsp: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    assume_alac_layout: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pcm_peak: Option<f64>,
    #[serde(rename = "type")]
    kind: &'static str,
    track: String,
    encoding: &'static str,
    #[serde(flatten)]
    original: Option<DsdFacts>,
    sample_rate: u32,
    channels: u16,
    duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    position_ms: Option<u64>,
    max_unacknowledged_frames: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_frame: Option<u64>,
}

#[derive(Clone, Copy)]
struct SourcePosition {
    frames: u64,
    sample_rate: u32,
}

impl SourcePosition {
    fn milliseconds(self) -> u64 {
        frames_to_milliseconds(self.frames, self.sample_rate)
    }
}

#[derive(Serialize)]
struct TrackFrame {
    #[serde(rename = "type")]
    kind: &'static str,
    index: usize,
    track: String,
    start_frame: u64,
    duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    position_ms: Option<u64>,
    #[serde(skip)]
    source_position: Option<SourcePosition>,
}

#[derive(Serialize)]
struct TrackEndFrame {
    #[serde(skip)]
    source_end: Option<SourcePosition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    programme_end_frame: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_integrity: Option<serde_json::Value>,
    #[serde(rename = "type")]
    kind: &'static str,
    index: usize,
    track: String,
    end_frame: u64,
}

#[derive(Serialize)]
struct EofFrame {
    #[serde(skip_serializing_if = "Option::is_none")]
    integer_pcm: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_integrity: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pcm_sha256: Option<String>,
    #[serde(rename = "type")]
    kind: &'static str,
    frames: u64,
}

#[derive(Serialize)]
struct ErrorFrame {
    #[serde(rename = "type")]
    kind: &'static str,
    code: &'static str,
    message: &'static str,
}

#[derive(Serialize)]
struct RecordedFrame {
    #[serde(rename = "type")]
    kind: &'static str,
    ms_played: u64,
    completed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    track: Option<String>,
}

enum ProducerEvent {
    Preparing,
    Format(FormatFrame),
    Track(TrackFrame),
    TrackEnd(TrackEndFrame),
    Audio {
        bytes: Vec<u8>,
        frames: u64,
    },
    Eof {
        integer_pcm: Option<serde_json::Value>,
        frames: u64,
        source_integrity: Option<aede_audio::integrity::SourceReport>,
    },
    Error(StreamFailure),
}

enum ProducerStop {
    Cancelled,
    Failed(StreamFailure),
}

#[path = "playback_integer.rs"]
mod integer_transport;

#[path = "playback_dsd.rs"]
mod dsd_transport;

#[path = "playback_api_producer.rs"]
mod producer;
use producer::spawn_producer;

#[path = "playback_api_history.rs"]
mod history;
use history::ListeningTimeline;

#[derive(Default)]
struct Acknowledgements {
    sent: u64,
    consumed: u64,
    max_pending: u64,
    waiting_since: Option<Instant>,
}

impl Acknowledgements {
    fn with_window(max_pending: u64) -> Self {
        Self {
            max_pending,
            ..Self::default()
        }
    }

    fn available(&self) -> u64 {
        self.max_pending
            .saturating_sub(self.sent.saturating_sub(self.consumed))
    }

    fn sent(&mut self, frames: u64, now: Instant) -> Result<(), StreamFailure> {
        self.sent = self
            .sent
            .checked_add(frames)
            .ok_or(StreamFailure::PROCESSING_FAILED)?;
        if self.sent > self.consumed && self.waiting_since.is_none() {
            self.waiting_since = Some(now);
        }
        Ok(())
    }

    fn acknowledge(&mut self, frames: u64, now: Instant) -> Result<bool, StreamFailure> {
        if frames < self.consumed || frames > self.sent {
            return Err(StreamFailure::INVALID_ACK);
        }
        if frames > self.consumed {
            self.consumed = frames;
            self.waiting_since = (self.sent > self.consumed).then_some(now);
            return Ok(true);
        }
        Ok(false)
    }

    fn deadline(&self) -> Option<Instant> {
        self.waiting_since.map(|waiting| waiting + ACK_TIMEOUT)
    }
}

struct DriveEnd {
    acknowledged_frames: u64,
    sample_rate: Option<u32>,
    completed: bool,
    failure: Option<StreamFailure>,
    notify: bool,
    control: Option<interactive::Control>,
}

impl DriveEnd {
    fn stopped(
        acknowledgements: &Acknowledgements,
        sample_rate: Option<u32>,
        failure: Option<StreamFailure>,
        notify: bool,
    ) -> Self {
        Self {
            acknowledged_frames: acknowledgements.consumed,
            sample_rate,
            completed: false,
            failure,
            notify,
            control: None,
        }
    }

    fn settle_quota(&mut self, outcome: Result<(), StreamFailure>) {
        if let Err(failure) = outcome {
            self.failure.get_or_insert(failure);
            self.notify = true;
            self.completed = false;
            // A control may already have contributed its ACK. Keep that
            // cursor, but do not reset or report success for a failed epoch.
            self.control = None;
        }
    }
}

async fn receive_start(
    socket: &mut WebSocket,
    state: &ApiState,
    captured: &auth::Principal,
    shutdown: &mut crate::shutdown::Receiver,
) -> Result<Start, Option<StreamFailure>> {
    let mut authorization = tokio::time::interval(AUTH_RECHECK_INTERVAL);
    authorization.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let deadline = tokio::time::sleep(START_TIMEOUT);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => return Err(Some(StreamFailure::INVALID_START)),
            _ = shutdown.recv() => return Err(Some(StreamFailure::SERVER_SHUTDOWN)),
            _ = authorization.tick() => {
                if let Err(failure) = authorized(state, captured, false, shutdown).await {
                    return Err(Some(failure));
                }
            }
            incoming = socket.recv() => {
                let Some(incoming) = incoming else {
                    return Err(None);
                };
                let incoming = match incoming {
                    Ok(incoming) => incoming,
                    Err(_) => return Err(None),
                };
                match incoming {
                    Message::Text(input) => return Start::parse(&input).map_err(Some),
                    Message::Ping(payload) => {
                        if events::send_message(socket, Message::Pong(payload)).await.is_err() {
                            return Err(None);
                        }
                    }
                    Message::Pong(_) => {}
                    Message::Close(_) => return Err(None),
                    Message::Binary(_) => return Err(Some(StreamFailure::INVALID_START)),
                }
            }
        }
    }
}

async fn wait_for_format(socket: &mut WebSocket) -> Result<bool, StreamFailure> {
    let Some(incoming) = socket.recv().await else {
        return Ok(false);
    };
    let incoming = incoming.map_err(|_| StreamFailure::STREAM_FAILED)?;
    match incoming {
        Message::Ping(payload) => {
            events::send_message(socket, Message::Pong(payload))
                .await
                .map_err(|_| StreamFailure::STREAM_FAILED)?;
            Ok(true)
        }
        Message::Pong(_) => Ok(true),
        Message::Close(_) => Ok(false),
        Message::Text(_) | Message::Binary(_) => Err(StreamFailure::INVALID_ACK),
    }
}

async fn authorized(
    state: &ApiState,
    captured: &auth::Principal,
    touch: bool,
    shutdown: &mut crate::shutdown::Receiver,
) -> Result<(), StreamFailure> {
    // Credential/policy workers can outlive this wait. Keep shutdown responsive
    // and bound how long a disconnected peer can retain a playback connection.
    let confirmation = tokio::select! {
        biased;
        _ = shutdown.recv() => return Err(StreamFailure::SERVER_SHUTDOWN),
        confirmation = tokio::time::timeout(
            AUTH_CHECK_TIMEOUT, check_authorized(state, captured, touch),
        ) => confirmation,
    };
    if matches!(confirmation, Ok(true)) {
        Ok(())
    } else {
        Err(crate::parental::pcm::failure(state).unwrap_or(StreamFailure::AUTHENTICATION_EXPIRED))
    }
}

async fn check_authorized(state: &ApiState, captured: &auth::Principal, touch: bool) -> bool {
    let publication = state.parental.catalog_revision();
    let Ok(Some(accounts)) = auth::current_accounts(state).await else {
        return false;
    };
    let Ok(principal) = auth::principal(
        state,
        &accounts,
        auth::session_token(captured),
        touch,
        Instant::now(),
    ) else {
        return false;
    };
    if auth::require_mutation(&principal).is_err() {
        return false;
    }
    let policy_allowed = if let Some(session) = &state.parental_pcm {
        session.check(state).await
    } else if state.parental_scope.is_some() {
        let for_check = state.clone();
        let owner = principal.owner.clone();
        crate::parental::blocking(state, move || {
            crate::parental::confirm(&for_check)?;
            if !crate::parental::supervised(&for_check) {
                return Ok(());
            }
            crate::parental::load(&for_check)?
                .check_schedule(
                    &owner,
                    aede_core::clock::now_seconds(),
                    &aede_core::parental::Media::Music { track: None },
                )
                .map_err(|reason| crate::parental::refused(&reason))
        })
        .await
        .is_ok()
    } else {
        return true;
    };
    // Policy/lease work can wait after the first credential read. Its success
    // must not revive a login revoked while that work was pending.
    policy_allowed
        && auth::socket_live(
            state,
            &auth::SocketIdentity {
                session: Some(captured.clone()),
                administrative: false,
            },
        )
        .await
        && publication == state.parental.catalog_revision()
}

async fn quota_update(
    operation: impl std::future::Future<Output = Result<(), ApiError>>,
    shutdown: &mut crate::shutdown::Receiver,
) -> Result<(), StreamFailure> {
    tokio::select! {
        biased;
        _ = shutdown.recv() => Err(StreamFailure::SERVER_SHUTDOWN),
        result = tokio::time::timeout(AUTH_CHECK_TIMEOUT, operation) => match result {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(StreamFailure::parental(error.code)),
            Err(_) => Err(StreamFailure::parental("parental_policy_unavailable")),
        },
    }
}

async fn send_json(socket: &mut WebSocket, value: impl Serialize) -> Result<(), ()> {
    let payload = serde_json::to_string(&value).map_err(|_| ())?;
    events::send_message(socket, Message::Text(payload)).await
}

async fn send_failure(
    socket: &mut WebSocket,
    failure: StreamFailure,
    shutdown: &mut crate::shutdown::Receiver,
) {
    let payload = match serde_json::to_string(&ErrorFrame {
        kind: "error",
        code: failure.code,
        message: failure.message,
    }) {
        Ok(payload) => payload,
        Err(_) => {
            eprintln!("API playback failure encoding failed: {}", failure.code);
            return;
        }
    };
    for (stage, message) in [
        ("error", Message::Text(payload)),
        (
            "close",
            Message::Close(Some(CloseFrame {
                code: close_code::POLICY,
                reason: "playback stream stopped".into(),
            })),
        ),
    ] {
        let reason = match tokio::time::timeout(WEBSOCKET_SEND_TIMEOUT, socket.send(message)).await
        {
            Ok(Ok(())) => continue,
            Ok(Err(_)) => "transport failed",
            Err(_) => "send deadline",
        };
        eprintln!(
            "API playback {stage} notification failed: {} ({reason})",
            failure.code
        );
        return;
    }
    // Do not drop TCP with client ACKs still in flight. They are transport
    // cleanup only: the consumed-frame snapshot and history are already sealed.
    if let Err(reason) = finish_failure_close(socket, shutdown, CLOSE_TIMEOUT).await {
        eprintln!(
            "API playback close handshake stopped: {} ({reason})",
            failure.code
        );
    }
}

async fn finish_failure_close(
    socket: &mut WebSocket,
    shutdown: &mut crate::shutdown::Receiver,
    timeout: Duration,
) -> Result<(), &'static str> {
    let closing = tokio::time::timeout(timeout, async {
        let mut bytes = 0_usize;
        for _ in 0..MAX_CLOSE_MESSAGES {
            let size = match socket.recv().await {
                Some(Ok(Message::Close(_))) => return Ok(()),
                Some(Ok(Message::Text(text))) => text.len(),
                Some(Ok(Message::Binary(bytes) | Message::Ping(bytes) | Message::Pong(bytes))) => {
                    bytes.len()
                }
                Some(Err(_)) => return Err("transport failed"),
                None => return Err("peer disconnected before close reply"),
            };
            bytes = bytes.saturating_add(size);
            if bytes > MAX_CLOSE_BYTES {
                return Err("close input byte limit");
            }
        }
        Err("close input message limit")
    });
    tokio::select! {
        biased;
        _ = shutdown.recv() => Err("server shutdown"),
        result = closing => result.unwrap_or(Err("close reply deadline")),
    }
}

async fn send_close(socket: &mut WebSocket) {
    let _ = events::send_message(socket, Message::Close(None)).await;
}

async fn keep_authorized(
    state: &ApiState,
    captured: &auth::Principal,
    last_check: &mut Instant,
    force: bool,
    shutdown: &mut crate::shutdown::Receiver,
) -> Result<(), StreamFailure> {
    if force || last_check.elapsed() >= AUTH_RECHECK_INTERVAL {
        authorized(state, captured, false, shutdown).await?;
        *last_check = Instant::now();
    }
    Ok(())
}

async fn receive_ack(
    socket: &mut WebSocket,
    acknowledgements: &mut Acknowledgements,
) -> Result<bool, StreamFailure> {
    let Some(incoming) = socket.recv().await else {
        return Ok(false);
    };
    let incoming = incoming.map_err(|_| StreamFailure::STREAM_FAILED)?;
    match incoming {
        Message::Text(input) => {
            let ClientFrame::Ack { frames } =
                serde_json::from_str(&input).map_err(|_| StreamFailure::INVALID_ACK)?;
            acknowledgements.acknowledge(frames, Instant::now())?;
            Ok(true)
        }
        Message::Ping(payload) => {
            events::send_message(socket, Message::Pong(payload))
                .await
                .map_err(|_| StreamFailure::STREAM_FAILED)?;
            Ok(true)
        }
        Message::Pong(_) => Ok(true),
        Message::Close(_) => Ok(false),
        Message::Binary(_) => Err(StreamFailure::INVALID_ACK),
    }
}

struct DriveMode<'a> {
    album_preparation: bool,
    queue: bool,
    interactive: Option<&'a interactive::Epoch>,
    #[cfg(test)]
    check_authorization_on_tick: bool,
}

async fn drive(
    socket: &mut WebSocket,
    state: &ApiState,
    captured: &auth::Principal,
    receiver: &mut mpsc::Receiver<ProducerEvent>,
    shutdown: &mut crate::shutdown::Receiver,
    sources: &[TrackSource],
    mode: DriveMode<'_>,
    timeline: &mut ListeningTimeline,
) -> DriveEnd {
    let mut owned = state.clone();
    owned.parental_pcm = match crate::parental::pcm::begin(state, captured).await {
        Ok(session) => session,
        Err(error) => {
            return DriveEnd {
                acknowledged_frames: 0,
                sample_rate: None,
                completed: false,
                failure: Some(StreamFailure::parental(error.code)),
                notify: true,
                control: None,
            };
        }
    };
    let mut end = drive_inner(
        socket, &owned, captured, receiver, shutdown, sources, mode, timeline,
    )
    .await;
    // Release a producer blocked on its bounded channel before quota cleanup
    // needs another worker from the same blocking pool.
    receiver.close();
    if let Some(session) = &owned.parental_pcm {
        if let Some(rate) = end.sample_rate {
            session.observe(frames_to_milliseconds(end.acknowledged_frames, rate));
        }
        end.settle_quota(quota_update(session.close(&owned), shutdown).await);
    }
    end
}

async fn drive_inner(
    socket: &mut WebSocket,
    state: &ApiState,
    captured: &auth::Principal,
    receiver: &mut mpsc::Receiver<ProducerEvent>,
    shutdown: &mut crate::shutdown::Receiver,
    sources: &[TrackSource],
    mode: DriveMode<'_>,
    timeline: &mut ListeningTimeline,
) -> DriveEnd {
    let DriveMode {
        queue,
        interactive,
        album_preparation,
        #[cfg(test)]
        check_authorization_on_tick,
    } = mode;
    #[cfg(not(test))]
    let check_authorization_on_tick = true;
    let mut authorization = tokio::time::interval(AUTH_RECHECK_INTERVAL);
    authorization.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_authentication = Instant::now();
    let source_deadline = tokio::time::sleep(SOURCE_READY_TIMEOUT);
    tokio::pin!(source_deadline);
    let preparation_deadline = tokio::time::sleep(album_normalization::MAX_PREPARATION);
    tokio::pin!(preparation_deadline);
    let mut before_format_ack = Acknowledgements::default();
    let initial = loop {
        tokio::select! {
            event = receiver.recv() => match event {
                Some(ProducerEvent::Preparing) if album_preparation => {
                    if interactive::send_stream_json(socket, &serde_json::json!({"type":"preparing","stage":"album_normalization"}), interactive).await.is_err() {
                        return DriveEnd::stopped(&before_format_ack, None, None, false);
                    }
                    source_deadline.as_mut().reset(tokio::time::Instant::now() + SOURCE_READY_TIMEOUT);
                }
                Some(event) => break event,
                None => return DriveEnd {
                    acknowledged_frames: 0,
                    sample_rate: None,
                    completed: false,
                    failure: Some(StreamFailure::STREAM_FAILED),
                    notify: true,
                    control: None,
                },
            },
            _ = authorization.tick(), if check_authorization_on_tick => {
                if let Err(failure) = keep_authorized(state, captured, &mut last_authentication, true, shutdown).await {
                    return DriveEnd {
                        acknowledged_frames: 0,
                        sample_rate: None,
                        completed: false,
                        failure: Some(failure),
                        notify: true,
                        control: None,
                    };
                }
            }
            _ = shutdown.recv() => return DriveEnd {
                acknowledged_frames: 0,
                sample_rate: None,
                completed: false,
                failure: Some(StreamFailure::SERVER_SHUTDOWN),
                notify: true,
                control: None,
            },
            incoming = async {
                if interactive.is_some() {
                    interactive::receive(socket, &mut before_format_ack, interactive).await
                } else {
                    wait_for_format(socket).await.map(|open| if open { interactive::Incoming::Continue } else { interactive::Incoming::Closed })
                }
            } => match incoming {
                Ok(interactive::Incoming::Continue) => {}
                Ok(interactive::Incoming::Control(interactive::Control::Stop)) => {
                    let mut end = DriveEnd::stopped(&before_format_ack, None, None, false);
                    end.control = Some(interactive::Control::Stop);
                    return end;
                }
                Ok(interactive::Incoming::Control(_)) => return DriveEnd::stopped(&before_format_ack, None, Some(StreamFailure::INVALID_CONTROL), true),
                Ok(interactive::Incoming::Closed) => return DriveEnd {
                    acknowledged_frames: 0,
                    sample_rate: None,
                    completed: false,
                    failure: None,
                    notify: false,
                    control: None,
                },
                Err(failure) => return DriveEnd {
                    acknowledged_frames: 0,
                    sample_rate: None,
                    completed: false,
                    failure: Some(failure),
                    notify: true,
                    control: None,
                },
            },
            _ = &mut preparation_deadline, if album_preparation => return DriveEnd::stopped(&before_format_ack, None, Some(StreamFailure::SOURCE_UNAVAILABLE), true),
            _ = &mut source_deadline => return DriveEnd {
                acknowledged_frames: 0,
                sample_rate: None,
                completed: false,
                failure: Some(StreamFailure::SOURCE_UNAVAILABLE),
                notify: true,
                control: None,
            },
        }
    };
    let mut format = match initial {
        ProducerEvent::Format(format) => format,
        ProducerEvent::Error(failure) => {
            return DriveEnd {
                acknowledged_frames: 0,
                sample_rate: None,
                completed: false,
                failure: Some(failure),
                notify: true,
                control: None,
            };
        }
        ProducerEvent::Preparing
        | ProducerEvent::Audio { .. }
        | ProducerEvent::Eof { .. }
        | ProducerEvent::Track(_)
        | ProducerEvent::TrackEnd(_) => {
            return DriveEnd {
                acknowledged_frames: 0,
                sample_rate: None,
                completed: false,
                failure: Some(StreamFailure::STREAM_FAILED),
                notify: true,
                control: None,
            };
        }
    };
    let mut acknowledgements = Acknowledgements::with_window(format.max_unacknowledged_frames);
    if let Some(session) = &state.parental_pcm
        && let Err(failure) = quota_update(session.activate(state), shutdown).await
    {
        return DriveEnd::stopped(
            &acknowledgements,
            Some(format.sample_rate),
            Some(failure),
            true,
        );
    }
    if let Err(failure) =
        keep_authorized(state, captured, &mut last_authentication, true, shutdown).await
    {
        return DriveEnd::stopped(
            &acknowledgements,
            Some(format.sample_rate),
            Some(failure),
            true,
        );
    }
    if interactive::send_stream_json(socket, &format, interactive)
        .await
        .is_err()
    {
        return DriveEnd::stopped(&acknowledgements, Some(format.sample_rate), None, false);
    }
    let mut transport_digest = if format.pcm_integrity == Some("sha256") {
        match aede_audio::integrity::TransportDigest::new(
            0,
            usize::from(format.channels) * if format.encoding == "f64le" { 8 } else { 4 },
        ) {
            Ok(digest) => Some(digest),
            Err(_) => {
                return DriveEnd::stopped(
                    &acknowledgements,
                    Some(format.sample_rate),
                    Some(StreamFailure::PROCESSING_FAILED),
                    true,
                );
            }
        }
    } else {
        None
    };
    let mut pending = None;
    let mut eof = None;
    let mut producer_progress = Instant::now();
    let mut checkpoint_at = Instant::now();
    loop {
        if let Some(session) = &state.parental_pcm {
            session.observe(frames_to_milliseconds(
                acknowledgements.consumed,
                format.sample_rate,
            ));
            session.sent(frames_to_milliseconds(
                acknowledgements.sent,
                format.sample_rate,
            ));
        }
        if interactive.is_some_and(|epoch| epoch.checkpoint_failed()) {
            return DriveEnd::stopped(
                &acknowledgements,
                Some(format.sample_rate),
                Some(StreamFailure::STATE_FAILED),
                true,
            );
        }
        if let Some(event) = pending.take() {
            match event {
                ProducerEvent::Audio {
                    mut bytes,
                    mut frames,
                } => {
                    let mut accepted = frames.min(acknowledgements.available());
                    if let Some(session) = &state.parental_pcm {
                        accepted = accepted
                            .min(session.available(acknowledgements.sent, format.sample_rate));
                    }
                    if accepted == 0 {
                        // The window is full. Requeue this exact producer
                        // block and fall through to `select!` so an ACK,
                        // shutdown, revocation or timeout can make progress.
                        pending = Some(ProducerEvent::Audio { bytes, frames });
                    } else {
                        if accepted < frames {
                            let remaining = if format.integer_pcm.is_some() {
                                match aede_audio::integer_transport::split_packet(
                                    &bytes,
                                    usize::from(format.channels),
                                    accepted,
                                ) {
                                    Ok((prefix, remaining)) => {
                                        bytes = prefix;
                                        remaining
                                    }
                                    Err(_) => {
                                        return DriveEnd::stopped(
                                            &acknowledgements,
                                            Some(format.sample_rate),
                                            Some(StreamFailure::PROCESSING_FAILED),
                                            true,
                                        );
                                    }
                                }
                            } else {
                                let frame_count =
                                    usize::try_from(frames).ok().filter(|count| *count > 0);
                                let frame_bytes = frame_count
                                    .and_then(|count| {
                                        bytes.len().checked_div(count).map(|width| (count, width))
                                    })
                                    .filter(|(count, width)| {
                                        *width > 0
                                            && count
                                                .checked_mul(*width)
                                                .is_some_and(|length| length == bytes.len())
                                    })
                                    .map(|(_, width)| width)
                                    .ok_or(StreamFailure::PROCESSING_FAILED);
                                let Ok(frame_bytes) = frame_bytes else {
                                    return DriveEnd::stopped(
                                        &acknowledgements,
                                        Some(format.sample_rate),
                                        Some(StreamFailure::PROCESSING_FAILED),
                                        true,
                                    );
                                };
                                let split = usize::try_from(accepted)
                                    .ok()
                                    .and_then(|count| count.checked_mul(frame_bytes));
                                let Some(split) = split.filter(|split| *split <= bytes.len())
                                else {
                                    return DriveEnd::stopped(
                                        &acknowledgements,
                                        Some(format.sample_rate),
                                        Some(StreamFailure::PROCESSING_FAILED),
                                        true,
                                    );
                                };
                                bytes.split_off(split)
                            };
                            frames -= accepted;
                            pending = Some(ProducerEvent::Audio {
                                bytes: remaining,
                                frames,
                            });
                            frames = accepted;
                        }
                        if let Err(failure) = keep_authorized(
                            state,
                            captured,
                            &mut last_authentication,
                            false,
                            shutdown,
                        )
                        .await
                        {
                            return DriveEnd::stopped(
                                &acknowledgements,
                                Some(format.sample_rate),
                                Some(failure),
                                true,
                            );
                        }
                        if let Some(digest) = &mut transport_digest
                            && digest.push(0, &bytes).is_err()
                        {
                            return DriveEnd::stopped(
                                &acknowledgements,
                                Some(format.sample_rate),
                                Some(StreamFailure::PROCESSING_FAILED),
                                true,
                            );
                        }
                        if events::send_message(socket, Message::Binary(bytes))
                            .await
                            .is_err()
                        {
                            return DriveEnd::stopped(
                                &acknowledgements,
                                Some(format.sample_rate),
                                None,
                                false,
                            );
                        }
                        if acknowledgements.sent(frames, Instant::now()).is_err() {
                            return DriveEnd::stopped(
                                &acknowledgements,
                                Some(format.sample_rate),
                                Some(StreamFailure::PROCESSING_FAILED),
                                true,
                            );
                        }
                        // Releasing this buffered item lets the decoder continue;
                        // give it a fresh bounded interval to produce the next one.
                        producer_progress = Instant::now();
                        continue;
                    }
                }
                ProducerEvent::Eof {
                    integer_pcm,
                    frames,
                    source_integrity,
                } => {
                    if frames != acknowledgements.sent {
                        return DriveEnd::stopped(
                            &acknowledgements,
                            Some(format.sample_rate),
                            Some(StreamFailure::STREAM_FAILED),
                            true,
                        );
                    }
                    if let Err(failure) =
                        keep_authorized(state, captured, &mut last_authentication, false, shutdown)
                            .await
                    {
                        return DriveEnd::stopped(
                            &acknowledgements,
                            Some(format.sample_rate),
                            Some(failure),
                            true,
                        );
                    }
                    if interactive::send_stream_json(
                        socket,
                        &EofFrame {
                            integer_pcm,
                            source_integrity: source_integrity
                                .as_ref()
                                .map(aede_audio::integrity::source_report_json),
                            pcm_sha256: transport_digest.as_ref().map(|digest| digest.digest()),
                            kind: "eof",
                            frames,
                        },
                        interactive,
                    )
                    .await
                    .is_err()
                    {
                        return DriveEnd::stopped(
                            &acknowledgements,
                            Some(format.sample_rate),
                            None,
                            false,
                        );
                    }
                    eof = Some(frames);
                    continue;
                }
                ProducerEvent::Format(next) => {
                    if !queue
                        || next.start_frame != Some(acknowledgements.sent)
                        || next.sample_rate != format.sample_rate
                        || next.encoding != format.encoding
                    {
                        return DriveEnd::stopped(
                            &acknowledgements,
                            Some(format.sample_rate),
                            Some(StreamFailure::STREAM_FAILED),
                            true,
                        );
                    }
                    if acknowledgements.sent != acknowledgements.consumed {
                        // Channel changes require the client to drain its old
                        // device format before any differently laid out bytes.
                        pending = Some(ProducerEvent::Format(next));
                    } else {
                        if let Err(failure) = keep_authorized(
                            state,
                            captured,
                            &mut last_authentication,
                            false,
                            shutdown,
                        )
                        .await
                        {
                            return DriveEnd::stopped(
                                &acknowledgements,
                                Some(format.sample_rate),
                                Some(failure),
                                true,
                            );
                        }
                        if interactive::send_stream_json(socket, &next, interactive)
                            .await
                            .is_err()
                        {
                            return DriveEnd::stopped(
                                &acknowledgements,
                                Some(format.sample_rate),
                                None,
                                false,
                            );
                        }
                        acknowledgements.max_pending = next.max_unacknowledged_frames;
                        format = next;
                        producer_progress = Instant::now();
                        continue;
                    }
                }
                ProducerEvent::Track(track) => {
                    if let Err(failure) = timeline.begin(
                        &track,
                        acknowledgements.sent,
                        format.sample_rate,
                        format.original,
                        sources,
                    ) {
                        return DriveEnd::stopped(
                            &acknowledgements,
                            Some(format.sample_rate),
                            Some(failure),
                            true,
                        );
                    }
                    if queue
                        && interactive::send_stream_json(socket, &track, interactive)
                            .await
                            .is_err()
                    {
                        return DriveEnd::stopped(
                            &acknowledgements,
                            Some(format.sample_rate),
                            None,
                            false,
                        );
                    }
                    continue;
                }
                ProducerEvent::TrackEnd(track) => {
                    if let Err(failure) = timeline.end(&track, acknowledgements.sent) {
                        return DriveEnd::stopped(
                            &acknowledgements,
                            Some(format.sample_rate),
                            Some(failure),
                            true,
                        );
                    }
                    if queue
                        && interactive::send_stream_json(socket, &track, interactive)
                            .await
                            .is_err()
                    {
                        return DriveEnd::stopped(
                            &acknowledgements,
                            Some(format.sample_rate),
                            None,
                            false,
                        );
                    }
                    continue;
                }
                ProducerEvent::Preparing => {
                    return DriveEnd::stopped(
                        &acknowledgements,
                        Some(format.sample_rate),
                        Some(StreamFailure::STREAM_FAILED),
                        true,
                    );
                }
                ProducerEvent::Error(failure) => {
                    return DriveEnd::stopped(
                        &acknowledgements,
                        Some(format.sample_rate),
                        Some(failure),
                        true,
                    );
                }
            }
        }
        if eof.is_some_and(|frames| frames == acknowledgements.consumed) {
            return DriveEnd {
                acknowledged_frames: acknowledgements.consumed,
                sample_rate: Some(format.sample_rate),
                completed: true,
                failure: None,
                notify: false,
                control: None,
            };
        }
        let deadline = acknowledgements
            .deadline()
            .unwrap_or_else(|| Instant::now() + Duration::from_secs(24 * 60 * 60));
        let acknowledgement_timeout =
            tokio::time::sleep_until(tokio::time::Instant::from_std(deadline));
        tokio::pin!(acknowledgement_timeout);
        let progress_timeout = tokio::time::sleep_until(tokio::time::Instant::from_std(
            producer_progress + PRODUCER_PROGRESS_TIMEOUT,
        ));
        tokio::pin!(progress_timeout);
        let consumed_before_receive = acknowledgements.consumed;
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(20)), if pending.is_some() && state.parental_pcm.is_some() => {},
            _ = &mut acknowledgement_timeout, if acknowledgements.deadline().is_some() => {
                return DriveEnd::stopped(
                    &acknowledgements,
                    Some(format.sample_rate),
                    Some(StreamFailure::ACK_TIMEOUT),
                    true,
                );
            }
            _ = &mut progress_timeout,
                if pending.is_none()
                    && eof.is_none()
                    && acknowledgements.sent == acknowledgements.consumed =>
            {
                return DriveEnd::stopped(
                    &acknowledgements,
                    Some(format.sample_rate),
                    Some(StreamFailure::SOURCE_UNAVAILABLE),
                    true,
                );
            }
            _ = authorization.tick(), if check_authorization_on_tick => {
                if let Err(failure) = keep_authorized(state, captured, &mut last_authentication, true, shutdown).await {
                    return DriveEnd::stopped(
                        &acknowledgements,
                        Some(format.sample_rate),
                        Some(failure),
                        true,
                    );
                }
            }
            _ = shutdown.recv() => {
                return DriveEnd::stopped(
                    &acknowledgements,
                    Some(format.sample_rate),
                    Some(StreamFailure::SERVER_SHUTDOWN),
                    true,
                );
            }
            incoming = interactive::receive(socket, &mut acknowledgements, interactive) => match incoming {
                Ok(interactive::Incoming::Control(control)) => {
                    let control = if let (interactive::Control::Seek(ms), Some(original)) = (&control, format.original) {
                        let requested = u128::from(*ms) * u128::from(original.source_rate) / 1000;
                        if requested > u128::from(original.source_samples) {
                            return DriveEnd::stopped(&acknowledgements, Some(format.sample_rate),
                                Some(StreamFailure::INVALID_SEEK), true);
                        }
                        interactive::Control::SeekSamples { position: if requested == u128::from(original.source_samples) {
                            original.source_samples
                        } else {
                            (requested / 16 * 16) as u64
                        }, source_index: None }
                    } else { control };
                    if let interactive::Control::SeekSamples { position, .. } = &control
                        && format.original.is_none_or(|original| {
                            *position > original.source_samples
                                || (!position.is_multiple_of(16) && *position != original.source_samples)
                        })
                    {
                        return DriveEnd::stopped(&acknowledgements, Some(format.sample_rate),
                            Some(StreamFailure::INVALID_SEEK), true);
                    }
                    if let Err(failure) = authorized(state, captured, true, shutdown).await {
                        return DriveEnd::stopped(&acknowledgements, Some(format.sample_rate),
                            Some(failure), true);
                    }
                    let control = match control {
                        interactive::Control::SeekSamples { position, .. } => {
                            interactive::Control::SeekSamples { position, source_index: format.index }
                        }
                        other => other,
                    };
                    let mut end = DriveEnd::stopped(&acknowledgements, Some(format.sample_rate), None, false);
                    end.control = Some(control);
                    return end;
                }
                Ok(interactive::Incoming::Continue) => {
                    // A growing ACK can reopen a fresh producer wait after a
                    // long client pause. Pings and duplicate ACKs leave this
                    // deadline untouched.
                    if acknowledgements.consumed > consumed_before_receive {
                        // The ACK is committed only by the selected branch.
                        // Awaiting this read inside `receive_ack` would let
                        // another ready producer event cancel it after the
                        // socket message and frame count were already consumed.
                        if let Err(failure) = authorized(state, captured, true, shutdown).await {
                            return DriveEnd::stopped(
                                &acknowledgements,
                                Some(format.sample_rate),
                                Some(failure),
                                true,
                            );
                        }
                        if checkpoint_at.elapsed() >= Duration::from_secs(5) {
                            if let Some(epoch) = interactive {
                                epoch.checkpoint(timeline, acknowledgements.consumed);
                            }
                            checkpoint_at = Instant::now();
                        }
                        producer_progress = Instant::now();
                    }
                }
                Ok(interactive::Incoming::Closed) => return DriveEnd::stopped(
                    &acknowledgements,
                    Some(format.sample_rate),
                    None,
                    false,
                ),
                Err(failure) => return DriveEnd::stopped(
                    &acknowledgements,
                    Some(format.sample_rate),
                    Some(failure),
                    true,
                ),
            },
            event = receiver.recv(), if pending.is_none() && eof.is_none() => match event {
                Some(event) => {
                    producer_progress = Instant::now();
                    pending = Some(event);
                }
                None => return DriveEnd::stopped(
                    &acknowledgements,
                    Some(format.sample_rate),
                    Some(StreamFailure::STREAM_FAILED),
                    true,
                ),
            },
        }
    }
}

fn frames_to_milliseconds(frames: u64, sample_rate: u32) -> u64 {
    let milliseconds = u128::from(frames).saturating_mul(1_000) / u128::from(sample_rate);
    u64::try_from(milliseconds).unwrap_or(u64::MAX)
}

fn history_error(message: &str) -> ApiError {
    error(StatusCode::INTERNAL_SERVER_ERROR, "history_failed", message)
}

fn lock_for_history(data_dir: &Path) -> Result<StoreLock, ApiError> {
    // A catalog watcher may briefly own the shared store lock immediately
    // after the stream ends. Keep the once-per-socket history record pending
    // for a short, bounded interval instead of silently losing a valid listen.
    wait_for_store_lock(HISTORY_WRITE_TIMEOUT, || StoreLock::try_acquire(data_dir)).map_err(
        |failure| {
            history_error(if failure.kind() == ErrorKind::WouldBlock {
                StreamFailure::HISTORY_BUSY.message
            } else {
                StreamFailure::HISTORY_WRITE.message
            })
        },
    )
}

/// A short personal-store writer must not immediately refuse playback preparation.
pub(super) fn playback_read_lock(data_dir: &Path, wait: Duration) -> std::io::Result<StoreLock> {
    wait_for_store_lock(wait, || StoreLock::try_read(data_dir))
}

pub(super) fn wait_for_store_lock(
    wait: Duration,
    acquire: impl Fn() -> std::io::Result<StoreLock>,
) -> std::io::Result<StoreLock> {
    let deadline = Instant::now() + wait;
    loop {
        match acquire() {
            Ok(lock) => return Ok(lock),
            Err(failure)
                if failure.kind() == ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(failure) => return Err(failure),
        }
    }
}

fn load_history(data_dir: &Path) -> Result<UserData, ApiError> {
    Ok(user::load(&user::user_path(data_dir))
        .map_err(|failure| {
            eprintln!("API playback history read failed: {failure}");
            history_error(StreamFailure::HISTORY_READ.message)
        })?
        .unwrap_or_default())
}

fn history_catalog_failure(failure: store::StoreError) -> ApiError {
    eprintln!("API playback catalog read failed: {failure}");
    history_error(StreamFailure::HISTORY_READ.message)
}

fn sqlite_history_evidence(
    reader: &store::sqlite::browse::Reader,
    data: &UserData,
    owner: &str,
    tracks: &[EntityRef],
) -> Result<Catalog, ApiError> {
    let mut completed = aede_core::listening::completed_tracks(data, owner);
    completed.extend(
        data.listen_later
            .completed
            .iter()
            .filter(|row| row.owner == owner)
            .filter_map(|row| EntityRef::parse_token(&row.reference)),
    );
    let pending: Vec<_> = data
        .listen_later
        .iter()
        .filter(|row| row.owner == owner)
        .filter_map(|row| EntityRef::parse_token(&row.reference))
        .collect();
    reader
        .history_evidence(tracks, &completed.into_iter().collect::<Vec<_>>(), &pending)
        .map_err(history_catalog_failure)
}

fn current_history_source(catalog: &Catalog, original: &TrackSource) -> Option<TrackSource> {
    source_from_catalog(catalog, &original.reference)
        .ok()
        .filter(|current| {
            current.reference == original.reference
                && current.path == original.path
                && current.sacd == original.sacd
                && current
                    .image_member
                    .as_ref()
                    .and_then(aede_core::data_image::Entry::cue_frames)
                    == original
                        .image_member
                        .as_ref()
                        .and_then(aede_core::data_image::Entry::cue_frames)
                && current.file.size == original.file.size
                && current.file.mtime == original.file.mtime
                && current.mtime_subseconds == original.mtime_subseconds
        })
}

#[derive(Default)]
struct HistoryOutcome {
    saved: Vec<usize>,
    failed: bool,
}

#[derive(Clone)]
struct ListenRecord {
    state: ApiState,
    captured: auth::Principal,
    listens: Vec<history::Listened>,
}

impl ListenRecord {
    fn persist(&self) -> Result<HistoryOutcome, ApiError> {
        let _guard = lock_for_history(&self.state.data_dir)?;
        // Revocation wins over every pending occurrence in the batch. Source
        // invalidation is local to its occurrence and cannot erase another
        // acknowledged listen.
        let accounts = auth::load_accounts(&self.state)?.ok_or_else(auth::unauthorized)?;
        let principal = auth::principal(
            &self.state,
            &accounts,
            auth::session_token(&self.captured),
            false,
            Instant::now(),
        )?;
        auth::require_mutation(&principal)?;
        let path = store::catalog_path(&self.state.data_dir);
        let mut data = load_history(&self.state.data_dir)?;
        let reader = if store::sqlite::is_catalog(&path) {
            // The writer lock pins the on-disk publication, even when the catalogue
            // watcher has not yet adopted it.
            Some(
                store::sqlite::browse::Reader::open(&path)
                    .map_err(history_catalog_failure)?
                    .ok_or_else(unavailable)?,
            )
        } else {
            None
        };
        let references: Vec<_> = self
            .listens
            .iter()
            .map(|listen| listen.source.reference.clone())
            .collect();
        let mut catalog = if let Some(reader) = &reader {
            sqlite_history_evidence(reader, &data, &principal.owner, &references)?
        } else {
            let catalog = store::load(&path)
                .map_err(history_catalog_failure)?
                .ok_or_else(unavailable)?;
            user::reconcile(&mut data, &catalog);
            catalog
        };
        let mut outcome = HistoryOutcome::default();
        let mut verified = Vec::new();
        for listen in &self.listens {
            let original = &listen.source;
            let Some(current) = current_history_source(&catalog, original) else {
                outcome.failed = true;
                continue;
            };
            if validate_playback_source(original).is_err() {
                outcome.failed = true;
                continue;
            }
            verified.push((listen, current.file.id));
        }
        if let Some(reader) = &reader {
            let played: Vec<_> = verified
                .iter()
                .filter(|(listen, _)| listen.ms_played > 0)
                .filter_map(|(_, id)| catalog.file(*id))
                .collect();
            if reader
                .reattach_played_tracks(&mut data, &principal.owner, &played, &self.state.data_dir)
                .map_err(history_catalog_failure)?
            {
                catalog = sqlite_history_evidence(reader, &data, &principal.owner, &references)?;
            }
        }
        for (listen, file_id) in verified {
            if validate_source(&listen.source).is_err() {
                outcome.failed = true;
                continue;
            }
            aede_core::listen_later::observe(
                &catalog,
                &mut data,
                &principal.owner,
                &listen.source.reference,
                listen.started_stamp,
                &listen.heard,
                listen.end_us,
            );
            if listen.ms_played > 0 {
                if let Some(file) = catalog.file(file_id) {
                    let fingerprint = listen
                        .source
                        .file
                        .fingerprint
                        .as_ref()
                        .map(|fingerprint| fingerprint.data.as_str());
                    data.remember_played_source(file, fingerprint);
                }
                data.record_play(Play {
                    position_ms: Some(listen.position_ms),
                    owner: principal.owner.clone(),
                    track: listen.source.reference.clone(),
                    at: listen.started_at,
                    ms_played: listen.ms_played,
                    completed: listen.completed,
                });
            }
            outcome.saved.push(listen.index);
        }
        if !outcome.saved.is_empty() {
            if let Err(failure) = aede_core::achievements::refresh(
                &catalog,
                &mut data,
                &principal.owner,
                false,
                aede_core::clock::now_seconds(),
            ) {
                eprintln!("API achievement projection unavailable: {failure}");
            }
            auth::recheck(&self.state, &principal)?;
            user::save(&data, &user::user_path(&self.state.data_dir)).map_err(|failure| {
                eprintln!("API playback history write failed: {failure}");
                history_error(StreamFailure::HISTORY_WRITE.message)
            })?;
        }
        Ok(outcome)
    }
}

fn history_failure(failure: &ApiError) -> StreamFailure {
    if matches!(failure.code, "unauthorized" | "forbidden") {
        return StreamFailure::AUTHENTICATION_EXPIRED;
    }
    for reason in [
        StreamFailure::HISTORY_BUSY,
        StreamFailure::HISTORY_READ,
        StreamFailure::HISTORY_WRITE,
    ] {
        if failure.message == reason.message {
            return reason;
        }
    }
    StreamFailure::HISTORY_FAILED
}

async fn record_listen(
    record: ListenRecord,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> (
    Result<HistoryOutcome, StreamFailure>,
    Option<tokio::sync::OwnedSemaphorePermit>,
) {
    let mut task = tokio::task::spawn_blocking(move || record.persist());
    tokio::select! {
        outcome = &mut task => match outcome {
            Ok(Ok(outcome)) => (Ok(outcome), Some(permit)),
            Ok(Err(failure)) => {
                eprintln!("API playback history update failed: {}", failure.message);
                (Err(history_failure(&failure)), Some(permit))
            }
            Err(_) => (Err(StreamFailure::HISTORY_FAILED), Some(permit)),
        },
        _ = tokio::time::sleep(HISTORY_WRITE_TIMEOUT) => {
            tokio::spawn(async move {
                let _permit = permit;
                match task.await {
                    Ok(Err(failure)) => eprintln!("API playback deferred history update failed: {}", failure.code),
                    Err(_) => eprintln!("API playback deferred history task stopped"),
                    Ok(Ok(outcome)) if outcome.failed => eprintln!("API playback deferred history rejected changed sources"),
                    Ok(Ok(_)) => {}
                }
            });
            (Err(StreamFailure::HISTORY_TIMEOUT), None)
        }
    }
}

async fn worker_finished(worker: &mut tokio::task::JoinHandle<()>) -> bool {
    tokio::select! {
        _ = worker => true,
        _ = tokio::time::sleep(WORKER_DRAIN_TIMEOUT) => false,
    }
}

fn retain_worker(
    permit: tokio::sync::OwnedSemaphorePermit,
    worker: tokio::task::JoinHandle<()>,
    record: Option<ListenRecord>,
) {
    tokio::spawn(async move {
        let _permit = permit;
        let _ = worker.await;
        if let Some(record) = record {
            match tokio::task::spawn_blocking(move || record.persist()).await {
                Ok(Err(failure)) => {
                    eprintln!(
                        "API playback deferred history update failed: {}",
                        failure.code
                    );
                }
                Err(_) => eprintln!("API playback deferred history task stopped"),
                Ok(Ok(outcome)) if outcome.failed => {
                    eprintln!("API playback deferred history rejected changed sources")
                }
                Ok(Ok(_)) => {}
            }
        }
    });
}

async fn playback_stream(
    mut socket: WebSocket,
    state: ApiState,
    captured: auth::Principal,
    permit: tokio::sync::OwnedSemaphorePermit,
    mut shutdown: crate::shutdown::Receiver,
) {
    let start = match receive_start(&mut socket, &state, &captured, &mut shutdown).await {
        Ok(start) => start,
        Err(Some(failure)) => {
            send_failure(&mut socket, failure, &mut shutdown).await;
            return;
        }
        Err(None) => return,
    };
    if let Err(failure) = authorized(&state, &captured, false, &mut shutdown).await {
        send_failure(&mut socket, failure, &mut shutdown).await;
        return;
    }
    if start.interactive {
        interactive::run(socket, state, captured, permit, shutdown, start).await;
        return;
    }
    let (sources, catalog) =
        match album_profiles::sources(&state, &start.references, &captured, &start).await {
            Ok(sources) => sources,
            Err(failure) => {
                send_failure(&mut socket, failure, &mut shutdown).await;
                return;
            }
        };
    let mut settings = settings(catalog, state.data_dir.clone(), &start);
    album_profiles::configure(&mut settings, &sources);
    let cancelled = std::sync::Arc::new(AtomicBool::new(false));
    let (mut receiver, mut worker) = album_normalization::spawn(
        &state,
        &captured,
        sources.clone(),
        settings,
        cancelled.clone(),
        start.prepare_album_normalization,
        start.measure_album_normalization,
    );
    let mut timeline = ListeningTimeline::default();
    let end = drive(
        &mut socket,
        &state,
        &captured,
        &mut receiver,
        &mut shutdown,
        &sources,
        DriveMode {
            album_preparation: start.prepare_album_normalization,
            queue: start.queue,
            interactive: None,
            #[cfg(test)]
            check_authorization_on_tick: true,
        },
        &mut timeline,
    )
    .await;
    cancelled.store(true, AtomicOrdering::Release);
    // Closing the bounded receiver wakes a worker blocked on output. A
    // spawned blocking task cannot be forcibly cancelled, so its permit stays
    // reserved until it actually exits.
    drop(receiver);
    let mut listens = if end.sample_rate.is_some() {
        timeline.coverage(end.acknowledged_frames, &sources)
    } else {
        Vec::new()
    };
    let original_dsd = start.dsd_output == DsdOutput::Dop;
    if (!start.queue || original_dsd) && !end.completed {
        // The original singleton contract completes only after the socket's
        // EOF handshake. Original DSD also requires that final handshake:
        // a full Stop count proves coverage even if native drain/restoration failed.
        for listen in &mut listens {
            listen.completed = false;
            if original_dsd {
                listen.end_us = None;
            }
        }
    }
    let record = (!listens.is_empty()).then(|| ListenRecord {
        state: state.clone(),
        captured: captured.clone(),
        listens: listens.clone(),
    });
    let needs_record = record.is_some();
    let worker_done = worker_finished(&mut worker).await;
    let (recorded, permit) = if worker_done {
        match record {
            Some(record) => record_listen(record, permit).await,
            None => (Ok(HistoryOutcome::default()), Some(permit)),
        }
    } else {
        retain_worker(permit, worker, record);
        (
            if needs_record {
                Err(StreamFailure::HISTORY_FAILED)
            } else {
                Ok(HistoryOutcome::default())
            },
            None,
        )
    };
    if end.completed {
        match recorded {
            Ok(outcome) => {
                for listen in listens
                    .iter()
                    .filter(|listen| listen.ms_played > 0 && outcome.saved.contains(&listen.index))
                {
                    if send_json(
                        &mut socket,
                        RecordedFrame {
                            kind: "recorded",
                            ms_played: listen.ms_played,
                            completed: listen.completed,
                            index: start.queue.then_some(listen.index),
                            track: start.queue.then(|| listen.source.reference.to_token()),
                        },
                    )
                    .await
                    .is_err()
                    {
                        return;
                    }
                }
                if outcome.failed {
                    send_failure(&mut socket, StreamFailure::HISTORY_SOURCE, &mut shutdown).await;
                } else {
                    send_close(&mut socket).await;
                }
            }
            Err(failure) => send_failure(&mut socket, failure, &mut shutdown).await,
        }
    } else if end.notify {
        send_failure(
            &mut socket,
            end.failure.unwrap_or(StreamFailure::STREAM_FAILED),
            &mut shutdown,
        )
        .await;
    }
    // Keep the connection's playback permit until its final protocol message
    // has been attempted. A timed-out worker/history reaper owns it instead.
    drop(permit);
}

#[path = "playback_interactive.rs"]
mod interactive;

#[cfg(test)]
#[path = "playback_api_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "playback_history_tests.rs"]
mod history_tests;

#[cfg(test)]
#[path = "playback_queue_tests.rs"]
mod queue_tests;

#[cfg(test)]
#[path = "playback_md5_tests.rs"]
mod md5_tests;

#[cfg(test)]
#[path = "playback_close_tests.rs"]
mod close_tests;

#[cfg(test)]
#[path = "playback_dsd_tests.rs"]
mod dsd_tests;

#[cfg(test)]
#[path = "playback_normalization_tests.rs"]
mod normalization_tests;
