//! One private text note per account and public station identity.
use super::*;

const PREFIX: &str = "aede.radio-note.";
const MAX_NOTES: usize = 256;
const MAX_CHARS: usize = 2_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selector {
    station: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    expected: String,
    note: String,
}

#[derive(Serialize)]
struct View {
    note: String,
}

pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/radio-note", get(read).put(write))
}

fn key(input: Result<Query<Selector>, QueryRejection>) -> Result<String, ApiError> {
    let uuid = parsed_query(input)?.station;
    aede_core::collections::validate_radio_uuid(&uuid)
        .map_err(|_| invalid_query("invalid radio station identity"))?;
    Ok(format!("{PREFIX}{}", uuid.to_ascii_lowercase()))
}

fn valid(note: &str) -> bool {
    note.chars().count() <= MAX_CHARS
        && note
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
}

async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Selector>, QueryRejection>,
    request: Request,
) -> Result<Json<View>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    let key = key(input)?;
    empty_body(&body(request).await?)?;
    update(state, owner, key, None).await
}

async fn write(
    State(state): State<ApiState>,
    input: Result<Query<Selector>, QueryRejection>,
    request: Request,
) -> Result<Json<View>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    let key = key(input)?;
    let mut edit: Edit = json_body(request).await?;
    // The expected text is only compared with the stored value. A retained
    // note above today's limit must be repairable without losing that guard.
    if !valid(&edit.note) {
        return Err(invalid_query("invalid radio note"));
    }
    if edit.note.trim().is_empty() {
        edit.note.clear();
    }
    update(state, owner, key, Some(edit)).await
}

async fn update(
    state: ApiState,
    owner: PersonalOwner,
    key: String,
    edit: Option<Edit>,
) -> Result<Json<View>, ApiError> {
    spawn_personal(state.inspection_slots.clone(), move || {
        let _guard = if edit.is_some() {
            StoreLock::try_acquire(&state.data_dir)
        } else {
            StoreLock::try_read(&state.data_dir)
        }
        .map_err(personal_lock_failure)?;
        owner.recheck(&state)?;
        let mut data = read_personal(&state.data_dir)?;
        let entries = &mut data.client_preferences;
        let index = entries
            .iter()
            .position(|row| row.owner == owner.id && row.key == key);
        let current: String = index
            .map(|index| {
                serde_json::from_str(&entries[index].value).map_err(|_| {
                    error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "user_unavailable",
                        "invalid stored radio note",
                    )
                })
            })
            .transpose()?
            .unwrap_or_default();
        let Some(edit) = edit.filter(|edit| edit.note != current) else {
            return owner.admit(&state, Json(View { note: current }));
        };
        if edit.expected != current {
            return Err(error(
                StatusCode::CONFLICT,
                "radio_note_changed",
                "the radio note changed; reload it before saving",
            ));
        }
        if edit.note.is_empty() {
            if let Some(index) = index {
                entries.remove(index);
            }
        } else {
            let value = serde_json::Value::String(edit.note.clone()).to_string();
            if let Some(index) = index {
                entries[index].value = value;
            } else {
                if entries.len() >= 8192
                    || entries
                        .iter()
                        .filter(|row| row.owner == owner.id && row.key.starts_with(PREFIX))
                        .count()
                        >= MAX_NOTES
                {
                    return Err(invalid_query("too many radio notes"));
                }
                entries.push(user::ClientPreference {
                    owner: owner.id.clone(),
                    key,
                    value,
                });
            }
        }
        owner.recheck(&state)?;
        user::save(&data, &user::user_path(&state.data_dir)).map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_error",
                "radio note could not be saved",
            )
        })?;
        owner.admit(&state, Json(View { note: edit.note }))
    })?
    .await
    .map_err(|_| unavailable())?
}

#[cfg(test)]
#[path = "personal_radio_note_tests.rs"]
mod tests;
