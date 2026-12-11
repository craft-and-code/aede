//! Authenticated opt-in file mutation. No CLI, bootstrap bearer or MCP can bypass principal approval.
use super::*;
use aede_core::{
    accounts,
    tag_edit::{self, Fields},
};
use serde_json::{Value, json};
#[path = "file_tags_cache.rs"]
mod cache;
#[cfg(feature = "fetch")]
#[path = "file_tags_identify.rs"]
mod identify;
#[cfg(feature = "fetch")]
#[path = "file_tags_musicbrainz.rs"]
pub(crate) mod musicbrainz;
#[path = "file_tags_pictures.rs"]
mod pictures;
#[cfg(test)]
#[path = "file_tags_tests.rs"]
mod tests;
#[path = "file_tags_video.rs"]
mod video;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    references: Vec<String>,
    #[serde(default)]
    cached: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    reference: String,
    revision: String,
    fields: Fields,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    #[serde(deserialize_with = "jobs::objects")]
    changes: Vec<Change>,
    confirmed: bool,
    approval_password: Option<String>,
}
pub(super) fn routes() -> Router<ApiState> {
    let routes = Router::new()
        .route("/api/admin/v1/file-tags/read", post(read))
        .route("/api/admin/v1/file-tags/pictures", post(pictures::read))
        .route("/api/admin/v1/file-tags/write", post(write));
    #[cfg(feature = "fetch")]
    let routes = routes
        .merge(musicbrainz::routes())
        .merge(identify::routes());
    routes
}
fn denied(message: impl Into<String>) -> ApiError {
    error(StatusCode::BAD_REQUEST, "file_tags_refused", message)
}
fn access(state: &ApiState, request: &Request) -> Result<auth::SocketIdentity, ApiError> {
    require_admin(state, request)?;
    personal::no_query(request)?;
    let principal = auth::request_principal(request)?;
    if principal.role != accounts::Role::Administrator {
        return Err(auth::unauthorized());
    }
    Ok(auth::SocketIdentity {
        session: Some(principal),
        administrative: false,
    })
}
fn catalog(state: &ApiState) -> Result<Catalog, ApiError> {
    store::load(&store::catalog_path(&state.data_dir))
        .map_err(|_| denied("catalogue unavailable"))?
        .ok_or_else(unavailable)
}
fn selected(catalog: &Catalog, reference: &str) -> Result<PathBuf, ApiError> {
    if reference.starts_with("video:") {
        return video::selected(catalog, reference).map(|(_, path)| path);
    }
    let reference = EntityRef::parse_token(reference)
        .filter(|r| r.kind == EntityKind::Track && r.key.len() <= 8192)
        .ok_or_else(|| denied("select exact catalogue tracks"))?;
    let id = reference
        .resolve(catalog)
        .ok_or_else(|| denied("track no longer exists"))?;
    let track = catalog
        .track(id)
        .ok_or_else(|| denied("track unavailable"))?;
    if track.image_member.is_some()
        || track.sacd.is_some()
        || catalog
            .tracks
            .iter()
            .filter(|t| t.file_id == track.file_id)
            .count()
            != 1
    {
        return Err(denied(
            "image members and shared audio sources cannot be edited",
        ));
    }
    let path = PathBuf::from(
        &catalog
            .file(track.file_id)
            .ok_or_else(|| denied("file unavailable"))?
            .path,
    );
    if !catalog
        .roots
        .iter()
        .any(|root| path.starts_with(Path::new(root)) && path != Path::new(root))
    {
        return Err(denied("file is outside watched roots"));
    }
    Ok(path)
}
async fn read(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let identity = access(&state, &request)?;
    let (_, bytes) = jobs::administrative_body(&state, request, 1024 * 1024).await?;
    let input: Read = jobs::decode(&bytes)?;
    if input.references.is_empty() || input.references.len() > 256 {
        return Err(denied("select 1 to 256 files"));
    }
    let permit = state
        .inspection_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| auth::busy())?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        auth::confirm_access(&state, &identity)?;
        let catalog = catalog(&state)?;
        let mut rows = Vec::new();
        let mut errors = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for reference in input.references {
            match read_file(&catalog, &reference, &mut seen, input.cached) {
                Ok(Some(row)) => rows.push(row),
                Ok(None) => {}
                Err(failure) => {
                    errors.push(json!({"reference":reference,"message":failure.message}))
                }
            }
        }
        auth::confirm_access(&state, &identity)?;
        let requires_approval = identity
            .session
            .as_ref()
            .is_none_or(|p| p.owner != accounts::LOCAL_OWNER);
        Ok(Json(
            json!({"items":rows,"errors":errors,"requires_approval":requires_approval}),
        ))
    })
    .await
    .map_err(|_| denied("tag reader unavailable"))?
}
fn read_file(
    catalog: &Catalog,
    reference: &str,
    seen: &mut std::collections::BTreeSet<PathBuf>,
    cached: bool,
) -> Result<Option<Value>, ApiError> {
    let path = selected(catalog, reference)?;
    if !seen.insert(path.clone()) {
        return Ok(None);
    }
    if reference.starts_with("video:") {
        return video::read(catalog, reference, &path, cached).map(Some);
    }
    if cached {
        return cache::read(catalog, reference).map(Some);
    }
    let snapshot = tag_edit::read(&path).map_err(denied)?;
    let cover = EntityRef::parse_token(reference)
        .and_then(|r| r.resolve(catalog))
        .and_then(|id| catalog.track(id))
        .and_then(|track| track.release_id)
        .and_then(|id| EntityRef::of(catalog, EntityKind::Release, id))
        .map(|r| r.to_token());
    Ok(Some(json!({
        "reference":reference,
        "file_name":path.file_name().and_then(|name|name.to_str()).unwrap_or(""),
        "cover_reference":cover,
        "snapshot":snapshot,
    })))
}

async fn write(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let identity = access(&state, &request)?;
    let (_, bytes) = jobs::administrative_body(&state, request, 1024 * 1024).await?;
    let input: Write = jobs::decode(&bytes)?;
    if !input.confirmed
        || input.changes.is_empty()
        || input.changes.len() > 256
        || input
            .approval_password
            .as_ref()
            .is_some_and(|p| p.len() > accounts::MAX_PASSWORD_BYTES)
    {
        return Err(denied("review and confirm 1 to 256 file changes"));
    }
    let owner = identity
        .session
        .as_ref()
        .ok_or_else(auth::unauthorized)?
        .owner
        .clone();
    let accounts = auth::load_accounts(&state)?.ok_or_else(auth::unauthorized)?;
    let primary = accounts
        .all()
        .iter()
        .find(|a| {
            a.id == accounts::LOCAL_OWNER && a.enabled && a.role == accounts::Role::Administrator
        })
        .ok_or_else(auth::unauthorized)?
        .username
        .clone();
    if owner != accounts::LOCAL_OWNER {
        auth::take_attempt(&state, &format!("file-tags:{primary}"))?;
    }
    let permit = state
        .auth
        .password_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| auth::busy())?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if owner != accounts::LOCAL_OWNER
            && accounts
                .authenticate(&primary, input.approval_password.as_deref().unwrap_or(""))
                .is_none()
        {
            return Err(error(
                StatusCode::FORBIDDEN,
                "file_tags_approval_required",
                "primary administrator approval is required",
            ));
        }
        drop(_permit);
        let _lock =
            StoreLock::try_acquire(&state.data_dir).map_err(|_| denied("library is busy"))?;
        let confirm = || {
            auth::confirm_access(&state, &identity)?;
            let current = auth::load_accounts(&state)?.ok_or_else(auth::unauthorized)?;
            let original = accounts.find(&primary).ok_or_else(auth::unauthorized)?;
            let principal = current
                .session_account(&original.id, accounts.epoch(), original.revision())
                .ok_or_else(auth::unauthorized)?;
            if principal.role != accounts::Role::Administrator {
                return Err(auth::unauthorized());
            }
            Ok(())
        };
        confirm()?;
        let catalog = catalog(&state)?;
        let mut staged = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for change in input.changes {
            confirm()?;
            let path = selected(&catalog, &change.reference)?;
            if !seen.insert(path.clone()) {
                return Err(denied("duplicate file in batch"));
            }
            let prepared =
                tag_edit::Prepared::new(&path, &change.revision, &change.fields).map_err(denied)?;
            staged.push((change.reference, prepared));
        }
        let backup = state.data_dir.join("original-tag-files");
        let mut items = Vec::new();
        for (reference, prepared) in staged {
            match prepared.publish(&backup, || {
                confirm().map_err(|_| "account or approval changed".into())
            }) {
                Ok(snapshot) => items.push(json!({"reference":reference,"snapshot":snapshot})),
                Err(message) => {
                    return Ok(Json(
                        json!({"items":items,"error":message,"rescan_required":true}),
                    ));
                }
            }
        }
        Ok(Json(json!({"items":items,"rescan_required":true})))
    })
    .await
    .map_err(|_| denied("tag writer unavailable"))?
}
