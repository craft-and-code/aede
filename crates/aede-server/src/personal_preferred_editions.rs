//! Account-owned edition choice; exact catalogue reads and exports never redirect.
use super::*;
use aede_core::user::preferred_editions;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditionQuery {
    #[serde(rename = "ref")]
    reference: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    preferred: Value,
}

pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/me/v1/preferred-edition", get(read).put(update))
        .route("/api/me/v1/preferred-edition-covers", get(covers))
}
async fn covers(
    State(state): State<ApiState>,
    query: Result<Query<BTreeMap<String, String>>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    if !parsed_query(query)?.is_empty() {
        return Err(invalid_query("preferred covers accept no query"));
    }
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    spawn_personal(state.inspection_slots.clone(), move || {
        owner.recheck(&state)?;
        let _guard = StoreLock::try_read(&state.data_dir).map_err(personal_lock_failure)?;
        let data = read_personal(&state.data_dir)?;
        let preferred: Vec<_> = data
            .annotations
            .iter()
            .filter(|row| row.owner == owner.id && row.preferred_edition)
            .map(|row| row.target.clone())
            .collect();
        let aliases = if preferred.is_empty() {
            Vec::new()
        } else if let Some(aliases) = crate::runtime::sqlite_page(&state, |reader| {
            let catalog = reader
                .album_edition_catalog()
                .map_err(crate::runtime::sqlite_read_failed)?;
            Ok(preferred_editions::cover_overrides(&catalog, &preferred))
        })? {
            aliases
        } else {
            let catalog =
                crate::parental::view_owned(&state, read_personal_catalog(&state.data_dir)?)?;
            preferred_editions::cover_overrides(&catalog, &preferred)
        };
        let mut items = Vec::new();
        let mut bytes = 0usize;
        for (reference, preferred) in aliases {
            bytes = bytes.saturating_add(
                (reference.key.len() + preferred.key.len() + 128).saturating_mul(6),
            );
            if items.len() >= 16384 || bytes > 16 * 1024 * 1024 {
                return Err(error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "preferred_covers_too_large",
                    "preferred cover mapping exceeds its response budget",
                ));
            }
            items.push(json!({"reference":reference.to_token(), "preferred":preferred.to_token()}));
        }
        owner.admit(&state, Json(json!({"items":items})))
    })?
    .await
    .map_err(|_| unavailable())?
}

fn anchor(token: &str) -> Result<EntityRef, ApiError> {
    EntityRef::parse_token(token)
        .filter(|row| token.len() <= MAX_REFERENCE_BYTES && row.kind == EntityKind::Release)
        .ok_or_else(|| invalid_query("a release reference is required"))
}
fn document(
    catalog: &Catalog,
    data: &UserData,
    owner: &str,
    reference: &EntityRef,
) -> Result<Value, ApiError> {
    let choices = preferred_editions::editions(catalog, reference).map_err(invalid_query)?;
    let selection =
        preferred_editions::selection(catalog, data, owner, reference).map_err(invalid_query)?;
    let conflict = selection == preferred_editions::Selection::Conflict;
    let preferred = match selection {
        preferred_editions::Selection::Preferred(reference) => Some(reference.to_token()),
        _ => None,
    };
    let items: Vec<_> = choices
        .into_iter()
        .filter_map(|reference| {
            let release = catalog.release(reference.resolve(catalog)?)?;
            let formats: std::collections::BTreeSet<_> = release
                .track_ids
                .iter()
                .filter_map(|&id| catalog.track(id))
                .filter_map(|track| catalog.track_properties(track))
                .map(|properties| properties.codec.as_str())
                .filter(|format| !format.is_empty())
                .collect();
            let format = (!formats.is_empty()).then(|| {
                formats
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join(" / ")
                    .to_ascii_uppercase()
            });
            Some(
                json!({"reference":reference.to_token(),"title":release.title,"date":release.date,
            "media":release.media,"catalog_number":release.catalog_number,"format":format}),
            )
        })
        .collect();
    Ok(
        json!({"reference":reference.to_token(),"preferred":preferred,"conflict":conflict,"items":items,"comparison_available":true}),
    )
}
async fn read(
    State(state): State<ApiState>,
    query: Result<Query<EditionQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let reference = anchor(&parsed_query(query)?.reference)?;
    spawn_personal(state.inspection_slots.clone(), move || {
        owner.admit(&state, ())?;
        let (_guard, catalog, data) = locked_personal_read(&state)?;
        owner.admit(
            &state,
            Json(document(&catalog, &data, &owner.id, &reference)?),
        )
    })?
    .await
    .map_err(|_| unavailable())?
}
async fn update(
    State(state): State<ApiState>,
    query: Result<Query<EditionQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    let reference = anchor(&parsed_query(query)?.reference)?;
    let input: Choice = json_body(request).await?;
    let preferred = if input.preferred.is_null() {
        None
    } else {
        Some(anchor(input.preferred.as_str().ok_or_else(|| {
            invalid_query("preferred must be a release reference or null")
        })?)?)
    };
    let data_dir = state.data_dir.clone();
    spawn_personal(state.inspection_slots.clone(), move || {
        locked_update(&data_dir, &state, &owner, |catalog, data| {
            preferred_editions::choose(
                catalog,
                data,
                &owner.id,
                &reference,
                preferred.as_ref(),
                clock::now_seconds(),
            )
            .map_err(invalid_query)?;
            Ok(Json(document(catalog, data, &owner.id, &reference)?))
        })
    })?
    .await
    .map_err(|_| unavailable())?
}

#[cfg(test)]
#[path = "personal_preferred_editions_tests.rs"]
mod tests;
