//! Authenticated filesystem metadata and catalogue-backed selections, never arbitrary paths.
use super::*;
use aede_core::folders;
use serde_json::{Value, json};
#[path = "personal_artist_images.rs"]
mod artist_images;
#[path = "personal_folder_content.rs"]
mod content;
pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/me/v1/folders", get(read))
        .route("/api/me/v1/folders/playback", axum::routing::post(playback))
        .merge(content::routes())
        .merge(artist_images::routes())
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters {
    id: Option<String>,
    cursor: Option<String>,
    resolve: Option<bool>,
    #[serde(rename = "ref")]
    reference: Option<String>,
}
fn failure(e: folders::Error) -> ApiError {
    let status = match e {
        folders::Error::Invalid => StatusCode::BAD_REQUEST,
        folders::Error::Changed => StatusCode::CONFLICT,
        folders::Error::Limit => StatusCode::PAYLOAD_TOO_LARGE,
        folders::Error::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        folders::Error::Denied => StatusCode::FORBIDDEN,
    };
    let code = if e == folders::Error::Denied {
        "library_folder_denied"
    } else {
        "library_folders"
    };
    error(status, code, e.to_string())
}
fn capture(state: &ApiState) -> Result<(m3u::files::Scope, folders::Scope), ApiError> {
    let scope = m3u::files::Scope::capture(state)?;
    let mut excluded = scope.excluded.clone();
    let private = std::path::absolute(&state.data_dir).map_err(|_| unavailable())?;
    excluded.push(private.to_str().ok_or_else(unavailable)?.to_owned());
    let folders = folders::Scope::new(&scope.roots, &excluded).map_err(failure)?;
    Ok((scope, folders))
}
async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let query = parsed_query(input)?;
    spawn_personal(state.inspection_slots.clone(), move || {
        let (scope, folders) = capture(&state)?;
        let value = match query.id {
            None if query.reference.is_some() => {
                let reference = query.reference.as_deref().unwrap_or_default();
                if query.cursor.is_some() || query.resolve.is_some() {
                    return Err(invalid_query("a track location takes no other parameter"));
                }
                track_location(&state, &scope, &folders, reference)?
            }
            _ if query.reference.is_some() => {
                return Err(invalid_query("select a track or a folder entry, not both"));
            }
            None if query.cursor.is_none() && query.resolve.is_none() => {
                json!({"roots":folders.roots()})
            }
            Some(id) if query.resolve == Some(true) && query.cursor.is_none() => {
                let target = folders.resolve(&id).map_err(failure)?;
                json!({"id":id,"path":target.path,"root":target.root,"directory":target.directory})
            }
            Some(id) if query.resolve.is_none() => serde_json::to_value(
                folders
                    .list(&id, query.cursor.as_deref())
                    .map_err(failure)?,
            )
            .map_err(|_| unavailable())?,
            _ => return Err(invalid_query("invalid folder operation")),
        };
        folders.confirm().map_err(failure)?;
        scope.confirm(&state, &owner)?;
        owner.admit(&state, Json(value))
    })?
    .await
    .map_err(|_| unavailable())?
}
/// Name a track's current file by its opaque selector. The path itself stays on the server.
fn track_location(
    state: &ApiState,
    scope: &m3u::files::Scope,
    folders: &folders::Scope,
    reference: &str,
) -> Result<Value, ApiError> {
    let reference = EntityRef::parse_token(reference)
        .filter(|reference| reference.kind == EntityKind::Track)
        .ok_or_else(|| invalid_query("select a track reference"))?;
    let missing = || {
        error(
            StatusCode::NOT_FOUND,
            "library_file_missing",
            "the track's file is no longer at its scanned location; scan the library",
        )
    };
    let id = runtime::track_source(state, &reference, |catalog| {
        if catalog.roots != scope.roots || catalog.scanned_at != scope.scanned_at {
            return Err(failure(folders::Error::Changed));
        }
        let file = reference
            .resolve(catalog)
            .and_then(|id| catalog.track(id))
            .and_then(|track| catalog.file(track.file_id))
            .ok_or_else(missing)?;
        folders
            .selector_for_path(Path::new(&file.path))
            .map_err(failure)?
            .map(|(id, _)| id)
            .ok_or_else(missing)
    })?;
    if !folders.contains_file(&id).map_err(failure)? {
        return Err(missing());
    }
    Ok(json!({"id":id,"directory":false}))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    ids: Vec<String>,
}
async fn playback(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    no_query(&request)?;
    let owner = PersonalOwner::from_request(&state, &request)?;
    let selection: Selection = json_body(request).await?;
    if selection.ids.is_empty() || selection.ids.len() > 200 {
        return Err(invalid_query("select 1 through 200 folder entries"));
    }
    let permit = inspection::playback_read_slot(&state)
        .await
        .map_err(|_| personal_busy())?;
    spawn_personal_admitted(permit, move || {
        let (scope, folders) = capture(&state)?;
        let targets = selection
            .ids
            .iter()
            .map(|id| folders.resolve(id).map_err(failure))
            .collect::<Result<Vec<_>, _>>()?;
        let (_user_lock, catalog, data) = locked_personal_read(&state)?;
        let catalog = &catalog;
        if catalog.roots != scope.roots || catalog.scanned_at != scope.scanned_at {
            return Err(failure(folders::Error::Changed));
        }
        let policy = user::AlbumSelection::new(&data, &owner.id);
        let started = std::time::Instant::now();
        let mut selected = Vec::new();
        let mut seen = BTreeSet::new();
        for target in &targets {
            let mut tracks = Vec::new();
            for track in &catalog.tracks {
                if started.elapsed() > Duration::from_secs(3) {
                    return Err(failure(folders::Error::Limit));
                }
                let Some(file) = catalog.file(track.file_id) else {
                    continue;
                };
                let Some((selector, path)) = folders
                    .selector_for_path(Path::new(&file.path))
                    .map_err(failure)?
                else {
                    continue;
                };
                let included = if target.directory {
                    path.starts_with(&target.path)
                        && EntityRef::of(catalog, EntityKind::Track, track.id)
                            .is_some_and(|r| policy.includes(&r, None))
                } else {
                    path == target.path
                };
                if included {
                    folders.resolve(&selector).map_err(failure)?;
                    tracks.push((file.path.clone(), track.id));
                    if tracks.len() > 4096 {
                        return Err(failure(folders::Error::Limit));
                    }
                }
            }
            tracks.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            if tracks.is_empty() {
                return Err(invalid_query(
                    "no indexed tracks in the selected folder entry",
                ));
            }
            for (_, id) in tracks {
                if seen.insert(id) {
                    selected.push(crate::presentation::playback_track_row(catalog, id)?);
                }
                if selected.len() > 4096 {
                    return Err(invalid_query("folder selection exceeds 4096 tracks"));
                }
            }
        }
        let scanned_at = catalog.scanned_at;

        for (id, target) in selection.ids.iter().zip(targets) {
            let current = folders.resolve(id).map_err(failure)?;
            if current.path != target.path || current.directory != target.directory {
                return Err(failure(folders::Error::Changed));
            }
        }
        scope.confirm(&state, &owner)?;
        owner.admit(
            &state,
            Json(json!({"items":selected,"scanned_at":scanned_at})),
        )
    })
    .await
    .map_err(|_| unavailable())?
}

#[cfg(test)]
#[path = "personal_folders_tests.rs"]
mod tests;
