//! Private idempotent listen-later updates; artist expansion and progress belong to the core.
use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    reference: String,
    selected: bool,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/listen-later", get(read).post(write))
}
async fn read(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    no_query(&request)?;
    empty_body(&body(request).await?)?;
    spawn_personal(state.inspection_slots.clone(), move || {
        let (_lock, catalog, data) = locked_personal(&state)?;
        owner.recheck(&state)?;
        owner.admit(
            &state,
            Json(aede_core::listen_later::project(&catalog, &data, &owner.id)),
        )
    })?
    .await
    .map_err(|_| unavailable())?
}
async fn write(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    no_query(&request)?;
    let update: Update = json_body(request).await?;
    let target = EntityRef::parse_token(&update.reference)
        .ok_or_else(|| invalid_reference("invalid listen-later reference"))?;
    let directory = state.data_dir.clone();
    spawn_personal(state.inspection_slots.clone(), move || {
        locked_update(&directory, &state, &owner, |catalog, data| {
            let target = if update.selected {
                canonical_target(catalog, &target)?
            } else {
                target
            };
            aede_core::listen_later::set(
                catalog,
                data,
                &owner.id,
                &target,
                update.selected,
                clock::now_nanoseconds(),
            )
            .map_err(invalid_query)?;
            Ok(Json(aede_core::listen_later::project(
                catalog, data, &owner.id,
            )))
        })
    })?
    .await
    .map_err(|_| unavailable())?
}
#[cfg(test)]
#[path = "personal_listen_later_tests.rs"]
mod tests;
