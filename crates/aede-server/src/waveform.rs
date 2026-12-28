//! Authenticated, source-guarded complete-track waveform cache.
use super::auth::confirm_access;
use super::playback_api::{TrackSource, source_from_catalog, validate_source};
use super::*;
use aede_core::playback::waveform;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::Read;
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
    inspect(state, identity, &reference, move |state, source| {
        let mut hash = DefaultHasher::new();
        (
            source.reference.to_token(),
            &source.path,
            source.file.size,
            source.file.mtime,
            source.mtime_subseconds,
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
        let path = cache_dir.join(format!(
            "v1-{}-{}-{:016x}.json",
            aede_core::PCM_DECODER_PROVENANCE,
            aede_core::PCM_ADMISSION_REVISION,
            version
        ));
        if let Ok(metadata) = fs::symlink_metadata(&path)
            && metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.len() <= 65536
            && let Ok(bytes) = cached_bytes(&path)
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
        revalidate(source)?;
        let view = View {
            reference: query.reference,
            duration_ms: decoded.duration_ms,
            sample_rate: decoded.sample_rate,
            bucket_frames: decoded.bucket_frames,
            peaks: decoded.peaks,
        };
        let bytes =
            serde_json::to_vec(&view).map_err(|_| failure("waveform serialization failed"))?;
        if let Err(error) = fs::create_dir_all(&cache_dir)
            .and_then(|()| aede_core::store::write_new_atomic(&path, &bytes))
        {
            eprintln!("could not cache the decoded waveform: {error}");
        }
        Ok(Json(view))
    })
    .await
}

/// Both visualizations require the same catalogue identity, inspection budget
/// and final session check. Never expose a filesystem path as a query parameter.
pub(super) async fn inspect<T: Send + 'static>(
    state: ApiState,
    identity: auth::SocketIdentity,
    reference: &str,
    render: impl FnOnce(&ApiState, &TrackSource) -> Result<T, ApiError> + Send + 'static,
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
        validate_source(&source)
            .map_err(|_| failure("source changed or unavailable; rescan first"))?;
        let result = render(&state, &source)?;
        revalidate(&source)?;
        confirm_access(&state, &identity)?;
        Ok(result)
    })
    .await
    .map_err(|_| failure("waveform worker failed"))?
}
fn revalidate(source: &TrackSource) -> Result<(), ApiError> {
    if let Some(member) = &source.image_member {
        member
            .validate_timed_source(&source.path)
            .map_err(|message| {
                eprintln!("waveform source validation failed: {message}");
                failure("track source changed or unavailable; rescan first")
            })?;
    }
    validate_source(source).map_err(|_| failure("source changed or unavailable; rescan first"))
}
fn cached_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(std::io::Error::other("waveform cache too large"));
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
