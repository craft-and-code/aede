//! Bounded manual-member pages retain missing references and the optimistic definition revision.
use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Parameters {
    id: String,
    offset: Option<usize>,
    limit: Option<usize>,
}
pub(super) async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let input = parsed_query(input)?;
    if !user::valid_collection_id(&input.id) {
        return Err(invalid_query("Invalid collection identity."));
    }
    let (offset, limit) = page_bounds(
        input.offset.map(|v| v.to_string()).as_deref(),
        input.limit.map(|v| v.to_string()).as_deref(),
    )?;
    spawn_personal(state.inspection_slots.clone(), move || {
        let (_guard, catalog, data) = locked_personal(&state)?;
        owner.recheck(&state)?;
        let saved = data.collection_by_id(&owner.id,&input.id).ok_or_else(|| error(StatusCode::NOT_FOUND,"collection_not_found","Collection is unavailable."))?;
        let manual = aede_core::collections::ManualCollection::decode(&saved.expression).map_err(invalid_query)?;
        let items = manual.tracks.iter().skip(offset).take(limit).map(|reference| {
            let track = reference.resolve(&catalog).and_then(|id|catalog.track(id));
            serde_json::json!({"reference":reference.to_token(),"title":track.map(|t|t.title.as_str()),"available":track.is_some(),"detail":track.and_then(|t|t.release_id).and_then(|id|catalog.release(id)).map(|r|r.title.as_str()).unwrap_or(&reference.key)})
        }).collect::<Vec<_>>();
        owner.admit(&state,Json(serde_json::json!({"id":saved.id,"revision":saved.revision(),"total":manual.tracks.len(),"offset":offset,"limit":limit,"items":items})))
    })?.await.map_err(|_|unavailable())?
}
