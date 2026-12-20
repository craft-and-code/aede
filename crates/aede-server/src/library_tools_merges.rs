use super::*;
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    Set {
        spelling: String,
        filed_as: String,
        revision: String,
    },
    Remove {
        spelling: String,
        revision: String,
    },
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route(
        "/api/admin/v1/library-tools/artist-merges",
        get(list).post(edit),
    )
}
async fn list(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    personal::no_query(&request)?;
    personal::empty_body(&personal::body(request).await?)?;
    inspection::inspect(state, move |state| {
        let held = held_read(state, &access)?;
        let pending = aede_core::artist_merge::pending_scan(&held.catalog, &held.personal);
        let items = held
            .personal
            .same_artist
            .iter()
            .filter(|row| row.owner == user::LOCAL_USER)
            .map(|rule| {
                value!({"spelling":rule.spelling,"filed_as":rule.filed_as,
                "pending_scan":pending.contains(rule.spelling.as_str())})
            })
            .collect::<Vec<_>>();
        confirm(state, &access)?;
        Ok(value!({"revision":revision(&held),"items":items}))
    })
    .await
}
async fn edit(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    personal::no_query(&request)?;
    let edit: Edit = personal::json_body(request).await?;
    inspection::inspect(state, move |state| {
        let mut held = held(state, &access)?;
        let missing = match edit {
            Edit::Set {
                spelling,
                filed_as,
                revision,
            } => {
                checked_revision(&held, &revision)?;
                text(&spelling, 512)?;
                text(&filed_as, 512)?;
                aede_core::artist_merge::set(
                    &held.catalog,
                    &mut held.personal,
                    &spelling,
                    &filed_as,
                )
                .map_err(refused)?
                .missing
            }
            Edit::Remove { spelling, revision } => {
                checked_revision(&held, &revision)?;
                text(&spelling, 512)?;
                if !aede_core::artist_merge::remove(&mut held.personal, &spelling) {
                    return Err(changed());
                }
                Vec::new()
            }
        };
        confirm(state, &access)?;
        user::save(&held.personal, &user::user_path(&state.data_dir)).map_err(|_| storage())?;
        Ok(value!({"saved":true,"scan_required":true,"unknown_names":missing}))
    })
    .await
}
