//! Personal reads and writes bound to the authenticated account's owner.
//!
//! Transitional administrative routes retain the explicit local-owner scope.
//! The account routes share these operations and never accept an owner field.

use std::collections::{BTreeMap, BTreeSet};

use aede_core::clock;
use aede_core::user::{self, Annotation, EntityRef, LOCAL_USER, Play, UserData};
use axum::extract::{Query, Request, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use super::*;
#[path = "personal_achievements.rs"]
mod achievements;
#[path = "personal_backup.rs"]
mod backup;
#[path = "personal_collection_duration.rs"]
mod collection_duration;
#[path = "personal_collection_members.rs"]
mod collection_members;
#[path = "personal_collections.rs"]
mod collection_updates;
#[path = "personal_external_listening.rs"]
mod external_listening;
#[path = "personal_global_search.rs"]
mod global_search;
#[path = "personal_home_statistics.rs"]
mod home_statistics;
#[path = "personal_listen_later.rs"]
mod listen_later;
#[path = "personal_listening.rs"]
mod listening;
#[path = "personal_m3u.rs"]
mod m3u;
#[path = "personal_missing.rs"]
mod missing;
#[path = "personal_moods.rs"]
pub(crate) mod moods;
#[path = "personal_physical.rs"]
pub(crate) mod physical;
#[path = "personal_preferences.rs"]
mod preferences;
#[path = "personal_preferred_editions.rs"]
mod preferred_editions;
#[path = "personal_query_editor.rs"]
mod query_editor;
#[path = "personal_radio_note.rs"]
mod radio_note;
#[path = "personal_reattachments.rs"]
mod reattachments;
#[path = "personal_relation_annotations.rs"]
mod relation_annotations;
#[path = "personal_search.rs"]
mod search;

#[path = "personal_album_selection.rs"]
mod album_selection;
#[path = "personal_artist_discovery.rs"]
mod artist_discovery;
#[path = "personal_folders.rs"]
mod folders;
#[path = "personal_track_discovery.rs"]
mod track_discovery;

const MAX_BODY: usize = 16 * 1024;
const MAX_TAGS: usize = 100;
const MAX_TAG_BYTES: usize = 256;
const MAX_HISTORY_MS: u64 = 24 * 60 * 60 * 1000;

pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route(
            "/api/admin/v1/annotation",
            get(annotation).put(update_annotation),
        )
        .route(
            "/api/admin/v1/history",
            get(history).post(record_history).delete(reset_history),
        )
        .route(
            "/api/admin/v1/collection",
            get(collection)
                .put(save_collection)
                .patch(collection_updates::rename)
                .delete(delete_collection),
        )
        .route("/api/admin/v1/collections", get(collections))
}

pub(super) fn account_routes() -> Router<ApiState> {
    Router::new()
        .route(
            "/api/me/v1/annotation",
            get(annotation).put(update_annotation),
        )
        .route(
            "/api/me/v1/history",
            get(history).post(record_history).delete(reset_history),
        )
        .route(
            "/api/me/v1/collection",
            get(collection)
                .put(save_collection)
                .patch(collection_updates::rename)
                .delete(delete_collection),
        )
        .route("/api/me/v1/collections", get(collections))
        .route("/api/me/v1/collection/albums", get(collection_albums))
        .route(
            "/api/me/v1/collection/members",
            get(collection_members::read),
        )
        .route("/api/me/v1/annotations", get(annotations))
        .route(
            "/api/me/v1/presentation/playback",
            get(album_selection::read),
        )
        .merge(search::routes())
        .merge(global_search::routes())
        .merge(relation_annotations::routes())
        .merge(reattachments::routes())
        .route(
            "/api/me/v1/search/editor",
            axum::routing::post(query_editor::edit),
        )
        .merge(achievements::routes())
        .merge(listening::routes())
        .merge(home_statistics::routes())
        .merge(listen_later::routes())
        .merge(external_listening::routes())
        .merge(preferences::routes())
        .merge(backup::routes())
        .merge(physical::routes())
        .merge(radio_note::routes())
        .merge(preferred_editions::routes())
        .route(
            "/api/me/v1/presentation/artist-discovery",
            get(artist_discovery::read),
        )
        .route(
            "/api/me/v1/presentation/track-discovery",
            get(track_discovery::read),
        )
        .merge(moods::routes())
        .merge(m3u::routes())
        .merge(folders::routes())
        .merge(missing::routes())
}

#[derive(Clone)]
struct PersonalOwner {
    id: String,
    principal: Option<auth::Principal>,
}

fn spawn_personal<T: Send + 'static>(
    slots: Arc<Semaphore>,
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<impl Future<Output = Result<Result<T, ApiError>, tokio::task::JoinError>>, ApiError> {
    // Keep the wait attached to this request. A cancelled queued write must
    // never start later in an independent task.
    if slots.is_closed() {
        return Err(personal_busy());
    }
    Ok(async move {
        let permit = match read_personal_slot(&slots).await {
            Ok(permit) => permit,
            Err(failure) => return Ok(Err(failure)),
        };
        spawn_personal_admitted(permit, work).await
    })
}

/// Short read bursts can wait asynchronously for the same bounded worker pool.
async fn read_personal_slot(
    slots: &Arc<Semaphore>,
) -> Result<tokio::sync::OwnedSemaphorePermit, ApiError> {
    admission::queued(slots).await.ok_or_else(personal_busy)
}

fn personal_busy() -> ApiError {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "personal_busy",
        "personal data workers are busy; retry shortly",
    )
}

fn spawn_personal_admitted<T: Send + 'static>(
    permit: tokio::sync::OwnedSemaphorePermit,
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> tokio::task::JoinHandle<Result<T, ApiError>> {
    tokio::task::spawn_blocking(move || {
        // Keep the slot until the blocking work finishes even if HTTP disconnects.
        let _permit = permit;
        work()
    })
}

impl PersonalOwner {
    fn from_request(state: &ApiState, request: &Request) -> Result<Self, ApiError> {
        if request.uri().path().starts_with("/api/admin/v1/") {
            require_admin(state, request)?;
            let principal = request.extensions().get::<auth::Principal>().cloned();
            if principal
                .as_ref()
                .is_some_and(|principal| principal.owner != LOCAL_USER)
            {
                return Err(error(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "use /api/me/v1 for this account's personal data",
                ));
            }
            Ok(Self {
                id: LOCAL_USER.into(),
                principal,
            })
        } else {
            let principal = auth::request_principal(request)?;
            Ok(Self {
                id: principal.owner.clone(),
                principal: Some(principal),
            })
        }
    }

    fn recheck(&self, state: &ApiState) -> Result<(), ApiError> {
        match &self.principal {
            Some(principal) => auth::recheck(state, principal),
            None => Ok(()),
        }?;
        crate::parental::confirm(state)
    }

    // Preparation may include blocking filesystem reads or catalog projection.
    // Revalidate after that work, immediately before admitting its result.
    fn admit<T>(&self, state: &ApiState, prepared: T) -> Result<T, ApiError> {
        self.recheck(state)?;
        Ok(prepared)
    }

    /// Administrative-token routes have no account role; session routes must
    /// refuse the explicit read-only role before parsing or changing a body.
    fn require_mutation(&self) -> Result<(), ApiError> {
        match &self.principal {
            Some(principal) => auth::require_mutation(principal),
            None => Ok(()),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RefQuery {
    #[serde(rename = "ref")]
    reference: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct NameQuery {
    #[serde(default)]
    name: String,
    #[serde(default)]
    id: Option<String>,
}

impl NameQuery {
    fn validate(&self) -> Result<(), ApiError> {
        match (&self.id, self.name.is_empty()) {
            (Some(id), true) if user::valid_collection_id(id) => Ok(()),
            (None, _) => validate_collection_name(&self.name),
            _ => Err(invalid_query(
                "provide exactly one valid collection id or name",
            )),
        }
    }

    fn find<'a>(&self, data: &'a UserData, owner: &str) -> Option<&'a user::Collection> {
        match &self.id {
            Some(id) => data.collection_by_id(owner, id),
            None => data.collection(owner, &self.name),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PageQuery {
    offset: Option<String>,
    limit: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryQuery {
    offset: Option<String>,
    limit: Option<String>,
    #[serde(default)]
    radio: bool,
    #[serde(default)]
    podcast: bool,
    #[serde(default)]
    video: bool,
}

/// Distinguishes an omitted field from an explicit JSON null.
#[derive(Default)]
enum Field<T> {
    #[default]
    Missing,
    Value(Option<T>),
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Field<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Option::<T>::deserialize(deserializer).map(Self::Value)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VideoExclusion {
    id: String,
    hidden: bool,
}

fn video_exclusion_object<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Field<VideoExclusion>, D::Error> {
    Field::<jobs::Object<VideoExclusion>>::deserialize(deserializer).map(|field| match field {
        Field::Missing => Field::Missing,
        Field::Value(value) => Field::Value(value.map(|jobs::Object(value)| value)),
    })
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnnotationPatch {
    #[serde(default)]
    loved: Field<bool>,
    #[serde(default)]
    album_hidden: Field<bool>,
    #[serde(default, deserialize_with = "video_exclusion_object")]
    video_exclusion: Field<VideoExclusion>,
    #[serde(default)]
    album_dsp: Field<String>,
    #[serde(default)]
    expected_album_dsp: Field<String>,
    #[serde(default)]
    rating: Field<u8>,
    #[serde(default)]
    note: Field<String>,
    #[serde(default)]
    tags: Field<Vec<String>>,
}

impl AnnotationPatch {
    fn validate(&self) -> Result<(), ApiError> {
        if matches!(
            self,
            Self {
                loved: Field::Missing,
                album_hidden: Field::Missing,
                video_exclusion: Field::Missing,
                album_dsp: Field::Missing,
                expected_album_dsp: Field::Missing,
                rating: Field::Missing,
                note: Field::Missing,
                tags: Field::Missing,
            }
        ) {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "invalid_parameters",
                "provide at least one annotation field",
            ));
        }
        if matches!(self.album_dsp, Field::Missing)
            != matches!(self.expected_album_dsp, Field::Missing)
        {
            return Err(invalid_query(
                "album_dsp and expected_album_dsp must be supplied together",
            ));
        }
        if let Field::Value(Some(document)) = &self.album_dsp {
            user::AlbumProfile::parse(document).map_err(invalid_query)?;
        }
        if let Field::Value(Some(revision)) = &self.expected_album_dsp
            && (revision.len() != 32 || !revision.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(invalid_query("invalid album DSP revision"));
        }
        if let Field::Value(change) = &self.video_exclusion
            && !change.as_ref().is_some_and(|v| user::valid_video_id(&v.id))
        {
            return Err(invalid_query("invalid video exclusion"));
        }
        if matches!(self.album_hidden, Field::Value(None)) {
            return Err(invalid_query("album_hidden must be true or false"));
        }
        if matches!(self.loved, Field::Value(None)) {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "invalid_parameters",
                "loved must be true or false",
            ));
        }
        if matches!(self.rating, Field::Value(Some(0 | 6..))) {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "invalid_parameters",
                "rating must be from 1 to 5, or null to remove it",
            ));
        }
        if let Field::Value(Some(note)) = &self.note
            && note.trim().is_empty()
        {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "invalid_parameters",
                "note must contain text, or be null to remove it",
            ));
        }
        if let Field::Value(Some(tags)) = &self.tags {
            validate_tags(tags)?;
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlayRequest {
    track: String,
    #[serde(default)]
    at: Option<u64>,
    ms_played: u64,
    completed: bool,
}

impl PlayRequest {
    fn validate(&self, now: u64) -> Result<EntityRef, ApiError> {
        let track = EntityRef::parse_token(&self.track)
            .filter(|reference| reference.kind == EntityKind::Track && !reference.key.is_empty())
            .ok_or_else(|| invalid_reference("track must be a nonempty track reference"))?;
        if self.ms_played > MAX_HISTORY_MS {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "invalid_parameters",
                "ms_played must be at most 24 hours",
            ));
        }
        if self
            .at
            .is_some_and(|at| at > now.saturating_add(24 * 60 * 60))
        {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "invalid_parameters",
                "at cannot be more than one day in the future",
            ));
        }
        Ok(track)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CollectionRequest {
    #[serde(default)]
    freeze: bool,
    #[serde(default)]
    expression: String,
    kind: Option<String>,
    #[serde(default)]
    create_only: bool,
    expected_track_count: Option<usize>,
}

fn parsed_query<T>(input: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    input
        .map(|Query(value)| value)
        .map_err(|rejection| invalid_query(rejection.body_text()))
}

pub(super) fn no_query(request: &Request) -> Result<(), ApiError> {
    if request.uri().query().is_some_and(|query| !query.is_empty()) {
        return Err(invalid_query("this route accepts no query parameters"));
    }
    Ok(())
}

pub(super) async fn body(request: Request) -> Result<axum::body::Bytes, ApiError> {
    body_with_limit(request, MAX_BODY).await
}

async fn body_with_limit(request: Request, limit: usize) -> Result<axum::body::Bytes, ApiError> {
    tokio::time::timeout(Duration::from_secs(1), to_bytes(request.into_body(), limit))
        .await
        .map_err(|_| {
            error(
                StatusCode::REQUEST_TIMEOUT,
                "request_timeout",
                "request body did not finish",
            )
        })?
        .map_err(|_| {
            error(
                StatusCode::BAD_REQUEST,
                "invalid_body",
                "request body is malformed or too large",
            )
        })
}

pub(super) async fn json_body<T: DeserializeOwned>(request: Request) -> Result<T, ApiError> {
    json_body_with_limit(request, MAX_BODY).await
}

async fn json_body_with_limit<T: DeserializeOwned>(
    request: Request,
    limit: usize,
) -> Result<T, ApiError> {
    let bytes = body_with_limit(request, limit).await?;
    if bytes
        .iter()
        .copied()
        .find(|byte| !byte.is_ascii_whitespace())
        != Some(b'{')
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "invalid_body",
            "expected a JSON object",
        ));
    }
    serde_json::from_slice(&bytes).map_err(|_| {
        error(
            StatusCode::BAD_REQUEST,
            "invalid_body",
            "expected a JSON object with supported fields and types",
        )
    })
}

pub(super) fn empty_body(bytes: &[u8]) -> Result<(), ApiError> {
    if bytes.iter().any(|byte| !byte.is_ascii_whitespace()) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "invalid_body",
            "this route accepts no request body",
        ));
    }
    Ok(())
}

fn reference(query: RefQuery) -> Result<EntityRef, ApiError> {
    bounded_text(&query.reference, "ref", MAX_REFERENCE_BYTES)?;
    EntityRef::parse_token(&query.reference)
        .filter(|reference| !reference.key.is_empty())
        .ok_or_else(|| invalid_reference("ref must be a nonempty entity reference"))
}

fn canonical_target(catalog: &Catalog, reference: &EntityRef) -> Result<EntityRef, ApiError> {
    let id = reference.resolve(catalog).ok_or_else(|| {
        error(
            StatusCode::NOT_FOUND,
            "entity_not_found",
            "no entity matches this reference",
        )
    })?;
    // Accepted legacy aliases must address the same personal row as current
    // catalog responses, including after reconciliation or identification.
    EntityRef::of(catalog, reference.kind, id).ok_or_else(unavailable)
}

pub(super) fn browse_preferred(
    data_dir: &Path,
    owner: Option<&str>,
) -> Result<Vec<EntityRef>, ApiError> {
    let Some(owner) = owner else {
        return Ok(Vec::new());
    };
    let _guard = StoreLock::try_read(data_dir).map_err(personal_lock_failure)?;
    Ok(read_annotations(data_dir, owner, None)?
        .annotations
        .into_iter()
        .filter(|row| {
            row.owner == owner && row.preferred_edition && row.target.kind == EntityKind::Release
        })
        .map(|row| row.target)
        .collect())
}

fn read_personal(data_dir: &Path) -> Result<UserData, ApiError> {
    let path = user::user_path(data_dir);
    Ok(user::load(&path)
        .map_err(personal_read_failed)?
        .unwrap_or_default())
}

fn read_annotations(
    dir: &Path,
    owner: &str,
    target: Option<&EntityRef>,
) -> Result<UserData, ApiError> {
    match user::sqlite::annotations(dir, owner, target).map_err(personal_read_failed)? {
        Some(view) => Ok(view),
        None => read_personal(dir),
    }
}

fn personal_read_failed(failure: store::StoreError) -> ApiError {
    eprintln!("API user data read failed: {failure}");
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "user_unavailable",
        "personal data could not be read",
    )
}

fn load_personal(data_dir: &Path, catalog: &Catalog) -> Result<UserData, ApiError> {
    let mut data = read_personal(data_dir)?;
    user::reconcile(&mut data, catalog);
    Ok(data)
}

fn personal_lock_failure(failure: std::io::Error) -> ApiError {
    if failure.kind() == std::io::ErrorKind::WouldBlock {
        error(
            StatusCode::CONFLICT,
            "store_busy",
            "Aède data is busy; retry after the current write",
        )
    } else {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "store_error",
            "Aède data could not be locked",
        )
    }
}

fn read_personal_catalog(data_dir: &Path) -> Result<Catalog, ApiError> {
    store::load(&store::catalog_path(data_dir))
        .map_err(personal_catalog_failed)?
        .ok_or_else(unavailable)
}

fn personal_catalog_failed(failure: store::StoreError) -> ApiError {
    eprintln!("API personal catalog read failed: {failure}");
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "store_error",
        "the current catalog could not be read",
    )
}

/// Share the read lock while capturing a coherent store snapshot. The projection is
/// read-only and need not hold the file lock once both versions have been captured.
fn inspect_personal<T>(
    state: &ApiState,
    work: impl FnOnce(&Catalog, UserData) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let directory = &state.data_dir;
    let lock = StoreLock::try_read(directory).map_err(personal_lock_failure)?;
    let path = store::catalog_path(directory);
    let current = runtime::storage_stamp(&path);
    // Check the stamp while holding the published catalogue. A reload must
    // take this lock to replace the graph and invalidates its parental views.
    let shared = state
        .parental_scope
        .as_ref()
        .map_or(&state.catalog, |scope| &scope.shared_catalog)
        .blocking_read();
    if let Some(catalog) = shared.as_ref()
        && current.is_some()
        && current == *state.loaded_stamp.blocking_read()
    {
        let mut data = read_personal(directory)?;
        drop(lock);
        user::reconcile(&mut data, catalog);
        let visible = crate::parental::visible(state, catalog)?;
        return match visible {
            Some(visible) => {
                let visible = visible.blocking_read();
                work(visible.as_ref().ok_or_else(unavailable)?, data)
            }
            None => work(catalog, data),
        };
    }
    drop(shared);
    if current.is_some_and(|stamp| stamp.sqlite) {
        return Err(error(
            StatusCode::SERVICE_UNAVAILABLE,
            "catalog_reloading",
            "the SQLite catalog changed; retry after Aède refreshes it",
        ));
    }
    // The disk can precede the next publication. Read both stores under the
    // same lock instead of reconciling data against an older graph.
    let catalog = read_personal_catalog(directory)?;
    let mut data = read_personal(directory)?;
    drop(lock);
    user::reconcile(&mut data, &catalog);
    work(&crate::parental::view_owned(state, catalog)?, data)
}

// Catalog and user data must describe the same completed writer operation.
// A cached catalog can predate user.json and reconcile a new track's note onto
// a different track. Keep the lock through validation and any resulting save.
fn load_locked_personal(
    state: &ApiState,
    guard: StoreLock,
) -> Result<(StoreLock, Catalog, UserData), ApiError> {
    let data_dir = &state.data_dir;
    let catalog = read_personal_catalog(data_dir)?;
    let data = load_personal(data_dir, &catalog)?;
    let visible = crate::parental::view_owned(state, catalog)?;
    Ok((guard, visible, data))
}

/// A listen being recorded holds the store only for a moment: wait for it instead of losing a
/// change the listener just made. Longer work, such as a scan, still answers `store_busy`.
fn personal_write_lock(state: &ApiState) -> Result<StoreLock, ApiError> {
    playback_api::wait_for_store_lock(Duration::from_secs(2), || {
        StoreLock::try_acquire(&state.data_dir)
    })
    .map_err(personal_lock_failure)
}

pub(super) fn locked_personal(
    state: &ApiState,
) -> Result<(StoreLock, Catalog, UserData), ApiError> {
    let guard = personal_write_lock(state)?;
    load_locked_personal(state, guard)
}

pub(super) fn locked_personal_read(
    state: &ApiState,
) -> Result<(StoreLock, Catalog, UserData), ApiError> {
    let guard = StoreLock::try_read(&state.data_dir).map_err(personal_lock_failure)?;
    load_locked_personal(state, guard)
}

fn locked_playback_personal(state: &ApiState) -> Result<(StoreLock, Catalog, UserData), ApiError> {
    let guard = playback_api::playback_read_lock(&state.data_dir, Duration::from_secs(2)).map_err(
        |failure| {
            if failure.kind() == std::io::ErrorKind::WouldBlock {
                personal_busy()
            } else {
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "store_error",
                    "Aède data could not be locked for playback",
                )
            }
        },
    )?;
    load_locked_personal(state, guard)
}

fn locked_update<T>(
    data_dir: &Path,
    state: &ApiState,
    owner: &PersonalOwner,
    update: impl FnOnce(&Catalog, &mut UserData) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    update_personal(data_dir, state, owner, locked_personal(state)?, update)
}

fn locked_annotation(
    state: &ApiState,
    owner: &PersonalOwner,
    target: &EntityRef,
    write: bool,
) -> Result<(StoreLock, Catalog, UserData), ApiError> {
    let dir = &state.data_dir;
    let guard = if write {
        StoreLock::try_acquire(dir)
    } else {
        StoreLock::try_read(dir)
    }
    .map_err(personal_lock_failure)?;
    let path = store::catalog_path(dir);
    if !store::sqlite::is_catalog(&path) || crate::parental::supervised(state) {
        return load_locked_personal(state, guard);
    }
    let mut data = if write {
        read_personal(dir)?
    } else {
        read_annotations(dir, &owner.id, Some(target))?
    };
    let reader = store::sqlite::browse::Reader::open(&path)
        .map_err(personal_catalog_failed)?
        .ok_or_else(unavailable)?;
    let Some(catalog) = reader
        .annotation_target_evidence(&data, &owner.id, target, write.then_some(dir.as_path()))
        .map_err(personal_catalog_failed)?
    else {
        drop(reader);
        return load_locked_personal(state, guard);
    };
    if write {
        user::reconcile(&mut data, &catalog);
    }
    Ok((guard, catalog, data))
}

fn update_personal<T>(
    data_dir: &Path,
    state: &ApiState,
    owner: &PersonalOwner,
    (_guard, catalog, mut data): (StoreLock, Catalog, UserData),
    update: impl FnOnce(&Catalog, &mut UserData) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    owner.recheck(state)?;
    let result = update(&catalog, &mut data)?;
    if let Err(failure) = aede_core::achievements::refresh(
        &catalog,
        &mut data,
        &owner.id,
        false,
        clock::now_seconds(),
    ) {
        eprintln!("Private achievement projection retained after failure: {failure}");
    }
    data.forget_empty_for_catalog(&catalog).map_err(|_| {
        error(
            StatusCode::CONFLICT,
            "annotation_changed",
            "conflicting retained annotations prevent this change",
        )
    })?;
    owner.recheck(state)?;
    user::save(&data, &user::user_path(data_dir)).map_err(|failure| {
        eprintln!("API user data write failed: {failure}");
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "store_error",
            "personal data could not be saved",
        )
    })?;
    Ok(result)
}

#[derive(Debug, Hash, Serialize)]
struct AnnotationView {
    reference: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    catalogue_title: Option<String>,
    loved: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    preferred_edition: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    album_hidden: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    excluded_videos: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    album_dsp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    album_dsp_revision: Option<String>,
    rating: Option<u8>,
    note: Option<String>,
    tags: Vec<String>,
    created_at: u64,
    updated_at: u64,
}

#[derive(Debug, Serialize)]
struct AnnotationResponse {
    reference: String,
    annotation: Option<AnnotationView>,
}

fn annotation_view(annotation: &Annotation, catalogue_title: Option<&str>) -> AnnotationView {
    AnnotationView {
        reference: annotation.target.to_token(),
        catalogue_title: catalogue_title.map(str::to_owned),
        loved: annotation.loved,
        preferred_edition: annotation.preferred_edition,
        album_hidden: annotation.album_hidden,
        excluded_videos: annotation.excluded_videos.iter().cloned().collect(),
        album_dsp: annotation.album_dsp.as_ref().map(|p| p.document()),
        album_dsp_revision: user::album_dsp_revision(annotation.album_dsp.as_deref()),
        rating: annotation.rating,
        note: annotation.note.clone(),
        tags: annotation.tags.iter().cloned().collect(),
        created_at: annotation.created_at,
        updated_at: annotation.updated_at,
    }
}

async fn annotation(
    State(state): State<ApiState>,
    input: Result<Query<RefQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<AnnotationResponse>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let reference = reference(parsed_query(input)?)?;
    spawn_personal(state.inspection_slots.clone(), move || {
        let (_guard, catalog, data) = locked_annotation(&state, &owner, &reference, false)?;
        owner.recheck(&state)?;
        let reference = canonical_target(&catalog, &reference)?;
        owner.admit(
            &state,
            Json(AnnotationResponse {
                reference: reference.to_token(),
                annotation: data.find(&owner.id, &reference).map(|row| {
                    let title = reference.resolve(&catalog).and_then(|id| {
                        crate::catalog_commands::entity_name(&catalog, reference.kind, id)
                    });
                    annotation_view(row, title)
                }),
            }),
        )
    })?
    .await
    .map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "personal_failed",
            "personal data read could not finish",
        )
    })?
}

async fn update_annotation(
    State(state): State<ApiState>,
    input: Result<Query<RefQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<AnnotationResponse>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    let patch: AnnotationPatch = json_body(request).await?;
    patch.validate()?;
    let reference = reference(parsed_query(input)?)?;
    let data_dir = state.data_dir.clone();
    spawn_personal(state.inspection_slots.clone(), move || {
        let now = clock::now_seconds();
        let snapshot = locked_annotation(&state, &owner, &reference, true)?;
        let saved = update_personal(&data_dir, &state, &owner, snapshot, |catalog, data| {
            let reference = canonical_target(catalog, &reference)?;
            if !matches!(patch.album_hidden, Field::Missing) && reference.kind != EntityKind::Track
            {
                return Err(invalid_query("album_hidden applies only to tracks"));
            }
            if !matches!(patch.video_exclusion, Field::Missing)
                && reference.kind != EntityKind::Release
            {
                return Err(invalid_query("video exclusions apply only to a release"));
            }
            if let Field::Value(expected) = &patch.expected_album_dsp {
                if reference.kind != EntityKind::Release {
                    return Err(invalid_query("album DSP applies only to releases"));
                }
                let actual = user::album_dsp_revision(
                    data.find(&owner.id, &reference)
                        .and_then(|a| a.album_dsp.as_deref()),
                );
                if &actual != expected {
                    return Err(error(
                        StatusCode::CONFLICT,
                        "annotation_changed",
                        "album DSP changed; reload before saving",
                    ));
                }
            }
            let album_dsp = match &patch.album_dsp {
                Field::Value(Some(text)) => Some(Some(Arc::new(
                    user::AlbumProfile::parse(text).map_err(invalid_query)?,
                ))),
                Field::Value(None) => Some(None),
                Field::Missing => None,
            };
            let entry = data.entry(&owner.id, &reference, now);
            if let Field::Value(Some(change)) = patch.video_exclusion {
                if change.hidden {
                    if entry.excluded_videos.len() >= 256
                        && !entry.excluded_videos.contains(&change.id)
                    {
                        return Err(invalid_query("too many excluded videos"));
                    }
                    entry.excluded_videos.insert(change.id);
                } else {
                    entry.excluded_videos.remove(&change.id);
                }
            }
            if let Some(album_dsp) = album_dsp {
                entry.album_dsp = album_dsp;
            }
            if let Field::Value(Some(hidden)) = patch.album_hidden {
                entry.album_hidden = hidden;
            }
            if let Field::Value(Some(loved)) = patch.loved {
                entry.loved = loved;
            }
            if let Field::Value(rating) = patch.rating {
                entry.rating = rating;
            }
            if let Field::Value(note) = patch.note {
                entry.note = note;
            }
            if let Field::Value(tags) = patch.tags {
                entry.tags = tags.unwrap_or_default().into_iter().collect();
            }
            entry.mark_updated(now);
            let title = reference
                .resolve(catalog)
                .and_then(|id| crate::catalog_commands::entity_name(catalog, reference.kind, id));
            Ok(AnnotationResponse {
                reference: reference.to_token(),
                annotation: (!entry.is_empty()).then(|| annotation_view(entry, title)),
            })
        })?;
        Ok(Json(saved))
    })?
    .await
    .map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "personal_failed",
            "personal data update could not finish",
        )
    })?
}

#[derive(Serialize)]
struct RadioVisit {
    station: String,
    name: String,
    visit: String,
    broadcasts: Vec<String>,
}

#[derive(Serialize)]
struct PodcastVisit {
    name: String,
    feed: String,
    episodes: Vec<String>,
}
#[derive(Serialize)]
struct VideoVisit {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    album: Option<String>,
    visit: String,
}
#[derive(Serialize)]
struct PlayView {
    #[serde(skip_serializing_if = "Option::is_none")]
    radio: Option<RadioVisit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    podcast: Option<PodcastVisit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    video: Option<VideoVisit>,
    #[serde(skip_serializing_if = "String::is_empty")]
    track: String,
    at: u64,
    ms_played: u64,
    completed: bool,
    play_count: u32,
    last_played: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    position_ms: Option<u64>,
}

fn play_view(data: &UserData, play: &Play) -> PlayView {
    let count = data
        .counts
        .iter()
        .find(|count| count.owner == play.owner && count.track == play.track);
    play_view_with_count(play, count)
}

fn play_view_with_count(play: &Play, count: Option<&user::PlayCount>) -> PlayView {
    PlayView {
        radio: None,
        podcast: None,
        video: None,
        track: play.track.to_token(),
        at: play.at,
        ms_played: play.ms_played,
        position_ms: play.position_ms,
        completed: play.completed,
        play_count: count.map_or(0, |count| count.count),
        last_played: count.map_or(0, |count| count.last_played),
    }
}

#[derive(Serialize)]
struct HistoryResponse {
    #[serde(flatten)]
    page: Page<PlayView>,
    tracks: Vec<HistoryTrack>,
}

#[derive(Serialize)]
struct HistoryTrack {
    track: String,
    title: String,
    release: Option<String>,
    album: Option<String>,
    artist: Option<String>,
    artists: Vec<HistoryArtist>,
}

#[derive(Serialize)]
struct HistoryArtist {
    reference: String,
    name: String,
}

fn history_tracks(catalog: &Catalog, mut targets: BTreeSet<&EntityRef>) -> Vec<HistoryTrack> {
    let mut selected = BTreeMap::new();
    for track in &catalog.tracks {
        if targets.is_empty() {
            break;
        }
        let Some(reference) = EntityRef::of(catalog, EntityKind::Track, track.id) else {
            continue;
        };
        if targets.remove(&reference) {
            selected.insert(track.id, (track, reference));
        }
    }
    let mut billing = BTreeMap::<_, Vec<HistoryArtist>>::new();
    for credit in catalog.credits.iter().filter(|credit| {
        credit.entity_kind == EntityKind::Track
            && credit.role == "main"
            && selected.contains_key(&credit.entity_id)
    }) {
        let Some(artist) = catalog.artist(credit.artist_id) else {
            continue;
        };
        let Some(reference) = crate::catalog::reference(catalog, EntityKind::Artist, artist.id)
        else {
            continue;
        };
        let name = credit
            .credited_as
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&artist.name);
        let artists = billing.entry(credit.entity_id).or_default();
        if !artists.iter().any(|artist| artist.reference == reference) {
            artists.push(HistoryArtist {
                reference,
                name: name.to_owned(),
            });
        }
    }
    selected
        .into_values()
        .map(|(track, reference)| {
            let album = track.release_id.and_then(|id| catalog.release(id));
            let artists = billing.remove(&track.id).unwrap_or_else(|| {
                album
                    .and_then(|album| album.album_artist_id)
                    .and_then(|id| catalog.artist(id))
                    .and_then(|artist| {
                        Some(HistoryArtist {
                            reference: crate::catalog::reference(
                                catalog,
                                EntityKind::Artist,
                                artist.id,
                            )?,
                            name: artist.name.clone(),
                        })
                    })
                    .into_iter()
                    .collect()
            });
            let artist = (!artists.is_empty()).then(|| {
                artists
                    .iter()
                    .map(|artist| artist.name.as_str())
                    .collect::<Vec<_>>()
                    .join(" · ")
            });
            HistoryTrack {
                track: reference.to_token(),
                title: track.title.clone(),
                release: album.and_then(|album| {
                    crate::catalog::reference(catalog, EntityKind::Release, album.id)
                }),
                album: album.map(|album| album.title.clone()),
                artist,
                artists,
            }
        })
        .collect()
}

/// One feed row summarises its retained visits before history pagination.
fn podcast_visits<'a>(data: &'a UserData, owner: &str) -> impl Iterator<Item = PlayView> + 'a {
    let mut by_feed: BTreeMap<&str, Vec<&user::ExternalListen>> = BTreeMap::new();
    for row in data
        .podcast_history
        .iter()
        .rev()
        .filter(|row| row.owner == owner && !row.broadcasts.is_empty())
    {
        by_feed.entry(&row.key).or_default().push(row);
    }
    by_feed.into_values().filter_map(|mut visits| {
        // Keep newest journal entries first when several visits share a second.
        visits.sort_by_key(|row| std::cmp::Reverse(row.started_at));
        let latest = *visits.first()?;
        let mut seen = BTreeSet::new();
        let episodes = visits
            .iter()
            .flat_map(|row| &row.broadcasts)
            .filter(|label| seen.insert(label.as_str()))
            .cloned()
            .collect();
        Some(PlayView {
            podcast: Some(PodcastVisit {
                name: latest.title.clone(),
                feed: latest.key.clone(),
                episodes,
            }),
            radio: None,
            video: None,
            track: String::new(),
            at: latest.started_at,
            ms_played: visits.iter().map(|row| row.duration_ms).sum(),
            position_ms: None,
            completed: false,
            play_count: 0,
            last_played: visits
                .iter()
                .map(|row| row.updated_at)
                .max()
                .unwrap_or(latest.updated_at),
        })
    })
}

fn history_page(
    data: &UserData,
    scanned_at: u64,
    owner: &str,
    offset: usize,
    limit: usize,
    (include_radio, include_podcast, include_video): (bool, bool, bool),
    project: impl FnOnce(BTreeSet<&EntityRef>) -> Result<Vec<HistoryTrack>, ApiError>,
) -> Result<HistoryResponse, ApiError> {
    let plays = data.plays.iter().filter(|play| play.owner == owner);
    enum Visit<'a> {
        Track(&'a Play),
        Radio(&'a user::ExternalListen),
        Podcast(Box<PlayView>),
        Video(&'a user::ExternalListen),
    }
    let (page, total): (Vec<_>, _) = if include_radio || include_podcast || include_video {
        let mut visits: Vec<_> = plays.rev().map(Visit::Track).collect();
        if include_radio {
            visits.extend(
                data.radio_history
                    .iter()
                    .rev()
                    .filter(|row| row.owner == owner)
                    .map(Visit::Radio),
            );
        }
        if include_podcast {
            visits.extend(podcast_visits(data, owner).map(|row| Visit::Podcast(Box::new(row))));
        }
        if include_video {
            visits.extend(
                data.video_history
                    .iter()
                    .rev()
                    .filter(|row| row.owner == owner)
                    .map(Visit::Video),
            );
        }
        visits.sort_by_key(|row| {
            std::cmp::Reverse(match row {
                Visit::Track(play) => play.at,
                Visit::Radio(visit) | Visit::Video(visit) => visit.started_at,
                Visit::Podcast(row) => row.at,
            })
        });
        let total = visits.len();
        (visits.into_iter().skip(offset).take(limit).collect(), total)
    } else {
        let total = plays.clone().count();
        (
            plays
                .rev()
                .skip(offset)
                .take(limit)
                .map(Visit::Track)
                .collect(),
            total,
        )
    };
    let targets: BTreeSet<_> = page
        .iter()
        .filter_map(|row| match row {
            Visit::Track(p) => Some(&p.track),
            Visit::Radio(_) | Visit::Podcast(_) | Visit::Video(_) => None,
        })
        .collect();
    let mut counts = BTreeMap::new();
    for count in data
        .counts
        .iter()
        .filter(|count| count.owner == owner && targets.contains(&count.track))
    {
        // Keep the core's first-row behavior for legacy duplicates.
        counts.entry(&count.track).or_insert(count);
    }
    let items = page
        .into_iter()
        .map(|row| match row {
            Visit::Track(play) => play_view_with_count(play, counts.get(&play.track).copied()),
            Visit::Podcast(row) => *row,
            Visit::Radio(visit) => PlayView {
                podcast: None,
                video: None,
                radio: Some(RadioVisit {
                    station: visit.key.clone(),
                    name: visit.title.clone(),
                    visit: visit.event_id.clone(),
                    broadcasts: visit.broadcasts.clone(),
                }),
                track: String::new(),
                at: visit.started_at,
                ms_played: visit.duration_ms,
                position_ms: None,
                completed: false,
                play_count: 0,
                last_played: visit.updated_at,
            },
            Visit::Video(visit) => PlayView {
                radio: None,
                podcast: None,
                video: Some(VideoVisit {
                    artist: visit.artist.clone(),
                    album: visit.album.clone(),
                    name: visit.title.clone(),
                    visit: visit.event_id.clone(),
                }),
                track: String::new(),
                at: visit.started_at,
                ms_played: visit.duration_ms,
                position_ms: None,
                completed: false,
                play_count: 0,
                last_played: visit.updated_at,
            },
        })
        .collect();
    Ok(HistoryResponse {
        page: Page::new(items, total, offset, limit, scanned_at),
        tracks: project(targets)?,
    })
}

fn page(query: PageQuery) -> Result<(usize, usize), ApiError> {
    page_bounds(query.offset.as_deref(), query.limit.as_deref())
}

async fn history(
    State(state): State<ApiState>,
    input: Result<Query<HistoryQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<HistoryResponse>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    let options = parsed_query(input)?;
    let include_radio = options.radio
        && state
            .parental_scope
            .as_ref()
            .is_none_or(|scope| !scope.policy.enabled || scope.policy.radio_allowed);
    // History retains only hashed feed identities. Hide this projection when a
    // supervised policy needs individual feed checks that cannot be verified here.
    let include_podcast = options.podcast
        && state.parental_scope.as_ref().is_none_or(|scope| {
            !scope.policy.enabled
                || (scope.policy.podcasts_allowed && scope.policy.blocked_podcasts.is_empty())
        });
    // Opaque video identities cannot be checked against a later artist filter.
    let include_video = options.video && !crate::parental::filters_catalogue(&state);
    empty_body(&body(request).await?)?;
    let (offset, limit) = page_bounds(options.offset.as_deref(), options.limit.as_deref())?;
    if !crate::parental::supervised(&state) {
        let indexed_state = state.clone();
        let id = owner.id.clone();
        let permit = read_personal_slot(&state.inspection_slots).await?;
        let indexed = spawn_personal_admitted(permit, move || {
            let lock =
                StoreLock::try_read(&indexed_state.data_dir).map_err(personal_lock_failure)?;
            runtime::sqlite_page(&indexed_state, |reader| {
                let data = read_personal(&indexed_state.data_dir)?;
                drop(lock);
                let identities: BTreeSet<_> = data
                    .track_identities
                    .iter()
                    .map(|row| row.path.as_str())
                    .collect();
                let evidenced_paths: BTreeSet<_> = data
                    .plays
                    .iter()
                    .filter(|play| play.owner == id && identities.contains(play.track.key.as_str()))
                    .map(|play| play.track.key.as_str())
                    .collect();
                // A visit with durable relocation evidence may need global
                // ambiguity checks. Ordinary pages need no catalogue graph.
                for path in evidenced_paths {
                    if !reader
                        .has_ordinary_track(path)
                        .map_err(runtime::sqlite_read_failed)?
                    {
                        return Ok(None);
                    }
                }
                history_page(
                    &data,
                    reader.scanned_at,
                    &id,
                    offset,
                    limit,
                    (include_radio, include_podcast, include_video),
                    |targets| {
                        let references: Vec<_> =
                            targets.iter().map(|&target| target.clone()).collect();
                        let catalog = reader
                            .track_sources_with_credits(&references)
                            .map_err(runtime::sqlite_read_failed)?;
                        Ok(history_tracks(&catalog, targets))
                    },
                )
                .map(Some)
            })
            .map(Option::flatten)
        })
        .await
        .map_err(|_| unavailable())??;
        if let Some(page) = indexed {
            // Routing revalidates the captured authenticated account and policy.
            return Ok(Json(page));
        }
    }
    runtime::ensure_graph(&state).await?;
    let permit = read_personal_slot(&state.inspection_slots).await?;
    spawn_personal_admitted(permit, move || {
        inspect_personal(&state, |catalog, mut data| {
            if crate::parental::supervised(&state) {
                data.plays
                    .retain(|play| play.owner == owner.id && play.track.resolve(catalog).is_some());
            }
            owner.admit(
                &state,
                Json(history_page(
                    &data,
                    catalog.scanned_at,
                    &owner.id,
                    offset,
                    limit,
                    (include_radio, include_podcast, include_video),
                    |targets| Ok(history_tracks(catalog, targets)),
                )?),
            )
        })
    })
    .await
    .map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "personal_failed",
            "personal history could not finish",
        )
    })?
}

async fn record_history(
    State(state): State<ApiState>,
    request: Request,
) -> Result<(StatusCode, Json<PlayView>), ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    no_query(&request)?;
    let input: PlayRequest = json_body(request).await?;
    let now = clock::now_seconds();
    let track = input.validate(now)?;
    let data_dir = state.data_dir.clone();
    spawn_personal(state.inspection_slots.clone(), move || {
        let at = input.at.unwrap_or(now);
        locked_update(&data_dir, &state, &owner, |catalog, data| {
            let track = canonical_target(catalog, &track)?;
            let play = Play {
                position_ms: None,
                owner: owner.id.clone(),
                track: track.clone(),
                at,
                ms_played: input.ms_played,
                completed: input.completed,
            };
            data.record_play(play.clone());
            Ok(play_view(data, &play))
        })
        .map(|view| (StatusCode::CREATED, Json(view)))
    })?
    .await
    .map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "personal_failed",
            "personal history update could not finish",
        )
    })?
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResetHistory {
    confirm: bool,
}
#[derive(Serialize)]
struct ResetHistoryResult {
    events: usize,
    counters: usize,
}
async fn reset_history(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<ResetHistoryResult>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    no_query(&request)?;
    let input: ResetHistory = json_body(request).await?;
    if !input.confirm {
        return Err(invalid_query("explicit confirmation is required"));
    }
    spawn_personal(state.inspection_slots.clone(), move || {
        let _guard = StoreLock::try_acquire(&state.data_dir).map_err(personal_lock_failure)?;
        owner.recheck(&state)?;
        let mut data = read_personal(&state.data_dir)?;
        let (events, counters) = data.forget_history(&owner.id);
        owner.recheck(&state)?;
        user::save(&data, &user::user_path(&state.data_dir)).map_err(|failure| {
            eprintln!("API history reset failed: {failure}");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_error",
                "personal history could not be cleared",
            )
        })?;
        owner.admit(&state, Json(ResetHistoryResult { events, counters }))
    })?
    .await
    .map_err(|_| unavailable())?
}

#[derive(Serialize)]
struct CollectionView {
    #[serde(skip_serializing_if = "Option::is_none")]
    release_refs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    album_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    track_count: Option<usize>,
    kind: &'static str,
    revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    radio_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    member_count: Option<usize>,
    can_restore_rule: bool,
    id: String,
    name: String,
    favourite: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    listen_later: Option<bool>,
    expression: String,
    created_at: u64,
    updated_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
}

fn collection_view(collection: &user::Collection) -> Result<CollectionView, ApiError> {
    let manual = collection
        .expression
        .starts_with(aede_core::collections::PREFIX)
        .then(|| aede_core::collections::ManualCollection::decode(&collection.expression))
        .transpose()
        .map_err(|_| unavailable())?;
    Ok(CollectionView {
        release_refs: None,
        album_count: None,
        track_count: None,
        kind: if manual.is_some() { "manual" } else { "smart" },
        revision: collection.revision(),
        member_count: manual.as_ref().map(|m| m.tracks.len() + m.radios.len()),
        radio_count: manual
            .as_ref()
            .filter(|m| !m.radios.is_empty())
            .map(|m| m.radios.len()),
        can_restore_rule: manual.as_ref().is_some_and(|m| m.rule.is_some()),
        id: collection.id.clone(),
        name: collection.name.clone(),
        favourite: collection.favourite,
        listen_later: None,
        // Clients never parse the private definition or accidentally replay the retained rule.
        expression: if manual.is_some() {
            String::new()
        } else {
            collection.expression.clone()
        },
        created_at: collection.created_at,
        updated_at: collection.updated_at,
        duration_ms: None,
    })
}

async fn collection(
    State(state): State<ApiState>,
    input: Result<Query<NameQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<CollectionView>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let query = parsed_query(input)?;
    query.validate()?;
    spawn_personal(state.inspection_slots.clone(), move || {
        let _guard = StoreLock::try_read(&state.data_dir).map_err(personal_lock_failure)?;
        let data = read_personal(&state.data_dir)?;
        let prepared = query
            .find(&data, &owner.id)
            .map(collection_view)
            .transpose()?
            .map(Json)
            .ok_or_else(|| {
                error(
                    StatusCode::NOT_FOUND,
                    "collection_not_found",
                    "no collection has this name",
                )
            })?;
        owner.admit(&state, prepared)
    })?
    .await
    .map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "personal_failed",
            "collection read could not finish",
        )
    })?
}

async fn save_collection(
    State(state): State<ApiState>,
    input: Result<Query<NameQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<CollectionView>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    let query = parsed_query(input)?;
    query.validate()?;
    if query.id.is_some() {
        return Err(invalid_query(
            "creating or replacing a collection requires its name",
        ));
    }
    let input: CollectionRequest = json_body(request).await?;
    if input
        .expected_track_count
        .is_some_and(|count| !input.freeze || count > aede_core::collections::MAX_TRACKS)
    {
        return Err(invalid_query(
            "An expected track count requires a bounded frozen collection.",
        ));
    }
    let expression = match input.kind.as_deref().unwrap_or("smart") {
        "manual" if input.expression.is_empty() && !input.freeze => {
            aede_core::collections::ManualCollection::default()
                .encode()
                .map_err(invalid_query)?
        }
        "smart" => {
            aede_core::collections::validate_smart_rule(&input.expression)
                .map_err(|failure| error(StatusCode::BAD_REQUEST, "invalid_parameters", failure))?;
            input.expression
        }
        _ => {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "invalid_parameters",
                "Choose an intelligent rule or an empty manual collection.",
            ));
        }
    };
    let data_dir = state.data_dir.clone();
    spawn_personal(state.inspection_slots.clone(), move || {
        let now = clock::now_seconds();
        locked_update(&data_dir, &state, &owner, |catalog, data| {
            if input.create_only && data.collection(&owner.id, &query.name).is_some() {
                return Err(error(
                    StatusCode::CONFLICT,
                    "collection_exists",
                    "a collection already has this name",
                ));
            }
            let expression = if input.freeze {
                let sources = inspection::held_sources(&state)?;
                let context =
                    aede_core::query::Context::new(catalog, data, &owner.id).with_sources(&sources);
                let frozen =
                    aede_core::collections::ManualCollection::freeze(&expression, &context)
                        .map_err(invalid_query)?;
                if input
                    .expected_track_count
                    .is_some_and(|count| count != frozen.tracks.len())
                {
                    return Err(error(
                        StatusCode::CONFLICT,
                        "collection_selection_changed",
                        "The selected tracks changed before the collection could be saved.",
                    ));
                }
                frozen.encode().map_err(invalid_query)?
            } else {
                expression
            };
            data.save_collection(&owner.id, &query.name, &expression, now)
                .map_err(|_| unavailable())?;
            data.collection(&owner.id, &query.name)
                .map(collection_view)
                .transpose()?
                .ok_or_else(|| {
                    error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "personal_failed",
                        "collection was not saved",
                    )
                })
        })
        .map(Json)
    })?
    .await
    .map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "personal_failed",
            "collection update could not finish",
        )
    })?
}

async fn delete_collection(
    State(state): State<ApiState>,
    input: Result<Query<NameQuery>, QueryRejection>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    empty_body(&body(request).await?)?;
    let query = parsed_query(input)?;
    query.validate()?;
    let data_dir = state.data_dir.clone();
    spawn_personal(state.inspection_slots.clone(), move || {
        locked_update(&data_dir, &state, &owner, |_, data| {
            let id = query.find(data, &owner.id).map(|row| row.id.clone());
            let before = data.collections.len();
            data.collections
                .retain(|row| !(row.owner == owner.id && Some(&row.id) == id.as_ref()));
            (before != data.collections.len())
                .then_some(StatusCode::NO_CONTENT)
                .ok_or_else(|| {
                    error(
                        StatusCode::NOT_FOUND,
                        "collection_not_found",
                        "no collection has this name",
                    )
                })
        })
    })?
    .await
    .map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "personal_failed",
            "collection update could not finish",
        )
    })?
}

async fn collection_albums(
    State(state): State<ApiState>,
    input: Result<Query<NameQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let query = parsed_query(input)?;
    query.validate()?;
    let (for_read, for_owner, selector) = (state.clone(), owner.clone(), query.clone());
    if let Some(reply) = spawn_personal(state.inspection_slots.clone(), move || {
        let lock = StoreLock::try_read(&for_read.data_dir).map_err(personal_lock_failure)?;
        let data = read_personal(&for_read.data_dir)?;
        let saved = selector
            .find(&data, &for_owner.id)
            .ok_or_else(collection_unavailable)?;
        if !saved.expression.starts_with(aede_core::collections::PREFIX) {
            return Ok(None);
        }
        let parsed = aede_core::query::parse(&saved.expression)
            .map_err(|failure| invalid_query(failure.to_string()))?;
        let aede_core::query::Query::Manual(tracks) = &parsed else {
            return Err(invalid_query("invalid manual collection"));
        };
        runtime::sqlite_page(&for_read, |reader| {
            drop(lock);
            let catalog = reader
                .collection_member_evidence(tracks.iter())
                .map_err(runtime::sqlite_read_failed)?;
            let context = aede_core::query::Context::new(&catalog, &data, &for_owner.id);
            for_owner.admit(&for_read, collection_album_projection(&context, &parsed)?)
        })
    })?
    .await
    .map_err(|_| unavailable())??
    {
        return Ok(reply);
    }
    runtime::ensure_graph(&state).await?;
    spawn_personal(state.inspection_slots.clone(), move || {
        inspect_personal(&state, |catalog, data| {
            owner.recheck(&state)?;
            let saved = query
                .find(&data, &owner.id)
                .ok_or_else(collection_unavailable)?;
            let parsed = aede_core::query::parse(&saved.expression)
                .map_err(|failure| invalid_query(failure.to_string()))?;
            let sources = if matches!(parsed, aede_core::query::Query::Manual(_)) {
                Default::default()
            } else {
                inspection::held_sources(&state)?
            };
            let context =
                aede_core::query::Context::new(catalog, &data, &owner.id).with_sources(&sources);
            owner.admit(&state, collection_album_projection(&context, &parsed)?)
        })
    })?
    .await
    .map_err(|_| unavailable())?
}

fn collection_unavailable() -> ApiError {
    error(
        StatusCode::NOT_FOUND,
        "collection_not_found",
        "collection is unavailable",
    )
}

fn collection_album_projection(
    context: &aede_core::query::Context<'_>,
    query: &aede_core::query::Query,
) -> Result<Json<serde_json::Value>, ApiError> {
    let catalog = context.catalog;
    let releases: BTreeSet<_> = aede_core::query::run(query, context)
        .into_iter()
        .filter_map(|id| catalog.track(id).and_then(|track| track.release_id))
        .collect();
    let items = releases
        .into_iter()
        .map(|id| {
            EntityRef::of(catalog, EntityKind::Release, id)
                .map(|r| r.to_token())
                .ok_or_else(unavailable)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(
        serde_json::json!({"items":items,"scanned_at":catalog.scanned_at}),
    ))
}

#[derive(Serialize)]
struct CollectionsResponse {
    #[serde(flatten)]
    page: Page<serde_json::Value>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CollectionListKind {
    Smart,
    Manual,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CollectionListQuery {
    offset: Option<String>,
    limit: Option<String>,
    #[serde(default)]
    directory: bool,
    #[serde(default)]
    favourites: bool,
    kind: Option<CollectionListKind>,
}

fn matching_collections<'a>(
    data: &'a UserData,
    owner: &'a str,
    favourites: bool,
    kind: Option<CollectionListKind>,
) -> impl Iterator<Item = &'a user::Collection> {
    data.collections.iter().filter(move |row| {
        row.owner == owner
            && (!favourites || row.favourite)
            && kind.is_none_or(|kind| {
                row.expression.starts_with(aede_core::collections::PREFIX)
                    == matches!(kind, CollectionListKind::Manual)
            })
    })
}

fn ordered_collections<'a>(
    data: &'a UserData,
    owner: &'a str,
    favourites: bool,
    kind: Option<CollectionListKind>,
) -> Vec<&'a user::Collection> {
    let mut rows: Vec<_> = matching_collections(data, owner, favourites, kind).collect();
    rows.sort_by_cached_key(|row| (text::normalize(&row.name), row.name.as_str()));
    rows
}

fn collection_directory(
    rows: &[&user::Collection],
    offset: usize,
    limit: usize,
    scanned_at: u64,
) -> Json<CollectionsResponse> {
    let total = rows.len();
    let items = rows
        .iter()
        .skip(offset)
        .take(limit)
        .map(|row| serde_json::json!({"id": row.id, "name": row.name}))
        .collect();
    Json(CollectionsResponse {
        page: Page::new(items, total, offset, limit, scanned_at),
    })
}

async fn collections(
    State(state): State<ApiState>,
    input: Result<Query<CollectionListQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<CollectionsResponse>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let CollectionListQuery {
        offset,
        limit,
        directory,
        favourites,
        kind,
    } = parsed_query(input)?;
    let (offset, limit) = page(PageQuery { offset, limit })?;
    if directory || favourites {
        let (for_read, for_owner) = (state.clone(), owner.clone());
        let permit = read_personal_slot(&state.inspection_slots).await?;
        if let Some(reply) = spawn_personal_admitted(permit, move || {
            let guard = StoreLock::try_read(&for_read.data_dir).map_err(personal_lock_failure)?;
            let data = read_personal(&for_read.data_dir)?;
            if !directory
                && matching_collections(&data, &for_owner.id, favourites, kind)
                    .nth(offset)
                    .is_some()
            {
                return Ok(None);
            }
            let rows = ordered_collections(&data, &for_owner.id, favourites, kind);
            runtime::sqlite_page(&for_read, |reader| {
                drop(guard);
                for_owner.admit(
                    &for_read,
                    collection_directory(&rows, offset, limit, reader.scanned_at),
                )
            })
        })
        .await
        .map_err(|_| unavailable())??
        {
            return Ok(reply);
        }
    }
    runtime::ensure_graph(&state).await?;
    let permit = read_personal_slot(&state.inspection_slots).await?;
    spawn_personal_admitted(permit, move || {
        inspect_personal(&state, |catalog, data| {
            owner.recheck(&state)?;
            let rows = ordered_collections(&data, &owner.id, favourites, kind);
            if directory {
                return owner.admit(
                    &state,
                    collection_directory(&rows, offset, limit, catalog.scanned_at),
                );
            }
            let total = rows.len();
            let definitions = rows.iter().skip(offset).take(limit);
            let sources = if definitions
                .clone()
                .any(|row| !row.expression.starts_with(aede_core::collections::PREFIX))
            {
                inspection::held_sources(&state)?
            } else {
                Default::default()
            };
            let context =
                aede_core::query::Context::new(catalog, &data, &owner.id).with_sources(&sources);
            let listen_later_selection = user::AlbumSelection::new(&data, &owner.id);
            let queued: BTreeSet<_> = data
                .listen_later
                .iter()
                .filter(|item| item.owner == owner.id)
                .map(|item| item.reference.as_str())
                .collect();
            let items = definitions
                .map(|definition| {
                    let mut row = collection_view(definition)?;
                    if let Some(summary) = collection_duration::summary(
                        &context,
                        &definition.expression,
                        &listen_later_selection,
                    ) {
                        row.duration_ms = summary.duration_ms;
                        row.release_refs = Some(summary.release_refs);
                        row.album_count = Some(summary.album_count);
                        row.track_count = Some(summary.track_count);
                        row.listen_later = summary.listen_later.map(|refs| {
                            refs.iter()
                                .all(|reference| queued.contains(reference.as_str()))
                        });
                    }
                    serde_json::to_value(row).map_err(|_| unavailable())
                })
                .collect::<Result<_, ApiError>>()?;
            owner.admit(
                &state,
                Json(CollectionsResponse {
                    page: Page::new(items, total, offset, limit, catalog.scanned_at),
                }),
            )
        })
    })
    .await
    .map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "personal_failed",
            "collections read could not finish",
        )
    })?
}

fn own_annotations(data: &UserData, catalog: &Catalog, owner: &str) -> Vec<AnnotationView> {
    let mut seen = BTreeSet::new();
    let mut rows: Vec<_> = data
        .annotations
        .iter()
        .filter(|annotation| annotation.owner == owner)
        .filter(|annotation| seen.insert(&annotation.target))
        .filter_map(|annotation| {
            let id = annotation.target.resolve(catalog)?;
            // Unique legacy references were reconciled before this read. Keep conflicts
            // in the store for reattachment, but do not publish them as separate cards.
            let kind = annotation.target.kind;
            if matches!(kind, EntityKind::Release | EntityKind::Artist)
                && EntityRef::of(catalog, kind, id)? != annotation.target
            {
                return None;
            }
            let title = crate::catalog_commands::entity_name(catalog, kind, id);
            Some(annotation_view(annotation, title))
        })
        .collect();
    rows.sort_by(|left, right| left.reference.cmp(&right.reference));
    rows
}
#[derive(Serialize)]
struct AnnotationPage {
    #[serde(flatten)]
    page: Page<AnnotationView>,
    annotation_revision: String,
}

async fn annotations(
    State(state): State<ApiState>,
    input: Result<Query<PageQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<AnnotationPage>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let (offset, limit) = page(parsed_query(input)?)?;
    if let Some(result) = indexed_annotations(&state, &owner, false, move |catalog, data, owner| {
        Ok(annotation_page(&data, catalog, owner, offset, limit))
    })
    .await?
    {
        return Ok(Json(result));
    }
    runtime::ensure_graph(&state).await?;
    spawn_personal(state.inspection_slots.clone(), move || {
        inspect_personal(&state, |catalog, data| {
            owner.recheck(&state)?;
            owner.admit(
                &state,
                Json(annotation_page(&data, catalog, &owner.id, offset, limit)),
            )
        })
    })?
    .await
    .map_err(|_| unavailable())?
}

fn annotation_page(
    data: &UserData,
    catalog: &Catalog,
    owner: &str,
    offset: usize,
    limit: usize,
) -> AnnotationPage {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let rows = own_annotations(data, catalog, owner);
    let mut revision = DefaultHasher::new();
    // A same-size edit or reattachment can change the selection within one scan.
    owner.hash(&mut revision);
    rows.hash(&mut revision);
    let total = rows.len();
    AnnotationPage {
        page: Page::new(
            rows.into_iter().skip(offset).take(limit).collect(),
            total,
            offset,
            limit,
            catalog.scanned_at,
        ),
        annotation_revision: format!("{:016x}", revision.finish()),
    }
}

async fn indexed_annotations<T: Send + 'static>(
    state: &ApiState,
    owner: &PersonalOwner,
    tracks_only: bool,
    work: impl FnOnce(&Catalog, UserData, &str) -> Result<T, ApiError> + Send + 'static,
) -> Result<Option<T>, ApiError> {
    if state.sqlite_scan.read().await.is_none() || crate::parental::supervised(state) {
        return Ok(None);
    }
    let state = state.clone();
    let owner = owner.clone();
    spawn_personal(state.inspection_slots.clone(), move || {
        let lock = StoreLock::try_read(&state.data_dir).map_err(personal_lock_failure)?;
        let data = read_annotations(&state.data_dir, &owner.id, None)?;
        let catalog = runtime::sqlite_page(&state, |reader| {
            drop(lock);
            reader
                .annotation_evidence(
                    &data,
                    &owner.id,
                    tracks_only.then_some(state.data_dir.as_path()),
                )
                .map_err(runtime::sqlite_read_failed)
        })?
        .flatten();
        let answer = catalog
            .as_ref()
            .map(|catalog| work(catalog, data, &owner.id))
            .transpose()?;
        owner.admit(&state, answer)
    })?
    .await
    .map_err(|_| unavailable())?
}

fn validate_tags(tags: &[String]) -> Result<(), ApiError> {
    if tags.len() > MAX_TAGS
        || tags
            .iter()
            .any(|tag| tag.trim().is_empty() || tag.len() > MAX_TAG_BYTES || tag.contains('\0'))
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "invalid_parameters",
            "tags must contain at most 100 nonempty values of at most 256 bytes without NUL",
        ));
    }
    let unique: BTreeSet<_> = tags.iter().map(|tag| tag.as_str()).collect();
    if unique.len() != tags.len() {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "invalid_parameters",
            "tags must not contain duplicates",
        ));
    }
    Ok(())
}

fn validate_collection_name(name: &str) -> Result<(), ApiError> {
    aede_core::collections::validate_name(name).map_err(invalid_query)
}

fn invalid_reference(message: impl Into<String>) -> ApiError {
    error(StatusCode::BAD_REQUEST, "invalid_reference", message)
}

#[cfg(test)]
#[path = "personal_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "personal_isolation_tests.rs"]
mod isolation_tests;

#[cfg(test)]
#[path = "personal_manual_tests.rs"]
mod manual_tests;

#[cfg(test)]
#[path = "personal_album_dsp_tests.rs"]
mod album_dsp_tests;
