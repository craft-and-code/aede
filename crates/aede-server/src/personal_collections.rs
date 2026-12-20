//! Atomic revision-bound definition edits and legacy name-only updates.
use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rename {
    name: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Content {
    action: String,
    revision: String,
    #[serde(default)]
    references: Vec<String>,
    #[serde(default, deserialize_with = "jobs::objects")]
    radios: Vec<aede_core::collections::CollectionRadio>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    name: String,
    revision: String,
    expression: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Favourite {
    favourite: bool,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Edit {
    Definition(Definition),
    Rename(Rename),
    Content(Content),
    Favourite(Favourite),
}

fn set_favourite(
    state: &ApiState,
    owner: &PersonalOwner,
    query: &NameQuery,
    selected: bool,
) -> Result<Json<CollectionView>, ApiError> {
    let id = query
        .id
        .as_deref()
        .ok_or_else(|| invalid_query("provide a collection id to change its favourite state"))?;
    let _guard = StoreLock::try_acquire(&state.data_dir).map_err(personal_lock_failure)?;
    owner.recheck(state)?;
    let mut data = read_personal(&state.data_dir)?;
    let row = data
        .collections
        .iter_mut()
        .find(|row| row.owner == owner.id && row.id == id)
        .ok_or_else(|| {
            error(
                StatusCode::NOT_FOUND,
                "collection_not_found",
                "Collection is unavailable.",
            )
        })?;
    let changed = row.favourite != selected;
    if changed {
        row.favourite = selected;
        row.mark_updated(clock::now_seconds());
    }
    let view = owner.admit(state, Json(collection_view(row)?))?;
    if changed {
        user::save(&data, &user::user_path(&state.data_dir)).map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_error",
                "collection favourite could not be saved",
            )
        })?;
    }
    Ok(view)
}

pub(super) async fn rename(
    State(state): State<ApiState>,
    input: Result<Query<NameQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<CollectionView>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    let query = parsed_query(input)?;
    query.validate()?;
    let edit: Edit =
        json_body_with_limit(request, aede_core::collections::MAX_DEFINITION_BYTES).await?;
    if let Edit::Rename(rename) = &edit {
        validate_collection_name(&rename.name)?;
    }
    let data_dir = state.data_dir.clone();
    spawn_personal(state.inspection_slots.clone(), move || {
        if let Edit::Favourite(edit) = &edit {
            return set_favourite(&state, &owner, &query, edit.favourite);
        }
        locked_update(&data_dir, &state, &owner, |catalog, data| {
            if let Edit::Definition(edit) = &edit {
                validate_collection_name(&edit.name)?;
                let held = query.find(data, &owner.id).cloned().ok_or_else(|| {
                    error(
                        StatusCode::NOT_FOUND,
                        "collection_not_found",
                        "Collection is unavailable.",
                    )
                })?;
                if held.revision() != edit.revision {
                    return Err(error(
                        StatusCode::CONFLICT,
                        "collection_changed",
                        "The collection changed; refresh before editing.",
                    ));
                }
                let expression = edit
                    .expression
                    .as_deref()
                    .map(|next| aede_core::collections::replace_smart_rule(&held.expression, next))
                    .transpose()
                    .map_err(invalid_query)?;
                if data
                    .collection(&owner.id, &edit.name)
                    .is_some_and(|other| other.id != held.id)
                {
                    return Err(error(
                        StatusCode::CONFLICT,
                        "collection_exists",
                        "A collection already has this name.",
                    ));
                }
                let row = data
                    .collections
                    .iter_mut()
                    .find(|row| row.owner == owner.id && row.id == held.id)
                    .ok_or_else(unavailable)?;
                row.name = edit.name.trim().to_owned();
                if let Some(expression) = expression {
                    row.expression = expression;
                }
                row.mark_updated(clock::now_seconds());
                return Ok(Json(collection_view(row)?));
            }
            if let Edit::Content(edit) = &edit {
                let held = query.find(data, &owner.id).cloned().ok_or_else(|| {
                    error(
                        StatusCode::NOT_FOUND,
                        "collection_not_found",
                        "Collection is unavailable.",
                    )
                })?;
                if held.revision() != edit.revision {
                    return Err(error(
                        StatusCode::CONFLICT,
                        "collection_changed",
                        "The collection changed; refresh before editing.",
                    ));
                }
                let expression = if edit.radios.is_empty() {
                    let sources = if edit.action == "freeze" && edit.references.is_empty() {
                        inspection::held_sources(&state)?
                    } else {
                        Default::default()
                    };
                    let context = aede_core::query::Context::new(catalog, data, &owner.id)
                        .with_sources(&sources);
                    aede_core::collections::edit_definition(
                        &held.expression,
                        &context,
                        &edit.action,
                        &edit.references,
                    )
                    .map_err(invalid_query)?
                } else {
                    if !matches!(edit.action.as_str(), "add" | "remove") {
                        return Err(invalid_query("Radio snapshots require add or remove."));
                    }
                    let manual = aede_core::collections::ManualCollection::decode(&held.expression)
                        .map_err(invalid_query)?;
                    let manual = if edit.references.is_empty() {
                        manual
                    } else {
                        manual
                            .edit(catalog, edit.action == "add", &edit.references)
                            .map_err(invalid_query)?
                    };
                    if edit.action == "add" {
                        manual
                            .add_radios(&edit.radios)
                            .and_then(|m| m.encode())
                            .map_err(invalid_query)?
                    } else {
                        // Validate snapshots without adding them to retained membership.
                        aede_core::collections::ManualCollection::default()
                            .add_radios(&edit.radios)
                            .map_err(invalid_query)?;
                        let references = edit
                            .radios
                            .iter()
                            .map(|station| format!("radio:{}", station.uuid))
                            .collect::<Vec<_>>();
                        manual
                            .edit(catalog, false, &references)
                            .and_then(|m| m.encode())
                            .map_err(invalid_query)?
                    }
                };
                data.save_collection(&owner.id, &held.name, &expression, clock::now_seconds())
                    .map_err(|_| unavailable())?;
                return Ok(Json(collection_view(
                    data.collection_by_id(&owner.id, &held.id)
                        .ok_or_else(unavailable)?,
                )?));
            }
            let Edit::Rename(edit) = &edit else {
                return Err(unavailable());
            };
            let old = query
                .find(data, &owner.id)
                .ok_or_else(|| {
                    error(
                        StatusCode::NOT_FOUND,
                        "collection_not_found",
                        "no collection has this name",
                    )
                })?
                .name
                .clone();
            if data
                .collection(&owner.id, &edit.name)
                .is_some_and(|row| row.name != old)
            {
                return Err(error(
                    StatusCode::CONFLICT,
                    "collection_exists",
                    "a collection already has this name",
                ));
            }
            let row = data
                .collections
                .iter_mut()
                .find(|row| row.owner == owner.id && row.name == old)
                .ok_or_else(unavailable)?;
            row.name = edit.name.trim().to_owned();
            row.mark_updated(clock::now_seconds());
            Ok(Json(collection_view(row)?))
        })
    })?
    .await
    .map_err(|_| unavailable())?
}
