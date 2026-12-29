//! Authenticated, source-guarded complete-track waveform cache.
use super::auth::confirm_access;
use super::playback_api::{TrackSource, source_from_catalog, validated_source_metadata};
use super::*;
use aede_core::playback::waveform;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{self, Read};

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
/// Waveforms decorate the timeline; browsing and sessions share their workers.
/// One decode at a time always leaves the other inspection worker to them.
pub(super) struct Admission {
    slot: Semaphore,
    budget: Duration,
    /// Source versions that did not fit the budget. Clients ask again after
    /// every reconnection, and repeating the attempt would keep the CPU busy.
    refused: std::sync::Mutex<std::collections::HashSet<u64>>,
}
impl Default for Admission {
    fn default() -> Self {
        Self {
            slot: Semaphore::new(1),
            budget: Duration::from_secs(60),
            refused: Default::default(),
        }
    }
}
impl Admission {
    const REMEMBERED: usize = 4_096;
    fn refused(&self) -> std::sync::MutexGuard<'_, std::collections::HashSet<u64>> {
        self.refused.lock().unwrap_or_else(|held| held.into_inner())
    }
    fn refuse(&self, source: u64) {
        let mut refused = self.refused();
        if refused.len() >= Self::REMEMBERED {
            refused.clear();
        }
        refused.insert(source);
    }
}
fn busy() -> ApiError {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "waveform_busy",
        "waveform workers busy",
    )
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
        let version = hash.finish();
        let cache_dir = state.data_dir.join("waveforms");
        let path = revision.cacheable.then(|| {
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
        const UNDECODED: &str = "audio could not be decoded within waveform budget";
        if state.waveforms.refused().contains(&version) {
            return Err(failure(UNDECODED));
        }
        // Keep the slot until the decode ends, even if its caller gave up waiting.
        let _slot = state.waveforms.slot.try_acquire().map_err(|_| busy())?;
        let decoded = waveform::decode_catalogue(
            &source.path,
            state.waveforms.budget,
            source.sacd,
            source.image_member.as_ref(),
            source.file.properties.duration_ms,
        )
        .map_err(|message| {
            eprintln!("waveform decode failed: {message}");
            if message == waveform::OVER_BUDGET {
                state.waveforms.refuse(version);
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

/// Both visualizations require the same catalogue identity, inspection budget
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
    let permit = state
        .inspection_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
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
                    eprintln!("waveform source validation failed: {message}");
                    failure("track source changed or unavailable; rescan first")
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
