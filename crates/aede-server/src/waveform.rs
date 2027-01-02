//! Authenticated, source-guarded complete-track waveform cache.
use super::auth::confirm_access;
use super::playback_api::{TrackSource, source_from_catalog, validated_source_metadata};
use super::*;
use aede_core::playback::waveform;
use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{self, Read};
use std::time::Instant;

#[cfg(windows)]
#[path = "waveform_windows.rs"]
mod windows_revision;

#[derive(PartialEq, Eq)]
pub(super) struct SourceRevision {
    evidence: String,
    cacheable: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters {
    #[serde(rename = "ref")]
    reference: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct View {
    reference: String,
    duration_ms: u64,
    sample_rate: u32,
    bucket_frames: u64,
    peaks: Vec<f32>,
}

#[derive(Default)]
pub(super) struct RetryDelays(std::sync::Mutex<BTreeMap<u64, Instant>>);

impl RetryDelays {
    const DELAY: Duration = Duration::from_secs(60);
    const LIMIT: usize = 4_096;

    fn pending(&self, source: u64, now: Instant) -> bool {
        let mut delays = self.0.lock().unwrap_or_else(|held| held.into_inner());
        delays.retain(|_, expiry| *expiry > now);
        delays.contains_key(&source)
    }

    fn delay(&self, source: u64, now: Instant) {
        let mut delays = self.0.lock().unwrap_or_else(|held| held.into_inner());
        if delays.len() < Self::LIMIT {
            delays.insert(source, now + Self::DELAY);
        }
    }
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/v1/waveform", get(read))
}
fn failure(message: &str) -> ApiError {
    error(StatusCode::CONFLICT, "waveform_unavailable", message)
}
async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<View>, ApiError> {
    let Query(query) = input.map_err(|failure| invalid_query(failure.body_text()))?;
    let identity = auth::SocketIdentity {
        session: request.extensions().get::<auth::Principal>().cloned(),
        administrative: request
            .extensions()
            .get::<auth::AdministrativeAccess>()
            .is_some(),
    };
    let reference = query.reference.clone();
    let render = move |state: &ApiState, source: &TrackSource, revision: &SourceRevision| {
        const UNDECODED: &str = "audio could not be decoded within waveform budget";
        let cache_dir = state.data_dir.join("waveforms");
        let version = revision.cacheable.then(|| version(source, revision));
        let path = version.map(|version| {
            cache_dir.join(format!(
                "v1-{}-{}-{:016x}.json",
                aede_core::PCM_DECODER_PROVENANCE,
                aede_core::PCM_ADMISSION_REVISION,
                version
            ))
        });
        if let Some(path) = &path
            && check_cache_directory(&cache_dir).is_ok()
            && let Ok(metadata) = fs::symlink_metadata(path)
            && metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.len() <= 65536
            && let Ok(bytes) = cached_bytes(path)
            && let Ok(view) = serde_json::from_slice::<View>(&bytes)
            && view.reference == query.reference
            && valid(&view)
        {
            return Ok(Json(view));
        }
        if let Some(version) = version
            && state.waveform_retry_delays.pending(version, Instant::now())
        {
            return Err(failure(UNDECODED));
        }
        let decoded = waveform::decode_with_estimate(
            &source.path,
            Duration::from_secs(60),
            source.sacd,
            source.image_member.as_ref(),
            source.file.properties.duration_ms,
        )
        .map_err(|message| {
            eprintln!("waveform decode failed: {message}");
            if matches!(message, waveform::DecodeError::BudgetExceeded)
                && let Some(version) = version
            {
                state.waveform_retry_delays.delay(version, Instant::now());
            }
            failure(UNDECODED)
        })?;
        // The decoder already checked CUE bounds when opening the member.
        // Cache only under those bounds and the same audio-file revision.
        ensure_current(source, revision)?;
        let view = View {
            reference: query.reference,
            duration_ms: decoded.duration_ms,
            sample_rate: decoded.sample_rate,
            bucket_frames: decoded.bucket_frames,
            peaks: decoded.peaks,
        };
        if let Some(path) = path {
            let bytes =
                serde_json::to_vec(&view).map_err(|_| failure("waveform serialization failed"))?;
            if let Err(error) = prepare_cache_directory(&cache_dir)
                .and_then(|()| aede_core::store::write_new_atomic(&path, &bytes))
            {
                eprintln!("could not cache the decoded waveform: {error}");
            }
        }
        Ok(Json(view))
    };
    inspect(state, identity, &reference, render).await
}

fn version(source: &TrackSource, revision: &SourceRevision) -> u64 {
    let mut hash = DefaultHasher::new();
    (
        source.reference.to_token(),
        &source.path,
        source.file.size,
        source.file.mtime,
        source.mtime_subseconds,
        revision.evidence.as_str(),
        source.sacd,
    )
        .hash(&mut hash);
    if let Some(frames) = source
        .image_member
        .as_ref()
        .and_then(aede_core::data_image::Entry::cue_frames)
    {
        frames.hash(&mut hash);
    }
    hash.finish()
}

/// Both visualizations require the same catalogue identity, dedicated decoder
/// and final session check. Never expose a filesystem path as a query parameter.
pub(super) async fn inspect<T: Send + 'static>(
    state: ApiState,
    identity: auth::SocketIdentity,
    reference: &str,
    render: impl FnOnce(&ApiState, &TrackSource, &SourceRevision) -> Result<T, ApiError>
    + Send
    + 'static,
) -> Result<T, ApiError> {
    let requested = EntityRef::parse_token(reference)
        .filter(|value| value.kind == EntityKind::Track && !value.key.is_empty())
        .ok_or_else(|| invalid_query("ref must name a track"))?;
    let permit = admission::queued(&state.reserved.decode)
        .await
        .ok_or_else(|| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "waveform_busy",
                "waveform workers busy",
            )
        })?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let source = runtime::track_source(&state, &requested, |catalog| {
            source_from_catalog(catalog, &requested)
                .map_err(|_| failure("current track source unavailable; rescan first"))
        })?;
        let revision = source_revision(&source)?;
        let result = render(&state, &source, &revision);
        // A stale sheet can cause the decoder itself to fail. Check the
        // selection before returning that generic decoder error to the client.
        if let Some(member) = &source.image_member {
            member
                .validate_timed_source(&source.path)
                .map_err(|message| {
                    eprintln!("waveform timed source validation failed: {message}");
                    failure(if member.is_cue() {
                        "CUE source changed or unavailable; rescan first"
                    } else {
                        "track source changed or unavailable; rescan first"
                    })
                })?;
        }
        ensure_current(&source, &revision)?;
        confirm_access(&state, &identity)?;
        result
    })
    .await
    .map_err(|_| failure("waveform worker failed"))?
}
fn source_revision(source: &TrackSource) -> Result<SourceRevision, ApiError> {
    let metadata = validated_source_metadata(source)
        .map_err(|_| failure("source changed or unavailable; rescan first"))?;
    let evidence = aede_audio::loudness::file_revision(&metadata);
    if source
        .image_member
        .as_ref()
        .is_some_and(|member| member.is_timed() && !member.is_cue())
    {
        // A playlist stamp only identifies the playlist, not its audio clips.
        return Ok(SourceRevision {
            evidence,
            cacheable: false,
        });
    }
    #[cfg(windows)]
    let revision = match windows_revision::change_time(&source.path, &metadata) {
        Some(change_time) => SourceRevision {
            evidence: format!("windows-v1:{change_time}:{evidence}"),
            cacheable: true,
        },
        // Creation time alone cannot identify in-place edits. Keep serving the
        // visualization, but bypass the cache on volumes without change time.
        None => SourceRevision {
            evidence,
            cacheable: false,
        },
    };
    #[cfg(not(windows))]
    let revision = SourceRevision {
        evidence,
        cacheable: true,
    };
    Ok(revision)
}
fn ensure_current(source: &TrackSource, revision: &SourceRevision) -> Result<(), ApiError> {
    if source_revision(source)? != *revision {
        return Err(failure("source changed or unavailable; rescan first"));
    }
    Ok(())
}
fn check_cache_directory(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(io::Error::other(
            "waveform cache requires a directory without a symbolic link",
        ));
    }
    Ok(())
}
fn prepare_cache_directory(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    check_cache_directory(path)
}
fn cached_bytes(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(io::Error::other("waveform cache too large"));
    }
    Ok(bytes)
}
fn valid(view: &View) -> bool {
    if view.duration_ms > 86_400_000
        || view.sample_rate == 0
        || view.bucket_frames == 0
        || view.peaks.is_empty()
        || view.peaks.len() > 2048
        || !view
            .peaks
            .iter()
            .all(|peak| peak.is_finite() && (0.0..=1.0).contains(peak))
    {
        return false;
    }
    let rate = u128::from(view.sample_rate);
    let duration = u128::from(view.duration_ms);
    let width = u128::from(view.bucket_frames);
    let count = view.peaks.len() as u128;
    // The final bucket may be partial, and duration is rounded down to milliseconds.
    // Both intervals must describe the same positive frame count within 24 hours.
    let bucket_min = (count - 1) * width + 1;
    let bucket_max = count * width;
    let duration_min = (duration * rate).div_ceil(1000);
    let duration_max = ((duration + 1) * rate).div_ceil(1000) - 1;
    bucket_min.max(duration_min) <= bucket_max.min(duration_max).min(rate * 86_400)
}
#[cfg(test)]
#[path = "waveform_tests.rs"]
mod tests;
