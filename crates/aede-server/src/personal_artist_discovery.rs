//! Authenticated discovery over the visible catalogue, scoped to the current account.
use super::*;
use serde_json::{Value, json};

pub(super) async fn read(
    State(state): State<ApiState>,
    input: Result<Query<RefQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let query = parsed_query(input)?;
    bounded_text(&query.reference, "ref", MAX_REFERENCE_BYTES)?;
    spawn_personal(state.inspection_slots.clone(), move || {
        owner.admit(&state, ())?;
        let (guard, catalog, data) = locked_personal_read(&state)?;
        let id = crate::catalog::filter_reference(&catalog, &query.reference, EntityKind::Artist)?;
        let sources = if parental::filters_catalogue(&state) {
            aede_core::sources::Sources::default()
        } else {
            inspection::held_sources(&state)?
        };
        drop(guard);
        let policy = user::AlbumSelection::new(&data, &owner.id);
        let result = aede_core::artist_discovery::discover(
            &catalog,
            &sources,
            &policy,
            id,
            &state.data_dir,
            8,
        );
        let cards = |rows: Vec<aede_core::artist_discovery::Suggestion>| {
            rows.into_iter()
                .map(|row| {
                    let available = catalog
                        .release(row.release_id)
                        .is_some_and(|r| crate::artwork::release_cover(&catalog, r));
                    let mut value = json!(row);
                    value["cover_available"] = json!(available);
                    value
                })
                .collect::<Vec<_>>()
        };
        let response = json!({
            "reference": query.reference,
            "linked": cards(result.linked),
            "similar": cards(result.similar),
        });
        owner.admit(&state, Json(response))
    })?
    .await
    .map_err(|_| unavailable())?
}
