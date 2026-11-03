//! Authenticated selection projection; public catalogue projections stay owner-neutral.
use super::*;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SelectionQuery {
    #[serde(rename = "ref")]
    reference: String,
    #[serde(rename = "track")]
    explicit: Option<String>,
}

pub(super) fn rows(
    catalog: &Catalog,
    data: &UserData,
    owner: &str,
    query: &SelectionQuery,
) -> Result<Vec<Value>, ApiError> {
    let mut rows = crate::presentation::playback_rows(catalog, &query.reference)?;
    let explicit = query
        .explicit
        .as_deref()
        .map(|token| {
            if !query.reference.starts_with("release:") || token.len() > MAX_REFERENCE_BYTES {
                return Err(invalid_query("explicit track requires an album selection"));
            }
            let track = EntityRef::parse_token(token)
                .filter(|track| track.kind == EntityKind::Track)
                .ok_or_else(|| invalid_query("invalid explicit track"))?;
            if !rows
                .iter()
                .any(|row| row["reference"].as_str() == Some(token))
            {
                return Err(invalid_query("explicit track is not part of this album"));
            }
            Ok(track)
        })
        .transpose()?;
    if !query.reference.starts_with("track:") {
        let policy = user::AlbumSelection::new(data, owner);
        rows.retain(|row| {
            row["reference"]
                .as_str()
                .and_then(EntityRef::parse_token)
                .is_some_and(|track| policy.includes(&track, explicit.as_ref()))
        });
    }
    Ok(rows)
}

pub(super) async fn read(
    State(state): State<ApiState>,
    input: Result<Query<SelectionQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let query = parsed_query(input)?;
    // Explicit Play must queue behind a short navigation burst rather than
    // race successive inspections. Other personal operations retain admission.
    let permit = inspection::playback_read_slot(&state)
        .await
        .map_err(|_| personal_busy())?;
    spawn_personal_admitted(permit, move || {
        let (_guard, catalog, data) = locked_personal(&state)?;
        owner.admit(
            &state,
            Json(json!({
                "items": rows(&catalog, &data, &owner.id, &query)?,
                "scanned_at": catalog.scanned_at,
            })),
        )
    })
    .await
    .map_err(|_| unavailable())?
}

#[cfg(test)]
#[path = "personal_album_selection_tests.rs"]
mod tests;
