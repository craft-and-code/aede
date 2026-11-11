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
    /// Zero selects tracks without a positive disc number.
    disc: Option<u32>,
    #[serde(default)]
    preferred: bool,
}

pub(super) fn rows(
    catalog: &Catalog,
    data: &UserData,
    owner: &str,
    query: &SelectionQuery,
) -> Result<Vec<Value>, ApiError> {
    let mut reference = query.reference.clone();
    if query.preferred {
        if query.explicit.is_some() || query.disc.is_some() || !reference.starts_with("release:") {
            return Err(invalid_query(
                "preferred edition requires implicit whole-album playback",
            ));
        }
        let album =
            EntityRef::parse_token(&reference).ok_or_else(|| invalid_query("invalid album"))?;
        if let Some(preferred) = user::preferred_editions::selected(catalog, data, owner, &album)
            .map_err(invalid_query)?
        {
            reference = preferred.to_token();
        }
    }
    let mut rows = crate::presentation::playback_rows(catalog, &reference)?;
    if let Some(disc) = query.disc {
        if !query.reference.starts_with("release:") {
            return Err(invalid_query("disc requires an album selection"));
        }
        rows.retain(|row| {
            row["reference"]
                .as_str()
                .and_then(EntityRef::parse_token)
                .and_then(|reference| reference.resolve(catalog))
                .and_then(|id| catalog.track(id))
                .is_some_and(|track| track.disc_no.unwrap_or(0) == disc)
        });
        if rows.is_empty() {
            return Err(invalid_query("the selected disc is not part of this album"));
        }
    }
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
    // Explicit Play shares reserved preparation capacity rather than competing
    // with full-track visualization work. Other personal reads retain admission.
    let permit = inspection::playback_read_slot(&state)
        .await
        .map_err(|_| personal_busy())?;
    let mut shutdown = state.shutdown.subscribe();
    spawn_personal_admitted(permit, move || {
        owner.admit(&state, ())?;
        let (_guard, catalog, data) = locked_playback_personal(&state)?;
        if shutdown.try_recv().is_ok() {
            return Err(personal_busy());
        }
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
