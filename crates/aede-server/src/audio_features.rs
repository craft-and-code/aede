//! Server-owned cooperative extraction and shared acoustic facts; personal models remain request-local.
use super::*;
use aede_core::audio_features::{InputIdentity, Record};
use aede_core::user::EntityRef;
use axum::routing::post;
use std::collections::BTreeMap;
use std::sync::Mutex as StdMutex;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
mod projection;
mod worker;
pub(super) use projection::{Window, metadata_revision, projection};
pub(super) const MAX_FILES: usize = 16384;
#[derive(Default)]
pub(super) struct Facts {
    pub(super) rows: BTreeMap<String, Record>,
    pub(super) epoch: Option<u64>,
    pub(super) cache_errors: usize,
    pub(super) revision: u64,
}
#[derive(Default)]
pub(crate) struct FeatureState {
    facts: StdMutex<Facts>,
    worker: StdMutex<()>,
    warming: AtomicBool,
    stopping: AtomicBool,
    leases: StdMutex<BTreeMap<(String, String), Instant>>,
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Parameters {
    force: bool,
}
pub(super) async fn start(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Response, ApiError> {
    jobs::check_request(&state, &request)?;
    let principal = request.extensions().get::<auth::Principal>().cloned();
    let input: Parameters = jobs::decode(&jobs::body(request, 256).await?)?;
    let total = state
        .catalog
        .read()
        .await
        .as_ref()
        .ok_or_else(unavailable)?
        .files
        .len();
    if total > MAX_FILES {
        return Err(invalid_query(
            "acoustic profile supports at most 16384 catalogued files",
        ));
    }
    if let Some(principal) = principal {
        auth::recheck(&state, &principal)?;
    }
    jobs::enqueue_background(state, move |state, cancel, id| {
        worker::run(state, cancel, id, input.force)
    })
}
pub(super) fn identity(source: &playback_api::TrackSource) -> InputIdentity {
    InputIdentity {
        path: source.file.path.clone(),
        size: source.file.size,
        modified: source.file.mtime,
        nanos: source.mtime_subseconds,
    }
}

/// One bounded cached read; inspecting a track never queues extraction or decodes audio.
pub(super) fn track_record(
    state: &ApiState,
    catalog: &Catalog,
    id: Id,
) -> Option<aede_moods::Features> {
    let file = catalog
        .track(id)
        .and_then(|track| catalog.file(track.file_id))?;
    if file.sacd.is_some() || file.data_image.is_some() {
        return None;
    }
    let &nanos = catalog.file_mtime_subseconds.get(&file.path)?;
    let input = InputIdentity {
        path: file.path.clone(),
        size: file.size,
        modified: file.mtime,
        nanos,
    };
    match aede_core::audio_features::load(&state.data_dir, &input) {
        Ok(record) => record
            .filter(|_| original_matches(&input))
            .map(|record| record.features),
        Err(message) => {
            eprintln!("acoustic track cache read: {message}");
            None
        }
    }
}
type SelectedSource = Result<playback_api::TrackSource, String>;

fn sources(state: &ApiState) -> Result<(u64, Vec<SelectedSource>), String> {
    let guard = state.catalog.blocking_read();
    let catalog = guard.as_ref().ok_or("catalog unavailable")?;
    if catalog.files.len() > MAX_FILES {
        return Err("acoustic catalogue budget exceeded".into());
    }
    Ok((
        signature(catalog),
        catalog
            .files
            .iter()
            .map(|file| {
                let mtime_subseconds = catalog
                    .file_mtime_subseconds
                    .get(&file.path)
                    .copied()
                    .ok_or_else(|| {
                        format!(
                            "{}: source timestamp precision unavailable; rescan the library",
                            Path::new(&file.path)
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .chars()
                                .take(128)
                                .collect::<String>()
                        )
                    })?;
                Ok(playback_api::TrackSource {
                    album: None,
                    album_dsp: None,
                    image_member: None,
                    sacd: None,
                    reference: EntityRef::new(EntityKind::Track, file.path.clone()),
                    path: PathBuf::from(&file.path),
                    file: file.clone(),
                    mtime_subseconds,
                })
            })
            .collect(),
    ))
}
pub(super) fn warm(state: &ApiState) {
    // The feature state is installation-wide. Warming a restricted projection
    // must not replace other accounts' current descriptors or paging revision.
    let shared_catalog = state
        .parental_scope
        .as_ref()
        .map_or(&state.catalog, |scope| &scope.shared_catalog)
        .clone();
    let epoch = shared_catalog.try_read().ok().and_then(|c| {
        c.as_ref()
            .filter(|catalog| catalog.files.len() <= MAX_FILES)
            .map(signature)
    });
    // The catalogue stamp alone cannot detect replacement or removal of an
    // original between scans. Revalidate even when the catalogue is unchanged.
    if epoch.is_none() || state.audio_features.warming.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut state = state.clone();
    state.catalog = shared_catalog;
    tokio::task::spawn_blocking(move || {
        let result: Result<(), String> = (|| {
            let (epoch, sources) = sources(&state)?;
            let mut shutdown = state.shutdown.subscribe();
            let cancel = AtomicBool::new(false);
            let mut control =
                worker::Control::new(&state, &cancel, &mut shutdown, None, Default::default());
            let _worker = worker::lock(&state, || control.checkpoint())?;
            let retained = state
                .audio_features
                .facts
                .lock()
                .map_err(|_| "feature state unavailable")?
                .rows
                .clone();
            let mut rows = BTreeMap::new();
            let mut errors = 0;
            for source in sources {
                control.checkpoint()?;
                // Unknown scan precision is missing evidence, not a zero stamp
                // with which to address a previously measured cache record.
                let Ok(source) = source else { continue };
                if playback_api::validate_source(&source).is_err() {
                    continue;
                }
                let input = identity(&source);
                let cached = match retained.get(&input.path) {
                    Some(record) if record.input == input => Ok(Some(record.clone())),
                    _ => aede_core::audio_features::load(&state.data_dir, &input),
                };
                match cached {
                    Ok(Some(record)) => {
                        rows.insert(record.input.path.clone(), record);
                    }
                    Ok(None) => {}
                    Err(_) => errors += 1,
                }
            }
            rows.retain(|_, record| original_matches(&record.input));
            let catalog = state.catalog.blocking_read();
            if catalog
                .as_ref()
                .is_none_or(|catalog| signature(catalog) != epoch)
            {
                return Err("catalog changed while warming features".to_string());
            }
            let mut facts = state
                .audio_features
                .facts
                .lock()
                .map_err(|_| "feature state unavailable")?;
            if facts.rows != rows {
                facts.revision = facts.revision.saturating_add(1);
            }
            facts.rows = rows;
            facts.epoch = Some(epoch);
            facts.cache_errors = errors;
            Ok(())
        })();
        if let Err(message) = result {
            eprintln!("acoustic cache warming: {message}");
        }
        state.audio_features.warming.store(false, Ordering::Release);
    });
}
pub(super) fn facts(state: &ApiState) -> Result<std::sync::MutexGuard<'_, Facts>, ApiError> {
    let mut facts = state.audio_features.facts.lock().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "features_unavailable",
            "acoustic state unavailable",
        )
    })?;
    // Validate once per projection, before its revision is calculated. Recipes
    // can then share this bounded snapshot without a filesystem read per row.
    let before = facts.rows.len();
    facts
        .rows
        .retain(|_, record| original_matches(&record.input));
    if facts.rows.len() != before {
        facts.revision = facts.revision.saturating_add(1);
    }
    Ok(facts)
}

fn original_matches(input: &InputIdentity) -> bool {
    let path = Path::new(&input.path);
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return false;
    }
    std::fs::symlink_metadata(path).is_ok_and(|metadata| {
        !metadata.file_type().is_symlink()
            && aede_core::user::PlaybackSource {
                size: input.size,
                mtime: input.modified,
                mtime_ns: Some(input.nanos),
            }
            .matches_metadata(&metadata)
    })
}
pub(super) fn current<'a>(
    facts: &'a Facts,
    catalog: &Catalog,
    file_id: Id,
) -> Option<&'a aede_moods::Features> {
    let file = catalog.file(file_id)?;
    if file.sacd.is_some() || file.data_image.is_some() {
        return None;
    }
    let record = facts.rows.get(&file.path)?;
    (record.input.size == file.size
        && record.input.modified == file.mtime
        && catalog.file_mtime_subseconds.get(&file.path) == Some(&record.input.nanos))
    .then_some(&record.features)
}
pub(super) fn coverage(state: &ApiState, catalog: &Catalog, facts: &Facts) -> serde_json::Value {
    let ready = catalog
        .files
        .iter()
        .filter(|f| current(facts, catalog, f.id).is_some())
        .count();
    // A recheck of an existing snapshot should not make a client poll for a new one.
    let warming = state.audio_features.warming.load(Ordering::Acquire)
        && state
            .parental_scope
            .as_ref()
            .map_or_else(
                || Some(signature(catalog)),
                |scope| {
                    scope
                        .shared_catalog
                        .try_read()
                        .ok()
                        .and_then(|c| c.as_ref().map(signature))
                },
            )
            .is_none_or(|epoch| facts.epoch != Some(epoch));
    serde_json::json!({"profile":aede_moods::PROFILE,"ready":ready,"missing":catalog.files.len()-ready,"cache_errors":facts.cache_errors,"warming":warming})
}
#[cfg(test)]
#[path = "ae016_tests.rs"]
mod ae016_tests;
#[cfg(test)]
#[path = "audio_features_tests.rs"]
mod tests;

impl FeatureState {
    pub(super) fn stop(&self) {
        self.stopping.store(true, Ordering::Release);
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Priority {
    client: String,
    active: bool,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/background-priority", post(priority))
}
async fn priority(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    personal::no_query(&request)?;
    let principal = auth::request_principal(&request)?;
    let data: Priority = jobs::decode(&jobs::body(request, 256).await?)?;
    if data.client.len() != 36
        || !data.client.bytes().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
    {
        return Err(invalid_query("client must be a UUID"));
    }
    auth::recheck(&state, &principal)?;
    let mut leases = state
        .audio_features
        .leases
        .lock()
        .map_err(|_| unavailable())?;
    leases.retain(|_, time| time.elapsed() < Duration::from_secs(6));
    let key = (principal.owner.clone(), data.client);
    if data.active {
        if !leases.contains_key(&key)
            && (leases.len() >= 64
                || leases
                    .keys()
                    .filter(|(owner, _)| owner == &principal.owner)
                    .count()
                    >= 8)
        {
            return Err(error(
                StatusCode::TOO_MANY_REQUESTS,
                "priority_limit",
                "foreground lease capacity reached",
            ));
        }
        leases.insert(key, Instant::now());
    } else {
        leases.remove(&key);
    }
    Ok(Json(
        serde_json::json!({"active":data.active,"expires_in_ms":6000}),
    ))
}

fn signature(catalog: &Catalog) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    catalog.scanned_at.hash(&mut hash);
    for file in &catalog.files {
        (
            file.path.as_str(),
            file.size,
            file.mtime,
            catalog.file_mtime_subseconds.get(&file.path),
        )
            .hash(&mut hash);
    }
    hash.finish()
}
