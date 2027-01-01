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
fn stamp(value: impl Hash) -> String {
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
fn revision(data: &UserData, prepared: &UserData, owner: &str, document_revision: &str) -> String {
    // Foreign records matter only if they change the IDs assigned to this import.
    let collections: Vec<_> = prepared
        .collections
        .iter()
        .filter(|row| row.owner == owner)
        .map(|row| row.id.as_str())
        .collect();
    let playlists: Vec<_> = prepared
        .playlists
        .iter()
        .filter(|row| row.owner == owner)
        .map(|row| row.id.as_str())
        .collect();
    let relinks: Vec<_> = prepared
        .relinks
        .iter()
        .filter(|row| row.owner == owner)
        .map(|row| row.id)
        .collect();
    stamp((
        document_revision,
        owner,
        user::to_json(&account_backup::for_owner(data, owner)).to_string_compact(),
        collections,
        playlists,
        relinks,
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
    empty_body(&body(request).await?)?;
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
        aede_transfers::UPLOAD_TIMEOUT,
        axum::body::to_bytes(request.into_body(), aede_transfers::MAX_ENVELOPE),
    )
    .await
    .map_err(|_| refused())?
    .map_err(|_| refused())?;
    spawn_personal_admitted(permit, move || {
        owner.recheck(&state)?;
        let input: Upload = jobs::decode(&bytes).map_err(|_| refused())?;
        drop(bytes);
        let Kind::Account = input.kind;
        if input.document.len() > account_backup::MAX_BYTES || input.preserve_local_admin {
            return Err(refused());
        }
        let document_revision = stamp(&input.document);
        let document = aede_core::json::parse_unique_keys(&input.document).map_err(|_| refused())?;
        let archive = account_backup::from_json(&document).map_err(|_| refused())?;
        drop(document);
        let _guard = if input.apply {
            StoreLock::try_acquire(&state.data_dir)
        } else {
            StoreLock::try_read(&state.data_dir)
        }.map_err(personal_lock_failure)?;
        owner.recheck(&state)?;
        let current = read_personal(&state.data_dir)?;
        let summary = serde_json::json!({"personal":"replace", "made_at":archive.made_at(),
            "annotations":archive.personal().annotations.len(), "playlists":archive.personal().playlists.len(),
            "collections":archive.personal().collections.len(), "physical_items":archive.personal().physical_items.len(),
            "photos":archive.photo_count()});
        let (prepared, photos) = account_backup::prepare(&current, archive, &owner.id, &state.data_dir).map_err(|_| refused())?;
        let revision = revision(&current, &prepared, &owner.id, &document_revision);
        if input.apply {
            if !aede_transfers::matches_preview(input.revision.as_deref(), input.document_revision.as_deref(), &revision, &document_revision) {
                return Err(error(StatusCode::CONFLICT, "account_backup_changed", "personal data changed; review this backup again"));
            }
            let _maintenance = state.jobs.reserve_maintenance()?;
            let _audio = state.playback_slots.clone().try_acquire_many_owned(MAX_PLAYBACKS as u32)
                .map_err(|_| error(StatusCode::CONFLICT, "library_restore_busy", "stop playback before restoring"))?;
            owner.recheck(&state)?;
            let replacement = account_backup::stage_replacement(&state.data_dir, &prepared)
                .map_err(|_| storage())?;
            owner.recheck(&state)?;
            aede_core::physical::assets::restore(&state.data_dir, &photos).map_err(|_| storage())?;
            owner.recheck(&state)?;
            replacement.publish().map_err(|_| storage())?;
        }
        owner.admit(&state, Json(serde_json::json!({"revision":revision, "document_revision":document_revision,
            "summary":summary, "applied":input.apply, "reconnect_required":false})))
    }).await.map_err(|_| storage())?
}

#[cfg(test)]
#[path = "personal_backup_tests.rs"]
mod tests;
