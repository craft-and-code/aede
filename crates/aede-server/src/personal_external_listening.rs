//! Client-declared external playback never becomes verified library history.
use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    kind: String,
    event_id: String,
    key: String,
    title: String,
    artist: Option<String>,
    album: Option<String>,
    started_at: u64,
    duration_ms: u64,
    #[serde(default)]
    broadcasts: Vec<String>,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/external-listening", axum::routing::post(record))
}
async fn record(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    no_query(&request)?;
    let input: Update = json_body(request).await?;
    let now = clock::now_seconds();
    spawn_personal(state.inspection_slots.clone(), move || {
        let _guard = StoreLock::try_acquire(&state.data_dir).map_err(personal_lock_failure)?;
        owner.recheck(&state)?;
        let path = user::user_path(&state.data_dir);
        let mut data = user::load(&path)
            .map_err(|_| {
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "user_unavailable",
                    "personal store could not be read",
                )
            })?
            .unwrap_or_default();
        let changed = user::external::record_update(
            &mut data,
            user::ExternalListen {
                owner: owner.id.clone(),
                kind: input.kind,
                event_id: input.event_id,
                key: input.key,
                title: input.title,
                started_at: input.started_at,
                updated_at: now,
                duration_ms: input.duration_ms,
                broadcasts: input.broadcasts,
                artist: input.artist,
                album: input.album,
            },
            now,
        )
        .map_err(|_| invalid_query("invalid or expired external listening evidence"))?;
        if changed {
            owner.recheck(&state)?;
            user::save(&data, &path).map_err(|_| {
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "store_error",
                    "external listening could not be saved",
                )
            })?;
        }
        owner.admit(
            &state,
            Json(serde_json::json!({"accepted":true,"client_declared":true})),
        )
    })?
    .await
    .map_err(|_| unavailable())?
}
#[cfg(test)]
#[path = "personal_external_listening_tests.rs"]
mod tests;
