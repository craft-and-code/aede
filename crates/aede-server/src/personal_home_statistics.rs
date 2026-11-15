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
    if state.sqlite_scan.read().await.is_some() && !crate::parental::supervised(&state) {
        let slot = inspection::playback_slot(&state, state.inspection_slots.clone())
            .await
            .map_err(|_| personal_busy())?;
        let (for_read, for_owner, selected) = (state.clone(), owner.clone(), options.clone());
        if let Some(report) =
            spawn_personal_admitted(slot, move || read_indexed(&for_read, &for_owner, selected))
                .await
                .map_err(|_| unavailable())??
        {
            return Ok(report);
        }
    }
    runtime::ensure_graph(&state).await?;
    let slot = inspection::playback_slot(&state, state.inspection_slots.clone())
        .await
        .map_err(|_| personal_busy())?;
    spawn_personal_admitted(slot, move || {
        inspect_personal(&state, |catalog, data| {
            owner.recheck(&state)?;
            owner.admit(&state, report(&state, catalog, &data, &owner.id, options)?)
        })
    })
    .await
    .map_err(|_| unavailable())?
}

fn read_indexed(
    state: &ApiState,
    owner: &PersonalOwner,
    options: Options,
) -> Result<Option<Json<serde_json::Value>>, ApiError> {
    let Some((catalog, data)) = ({
        let lock = StoreLock::try_read(&state.data_dir).map_err(personal_lock_failure)?;
        let data = read_personal(&state.data_dir)?;
        let catalog = runtime::sqlite_page(state, |reader| {
            // The SQLite read transaction already pins the matching publication.
            // Do not keep the catalogue lock while building the report evidence.
            drop(lock);
            reader
                .home_statistics_evidence(&data, &owner.id)
                .map_err(runtime::sqlite_read_failed)
        })?
        .flatten();
        catalog.map(|catalog| (catalog, data))
    }) else {
        return Ok(None);
    };
    owner.recheck(state)?;
    let answer = report(state, &catalog, &data, &owner.id, options)?;
    owner.admit(state, Some(answer))
}

fn report(
    state: &ApiState,
    catalog: &Catalog,
    data: &UserData,
    owner: &str,
    options: Options,
) -> Result<Json<serde_json::Value>, ApiError> {
    let accounts = auth::load_accounts(state)?.ok_or_else(auth::unauthorized)?;
    let created = accounts
        .all()
        .iter()
        .find(|account| account.id == owner)
        .map(|account| account.created_at)
        .filter(|at| *at > 0);
    home_statistics::report(catalog, data, owner, created, clock::now_seconds(), options)
        .map(Json)
        .map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "statistics_unavailable",
                "personal statistics could not be represented",
            )
        })
}

#[cfg(test)]
#[path = "personal_home_statistics_tests.rs"]
mod tests;
