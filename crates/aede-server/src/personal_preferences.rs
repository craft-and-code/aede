//! Account preferences can be saved before the first catalog scan.
use super::*;
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyQuery {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    values: BTreeMap<String, serde_json::Value>,
}
#[derive(Serialize)]
struct View {
    values: BTreeMap<String, serde_json::Value>,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/preferences", get(read).patch(write))
}
fn snapshot(data: &UserData, owner: &str) -> Result<View, ApiError> {
    let values = data
        .client_preferences
        .iter()
        .filter(|row| row.owner == owner && row.key.starts_with("phemios."))
        .map(|row| serde_json::from_str(&row.value).map(|value| (row.key.clone(), value)))
        .collect::<Result<_, _>>()
        .map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "user_unavailable",
                "invalid preferences",
            )
        })?;
    Ok(View { values })
}
fn locked(state: &ApiState, owner: &PersonalOwner, patch: Option<Patch>) -> Result<View, ApiError> {
    let _guard = if patch.is_some() {
        StoreLock::try_acquire(&state.data_dir)
    } else {
        StoreLock::try_read(&state.data_dir)
    }
    .map_err(personal_lock_failure)?;
    owner.recheck(state)?;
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
    if let Some(patch) = patch {
        let mut changed = false;
        for (key, value) in patch.values {
            let value = value.to_string();
            if let Some(row) = data
                .client_preferences
                .iter_mut()
                .find(|row| row.owner == owner.id && row.key == key)
            {
                if row.value != value {
                    row.value = value;
                    changed = true;
                }
            } else {
                data.client_preferences.push(user::ClientPreference {
                    owner: owner.id.clone(),
                    key,
                    value,
                });
                changed = true;
            }
        }
        if data.client_preferences.len() > 8192
            || data
                .client_preferences
                .iter()
                .filter(|row| row.owner == owner.id && row.key.starts_with("phemios."))
                .count()
                > 64
        {
            return Err(invalid_query("too many preferences"));
        }
        if changed {
            owner.recheck(state)?;
            user::save(&data, &path).map_err(|_| {
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "store_error",
                    "preferences could not be saved",
                )
            })?;
        }
    }
    owner.admit(state, snapshot(&data, &owner.id)?)
}
async fn read(
    State(state): State<ApiState>,
    input: Result<Query<EmptyQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<View>, ApiError> {
    parsed_query(input)?;
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    spawn_personal(state.inspection_slots.clone(), move || {
        locked(&state, &owner, None)
    })?
    .await
    .map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "personal_failed",
            "preferences worker failed",
        )
    })?
    .map(Json)
}
async fn write(
    State(state): State<ApiState>,
    input: Result<Query<EmptyQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<View>, ApiError> {
    parsed_query(input)?;
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    let bytes = body(request).await?;
    let invalid = || {
        error(
            StatusCode::BAD_REQUEST,
            "invalid_body",
            "expected preference JSON with unique keys in every object",
        )
    };
    let document = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
    aede_core::json::parse_unique_keys(document).map_err(|_| invalid())?;
    let patch: Patch = jobs::decode(&bytes)?;
    if patch.values.is_empty()
        || patch.values.len() > 32
        || patch.values.iter().any(|(key, value)| {
            !key.starts_with("phemios.")
                || !user::valid_preference(key, &value.to_string())
                || key == "phemios.moods"
                    && value.as_array().is_some_and(|rows| {
                        rows.iter().any(|row| {
                            row.get("id")
                                .and_then(serde_json::Value::as_str)
                                .is_some_and(aede_moods::is_audio_recipe_id)
                        })
                    })
        })
    {
        return Err(invalid_query("invalid application preferences"));
    }
    spawn_personal(state.inspection_slots.clone(), move || {
        locked(&state, &owner, Some(patch))
    })?
    .await
    .map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "personal_failed",
            "preferences worker failed",
        )
    })?
    .map(Json)
}
#[cfg(test)]
#[path = "personal_preferences_tests.rs"]
mod tests;
