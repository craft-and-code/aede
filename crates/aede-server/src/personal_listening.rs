//! Bounded, owner-private album completion; public catalog caches never carry this state.
use super::*;
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/album-listening", get(read))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListeningQuery {
    offset: Option<String>,
    limit: Option<String>,
    #[serde(default)]
    completed_only: bool,
}

async fn read(
    State(state): State<ApiState>,
    input: Result<Query<ListeningQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let query = parsed_query(input)?;
    let (offset, limit) = page(PageQuery {
        offset: query.offset,
        limit: query.limit,
    })?;
    if query.completed_only
        && state.sqlite_scan.read().await.is_some()
        && !crate::parental::supervised(&state)
    {
        let (for_read, for_owner) = (state.clone(), owner.clone());
        if let Some(result) = spawn_personal(state.inspection_slots.clone(), move || {
            let lock = StoreLock::try_read(&for_read.data_dir).map_err(personal_lock_failure)?;
            let data = read_personal(&for_read.data_dir)?;
            let catalog = runtime::sqlite_page(&for_read, |reader| {
                drop(lock);
                reader
                    .completed_album_evidence(&data, &for_owner.id)
                    .map_err(runtime::sqlite_read_failed)
            })?
            .flatten();
            let result = catalog
                .as_ref()
                .map(|catalog| response(catalog, &data, &for_owner.id, true, offset, limit));
            for_owner.admit(&for_read, result)
        })?
        .await
        .map_err(|_| unavailable())??
        {
            return Ok(result);
        }
    }
    runtime::ensure_graph(&state).await?;
    spawn_personal(state.inspection_slots.clone(), move || {
        inspect_personal(&state, |catalog, data| {
            owner.recheck(&state)?;
            owner.admit(
                &state,
                response(
                    catalog,
                    &data,
                    &owner.id,
                    query.completed_only,
                    offset,
                    limit,
                ),
            )
        })
    })?
    .await
    .map_err(|_| unavailable())?
}

fn response(
    catalog: &Catalog,
    data: &UserData,
    owner: &str,
    only: bool,
    offset: usize,
    limit: usize,
) -> Json<serde_json::Value> {
    let completed = aede_core::listening::completed_albums(catalog, data, owner);
    let total = if only {
        completed.len()
    } else {
        catalog.releases.len()
    };
    let items: Vec<_> = catalog.releases.iter()
        .filter(|release| !only || completed.contains(&release.id))
        .skip(offset).take(limit).filter_map(|release| {
            EntityRef::of(catalog, EntityKind::Release, release.id).map(|reference| {
                serde_json::json!({"reference":reference.to_token(),"completed":completed.contains(&release.id)})
            })
        }).collect();
    Json(serde_json::json!({"total":total,"offset":offset,"items":items}))
}
#[cfg(test)]
#[path = "personal_listening_tests.rs"]
mod tests;
