//! Bounded owner-private Home statistics, shared with CLI/other hosts through the core.
use super::*;
use aede_core::home_statistics::{self, Options};

pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/home-statistics", get(read))
}

async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Options>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let options = parsed_query(input)?;
    if !options.valid() {
        return Err(invalid_query("invalid home statistics options"));
    }
    spawn_personal(state.inspection_slots.clone(), move || {
        let (_guard, catalog, data) = locked_personal(&state)?;
        owner.recheck(&state)?;
        let accounts = auth::load_accounts(&state)?.ok_or_else(auth::unauthorized)?;
        let created = accounts
            .all()
            .iter()
            .find(|account| account.id == owner.id)
            .map(|account| account.created_at)
            .filter(|at| *at > 0);
        let report = home_statistics::report(
            &catalog,
            &data,
            &owner.id,
            created,
            clock::now_seconds(),
            options,
        )
        .map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "statistics_unavailable",
                "personal statistics could not be represented",
            )
        })?;
        owner.admit(&state, Json(report))
    })?
    .await
    .map_err(|_| unavailable())?
}

#[cfg(test)]
#[path = "personal_home_statistics_tests.rs"]
mod tests;
