//! Private idempotent listen-later updates; artist expansion and progress belong to the core.
use super::*;
#[derive(Deserialize)]
#[serde(untagged)]
enum Mutation {
    Clear(Clear),
    Select(Update),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Clear {
    clear: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    reference: Option<String>,
    collection_id: Option<String>,
    revision: Option<String>,
    selected: bool,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/listen-later", get(read).post(write))
}
fn clear_pending(
    state: &ApiState,
    owner: &PersonalOwner,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _guard = StoreLock::try_acquire(&state.data_dir).map_err(personal_lock_failure)?;
    owner.recheck(state)?;
    let mut data = read_personal(&state.data_dir)?;
    let changed = data.listen_later.clear_pending_for(&owner.id);
    let result = owner.admit(
        state,
        Json(aede_core::listen_later::project(
            &Catalog::default(),
            &data,
            &owner.id,
        )),
    )?;
    if changed {
        user::save(&data, &user::user_path(&state.data_dir)).map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_error",
                "listen-later list could not be cleared",
            )
        })?;
    }
    Ok(result)
}
async fn read(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    no_query(&request)?;
    empty_body(&body(request).await?)?;
    let for_read = state.clone();
    let owner_id = owner.id.clone();
    let indexed = spawn_personal(state.inspection_slots.clone(), move || {
        let guard = StoreLock::try_read(&for_read.data_dir).map_err(personal_lock_failure)?;
        let data = read_personal(&for_read.data_dir)?;
        let references: Vec<_> = data
            .listen_later
            .iter()
            .filter(|row| row.owner == owner_id)
            .filter_map(|row| EntityRef::parse_token(&row.reference))
            .collect();
        if references.is_empty() {
            return Ok(Some(aede_core::listen_later::project(
                &Catalog::default(),
                &data,
                &owner_id,
            )));
        }
        Ok(runtime::sqlite_page(&for_read, |reader| {
            // The transaction pins the matching catalogue publication.
            drop(guard);
            let omissions = UserData {
                annotations: data
                    .annotations
                    .iter()
                    .filter(|row| {
                        row.owner == owner_id
                            && row.target.kind == EntityKind::Track
                            && row.album_hidden
                    })
                    .cloned()
                    .collect(),
                track_identities: data.track_identities.clone(),
                ..Default::default()
            };
            // Legacy omissions require the full catalogue's ambiguity and conflict checks.
            if !omissions.annotations.is_empty()
                && reader
                    .annotation_evidence(&omissions, &owner_id, None)
                    .map_err(runtime::sqlite_read_failed)?
                    .is_none()
            {
                return Ok(None);
            }
            reader
                .listen_later_projection(&references, &data, &owner_id)
                .map(Some)
                .map_err(runtime::sqlite_read_failed)
        })?
        .flatten())
    })?
    .await
    .map_err(|_| unavailable())??;
    if let Some(result) = indexed {
        // Routing revalidates account and policy before publishing private reads.
        return Ok(Json(result));
    }
    runtime::ensure_graph(&state).await?;
    spawn_personal(state.inspection_slots.clone(), move || {
        inspect_personal(&state, |catalog, data| {
            owner.recheck(&state)?;
            owner.admit(
                &state,
                Json(aede_core::listen_later::project(catalog, &data, &owner.id)),
            )
        })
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
    let update = match json_body(request).await? {
        Mutation::Select(update) => update,
        Mutation::Clear(Clear { clear: true }) => {
            return spawn_personal(state.inspection_slots.clone(), move || {
                clear_pending(&state, &owner)
            })?
            .await
            .map_err(|_| unavailable())?;
        }
        Mutation::Clear(Clear { clear: false }) => {
            return Err(invalid_query("clear must be true"));
        }
    };
    let target = match (&update.reference, &update.collection_id, &update.revision) {
        (Some(reference), None, None) => Some(
            EntityRef::parse_token(reference)
                .ok_or_else(|| invalid_reference("invalid listen-later reference"))?,
        ),
        (None, Some(id), Some(revision))
            if user::valid_collection_id(id)
                && revision.len() == 32
                && revision.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
        {
            None
        }
        _ => {
            return Err(invalid_query(
                "provide an entity reference or a collection id and revision",
            ));
        }
    };
    let directory = state.data_dir.clone();
    spawn_personal(state.inspection_slots.clone(), move || {
        locked_update(&directory, &state, &owner, |catalog, data| {
            let stamp = clock::now_nanoseconds();
            if let Some(target) = target {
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
                    stamp,
                )
                .map_err(invalid_query)?;
            } else {
                let id = update.collection_id.as_deref().ok_or_else(unavailable)?;
                let row = data.collection_by_id(&owner.id, id).ok_or_else(|| {
                    error(
                        StatusCode::NOT_FOUND,
                        "collection_not_found",
                        "Collection is unavailable.",
                    )
                })?;
                if update.revision.as_deref() != Some(&row.revision()) {
                    return Err(error(
                        StatusCode::CONFLICT,
                        "collection_changed",
                        "The collection changed; refresh before editing.",
                    ));
                }
                let query = aede_core::query::parse(&row.expression)
                    .map_err(|failure| invalid_query(failure.to_string()))?;
                let sources = inspection::held_sources(&state)?;
                let context =
                    aede_core::query::Context::new(catalog, data, &owner.id).with_sources(&sources);
                let tracks = aede_core::query::run(&query, &context);
                aede_core::listen_later::set_collection(
                    catalog,
                    data,
                    &owner.id,
                    &tracks,
                    update.selected,
                    stamp,
                )
                .map_err(invalid_query)?;
            }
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
