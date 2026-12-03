//! Personal snapshots use the authenticated owner, never an owner supplied by a document.
use super::*;
use aede_core::account_backup;
use std::hash::{Hash, Hasher};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Account,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    kind: Kind,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    kind: Kind,
    document: String,
    #[serde(default)]
    apply: bool,
    revision: Option<String>,
    document_revision: Option<String>,
    #[serde(default)]
    preserve_local_admin: bool,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/backup", get(export).post(import))
}
fn stamp(value: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}
fn storage() -> ApiError {
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "account_backup_unavailable",
        "personal backup data could not be read or saved",
    )
}
fn refused() -> ApiError {
    error(
        StatusCode::BAD_REQUEST,
        "account_backup_refused",
        "invalid personal account backup",
    )
}
fn revision(data: &UserData, owner: &str) -> String {
    stamp(&format!(
        "{owner}:{}",
        user::to_json(&account_backup::for_owner(data, owner)).to_string_compact()
    ))
}
async fn export(
    State(state): State<ApiState>,
    input: Result<Query<Selection>, QueryRejection>,
    request: Request,
) -> Result<impl IntoResponse, ApiError> {
    let Selection {
        kind: Kind::Account,
    } = parsed_query(input)?;
    let owner = PersonalOwner::from_request(&state, &request)?;
    let result = spawn_personal(state.inspection_slots.clone(), move || {
        let _guard = StoreLock::try_read(&state.data_dir).map_err(personal_lock_failure)?;
        owner.recheck(&state)?;
        let archive = account_backup::capture(&state.data_dir, &owner.id).map_err(|_| storage())?;
        let document = account_backup::to_json(&archive).to_string_compact();
        if document.len() > account_backup::MAX_BYTES {
            return Err(refused());
        }
        owner.admit(
            &state,
            serde_json::json!({"filename":"aede-account.json", "document":document}),
        )
    })?
    .await
    .map_err(|_| storage())??;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(result)))
}
async fn import(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    no_query(&request)?;
    // Admission precedes the large body, so ordinary accounts cannot buffer unlimited archives.
    let permit = state
        .inspection_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| personal_busy())?;
    let bytes = tokio::time::timeout(
        Duration::from_secs(30),
        axum::body::to_bytes(request.into_body(), 2 * account_backup::MAX_BYTES + 1024),
    )
    .await
    .map_err(|_| refused())?
    .map_err(|_| refused())?;
    let input: Upload = jobs::decode(&bytes).map_err(|_| refused())?;
    let Kind::Account = input.kind;
    if input.document.len() > account_backup::MAX_BYTES || input.preserve_local_admin {
        return Err(refused());
    }
    spawn_personal_admitted(permit, move || {
        let _guard = StoreLock::try_acquire(&state.data_dir).map_err(personal_lock_failure)?;
        owner.recheck(&state)?;
        let current = read_personal(&state.data_dir)?;
        let revision = revision(&current, &owner.id);
        let document_revision = stamp(&input.document);
        let archive = account_backup::from_json(&aede_core::json::parse(&input.document).map_err(|_| refused())?)
            .map_err(|_| refused())?;
        let summary = serde_json::json!({"personal":"replace", "made_at":archive.made_at(),
            "annotations":archive.personal().annotations.len(), "playlists":archive.personal().playlists.len(),
            "collections":archive.personal().collections.len(), "physical_items":archive.personal().physical_items.len(),
            "photos":archive.photo_count()});
        let (prepared, photos) = account_backup::prepare(&current, archive, &owner.id, &state.data_dir).map_err(|_| refused())?;
        if input.apply {
            if input.revision.as_deref() != Some(&revision) || input.document_revision.as_deref() != Some(&document_revision) {
                return Err(error(StatusCode::CONFLICT, "account_backup_changed", "personal data changed; review this backup again"));
            }
            let _maintenance = state.jobs.reserve_maintenance()?;
            let _audio = state.playback_slots.clone().try_acquire_many_owned(MAX_PLAYBACKS as u32)
                .map_err(|_| error(StatusCode::CONFLICT, "library_restore_busy", "stop playback before restoring"))?;
            owner.recheck(&state)?;
            aede_core::physical::assets::restore(&state.data_dir, &photos).map_err(|_| storage())?;
            owner.recheck(&state)?;
            user::save(&prepared, &user::user_path(&state.data_dir)).map_err(|_| storage())?;
        }
        owner.admit(&state, Json(serde_json::json!({"revision":revision, "document_revision":document_revision,
            "summary":summary, "applied":input.apply, "reconnect_required":false})))
    }).await.map_err(|_| storage())?
}

#[cfg(test)]
#[path = "personal_backup_tests.rs"]
mod tests;
