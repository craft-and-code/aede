//! Owner-private missing-album decisions reuse the CLI's derived core report.
use super::*;
use aede_core::sources::Sources;
use aede_core::{missing, musicbrainz};
use serde_json::{Value, json};
#[path = "personal_missing_cover.rs"]
mod cover;
pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/me/v1/missing", get(list).put(update))
        .merge(cover::routes())
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct MissingQuery {
    offset: Option<String>,
    limit: Option<String>,
    include_set_aside: Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    release_group: Option<String>,
    release_groups: Option<Vec<String>>,
    set_aside: bool,
}
fn rows(
    catalog: &Catalog,
    sources: &Sources,
    data: &UserData,
    owner: &str,
    include_aside: bool,
) -> Result<Vec<Value>, ApiError> {
    let aside: Vec<_> = data
        .set_aside
        .iter()
        .filter(|row| row.owner == owner)
        .cloned()
        .collect();
    missing::absent(catalog, sources, &aside, true).into_iter()
        .filter(|row| row.known.is_studio_album() && (include_aside || !row.set_aside))
        .map(|row| {
            let artist = EntityRef::of(catalog, EntityKind::Artist, row.artist_id).ok_or_else(unavailable)?;
            let year = row.known.first_released.as_deref().and_then(|date| date.get(..4)).and_then(|year| year.parse::<u32>().ok());
            Ok(json!({"artist":artist.to_token(),"artist_name":row.artist,"release_group":row.known.mbid,"title":row.known.title,"year":year,"set_aside":row.set_aside,"source":"musicbrainz","url":format!("https://musicbrainz.org/release-group/{}",row.known.mbid)}))
        }).collect()
}
async fn list(
    State(state): State<ApiState>,
    query: Result<Query<MissingQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<Page<Value>>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let Query(query) = query.map_err(|failure| invalid_query(failure.body_text()))?;
    let (offset, limit) = page_bounds(query.offset.as_deref(), query.limit.as_deref())?;
    spawn_personal(state.inspection_slots.clone(), move || {
        inspect_personal(&state, |catalog, data| {
            owner.recheck(&state)?;
            let sources = crate::inspection::held_sources(&state)?;
            let all = rows(
                catalog,
                &sources,
                &data,
                &owner.id,
                query.include_set_aside.unwrap_or(false),
            )?;
            let total = all.len();
            owner.admit(
                &state,
                Json(Page::new(
                    all.into_iter().skip(offset).take(limit).collect(),
                    total,
                    offset,
                    limit,
                    catalog.scanned_at,
                )),
            )
        })
    })?
    .await
    .map_err(|_| unavailable())?
}
async fn update(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    no_query(&request)?;
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    let input: Decision = json_body(request).await?;
    let batch = input.release_groups.is_some();
    let groups = match (input.release_group, input.release_groups) {
        (Some(group), None) => vec![group],
        (None, Some(groups)) if !groups.is_empty() && groups.len() <= 200 => groups,
        _ => {
            return Err(invalid_query(
                "supply one release_group or 1 to 200 release_groups",
            ));
        }
    };
    if groups
        .iter()
        .any(|group| !crate::missing_cover_cache::valid_group(group))
        || groups
            .iter()
            .map(|group| musicbrainz::id_key(group))
            .collect::<BTreeSet<_>>()
            .len()
            != groups.len()
    {
        return Err(invalid_query(
            "release groups must be distinct MusicBrainz UUIDs",
        ));
    }
    let data_dir = state.data_dir.clone();
    spawn_personal(state.inspection_slots.clone(), move || {
        locked_update(&data_dir, &state, &owner, |catalog, data| {
            if input.set_aside {
                let sources = crate::inspection::held_sources(&state)?;
                let known = rows(catalog, &sources, data, &owner.id, true)?
                    .into_iter()
                    .map(|row| {
                        Ok((
                            musicbrainz::id_key(
                                row["release_group"].as_str().ok_or_else(unavailable)?,
                            )
                            .into_owned(),
                            row["title"].as_str().ok_or_else(unavailable)?.to_owned(),
                        ))
                    })
                    .collect::<Result<BTreeMap<_, _>, ApiError>>()?;
                if groups
                    .iter()
                    .any(|group| !known.contains_key(musicbrainz::id_key(group).as_ref()))
                {
                    return Err(error(
                        StatusCode::NOT_FOUND,
                        "missing_not_found",
                        "no missing studio album matches this identifier",
                    ));
                }
                let existing: BTreeSet<_> = data
                    .set_aside
                    .iter()
                    .filter(|row| row.owner == owner.id)
                    .map(|row| musicbrainz::id_key(&row.release_group))
                    .collect();
                let additions = groups
                    .iter()
                    .filter(|group| !existing.contains(&musicbrainz::id_key(group)))
                    .count();
                if data
                    .set_aside
                    .iter()
                    .filter(|row| row.owner == owner.id)
                    .count()
                    + additions
                    > 4096
                {
                    return Err(invalid_query("too many set-aside decisions"));
                }
                let additions: Vec<_> = groups
                    .iter()
                    .filter(|group| !existing.contains(&musicbrainz::id_key(group)))
                    .collect();
                let now = clock::now_seconds();
                for group in additions {
                    data.set_aside.push(user::SetAside {
                        owner: owner.id.clone(),
                        release_group: group.clone(),
                        title: known
                            .get(musicbrainz::id_key(group).as_ref())
                            .ok_or_else(unavailable)?
                            .clone(),
                        created_at: now,
                    });
                }
            } else {
                data.set_aside.retain(|row| {
                    row.owner != owner.id
                        || !groups
                            .iter()
                            .any(|group| musicbrainz::same_id(group, &row.release_group))
                });
            }
            Ok(Json(if batch {
                json!({"release_groups":groups,"set_aside":input.set_aside})
            } else {
                json!({"release_group":groups[0],"set_aside":input.set_aside})
            }))
        })
    })?
    .await
    .map_err(|_| unavailable())?
}
#[cfg(test)]
#[path = "personal_missing_tests.rs"]
mod tests;
