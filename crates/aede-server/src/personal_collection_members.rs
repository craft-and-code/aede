//! Bounded manual-member pages retain missing references and the optimistic definition revision.
use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Parameters {
    id: String,
    offset: Option<usize>,
    limit: Option<usize>,
    kind: Option<String>,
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
    let radios_only = match input.kind.as_deref() {
        None => false,
        Some("radio") => true,
        _ => return Err(invalid_query("Member kind must be radio or absent.")),
    };
    let (offset, limit) = page_bounds(
        input.offset.map(|v| v.to_string()).as_deref(),
        input.limit.map(|v| v.to_string()).as_deref(),
    )?;
    let (for_read, for_owner, id) = (state.clone(), owner.clone(), input.id.clone());
    if let Some(reply) = spawn_personal(state.inspection_slots.clone(), move || {
        let lock = StoreLock::try_read(&for_read.data_dir).map_err(personal_lock_failure)?;
        let data = read_personal(&for_read.data_dir)?;
        let saved = data
            .collection_by_id(&for_owner.id, &id)
            .ok_or_else(collection_unavailable)?;
        let manual = aede_core::collections::ManualCollection::decode(&saved.expression)
            .map_err(invalid_query)?;
        if radios_only {
            return for_owner.admit(
                &for_read,
                Some(project(
                    saved,
                    &manual,
                    &Catalog::default(),
                    true,
                    offset,
                    limit,
                )),
            );
        }
        runtime::sqlite_page(&for_read, |reader| {
            drop(lock);
            let tracks = manual.tracks.iter().skip(offset).take(limit);
            let catalog = reader
                .collection_member_evidence(tracks)
                .map_err(runtime::sqlite_read_failed)?;
            for_owner.admit(
                &for_read,
                project(saved, &manual, &catalog, false, offset, limit),
            )
        })
    })?
    .await
    .map_err(|_| unavailable())??
    {
        return Ok(reply);
    }
    runtime::ensure_graph(&state).await?;
    spawn_personal(state.inspection_slots.clone(), move || {
        inspect_personal(&state, |catalog, data| {
            owner.recheck(&state)?;
            let saved = data
                .collection_by_id(&owner.id, &input.id)
                .ok_or_else(collection_unavailable)?;
            let manual = aede_core::collections::ManualCollection::decode(&saved.expression)
                .map_err(invalid_query)?;
            owner.admit(
                &state,
                project(saved, &manual, catalog, false, offset, limit),
            )
        })
    })?
    .await
    .map_err(|_| unavailable())?
}

fn project(
    saved: &user::Collection,
    manual: &aede_core::collections::ManualCollection,
    catalog: &Catalog,
    radios_only: bool,
    offset: usize,
    limit: usize,
) -> Json<serde_json::Value> {
    let track_count = if radios_only { 0 } else { manual.tracks.len() };
    let tracks = manual
        .tracks
        .iter()
        .skip(offset)
        .take(limit.min(track_count.saturating_sub(offset)));
    let musical = tracks.map(|reference| {
            let track = reference.resolve(catalog).and_then(|id|catalog.track(id));
            let release = track.and_then(|t|t.release_id).and_then(|id|EntityRef::of(catalog,EntityKind::Release,id)).map(|r|r.to_token());
            serde_json::json!({"reference":reference.to_token(),"title":track.map(|t|t.title.as_str()),"available":track.is_some(),"release":release,"detail":track.and_then(|t|t.release_id).and_then(|id|catalog.release(id)).map(|r|r.title.as_str()).unwrap_or(&reference.key)})
    });
    let stations = manual.radios.values().skip(offset.saturating_sub(track_count)).map(|station| serde_json::json!({"reference":format!("radio:{}",station.uuid),"title":station.name,"available":true,"detail":station.country,"radio":station}));
    let items = musical.chain(stations).take(limit).collect::<Vec<_>>();
    Json(
        serde_json::json!({"id":saved.id,"revision":saved.revision(),"total":track_count + manual.radios.len(),"offset":offset,"limit":limit,"items":items}),
    )
}
