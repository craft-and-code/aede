//! Names for disc tracks that cannot be tagged. They are saved apart from the disc and applied by
//! the next scan; neither the disc nor its scanned reading changes.
use super::*;
use aede_core::disc_names::{self, DiscName};
use std::collections::HashMap;

/// More tracks than any disc holds.
const MAX_TITLES: usize = 2_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    reference: String,
    album: String,
    artist: String,
    #[serde(default)]
    year: String,
    titles: Vec<Title>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Title {
    reference: String,
    title: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selected {
    #[serde(rename = "ref")]
    reference: String,
}

pub(super) fn routes() -> Router<ApiState> {
    Router::new().route(
        "/api/admin/v1/library-tools/disc-names",
        get(read).post(edit),
    )
}

/// The disc tracks of one edition with their persistent keys, in catalogue order.
fn disc_tracks(catalog: &Catalog, token: &str) -> Result<(Id, Vec<(Id, String)>), ApiError> {
    bounded_text(token, "ref", MAX_REFERENCE_BYTES)?;
    let release = EntityRef::parse_token(token)
        .filter(|reference| reference.kind == EntityKind::Release)
        .and_then(|reference| reference.resolve(catalog))
        .ok_or_else(|| {
            error(
                StatusCode::NOT_FOUND,
                "entity_not_found",
                "no edition matches this reference",
            )
        })?;
    let tracks: Vec<_> = catalog
        .release(release)
        .into_iter()
        .flat_map(|release| &release.track_ids)
        .filter_map(|&id| catalog.track(id))
        .filter(|track| disc_names::accepts(catalog, track))
        .filter_map(|track| {
            let file = catalog.file(track.file_id)?;
            Some((track.id, track.source_key(&file.path)))
        })
        .collect();
    if tracks.is_empty() {
        return Err(error(
            StatusCode::CONFLICT,
            "disc_names_unsupported",
            "this edition holds no disc track; edit the tags of its files instead",
        ));
    }
    Ok((release, tracks))
}

async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Selected>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    let Query(selected) = input.map_err(|rejection| invalid_query(rejection.body_text()))?;
    personal::empty_body(&personal::body(request).await?)?;
    inspection::inspect(state, move |state| {
        let held = held_read(state, &access)?;
        let (release, tracks) = disc_tracks(&held.catalog, &selected.reference)?;
        let entered: HashMap<_, _> = held
            .personal
            .disc_names
            .iter()
            .map(|row| (row.track.as_str(), row))
            .collect();
        let names = || {
            tracks
                .iter()
                .filter_map(|(_, key)| entered.get(key.as_str()))
        };
        let items: Vec<_> = tracks
            .iter()
            .filter_map(|(id, key)| {
                let track = held.catalog.track(*id)?;
                Some(value!({
                    "reference": crate::catalog::reference(&held.catalog, EntityKind::Track, *id)?,
                    "disc": track.disc_no,
                    "number": track.track_no,
                    "duration_ms": track.duration_ms,
                    "shown": track.title,
                    "title": entered.get(key.as_str()).and_then(|name| name.title.as_deref()),
                }))
            })
            .collect();
        let answer = value!({
            "reference": selected.reference,
            "shown": held.catalog.release(release).map(|release| release.title.as_str()),
            "album": names().find_map(|name| name.album.as_deref()),
            "artist": names().find_map(|name| name.artist.as_deref()),
            "year": names().find_map(|name| name.year.as_deref()),
            "items": items,
        });
        confirm(state, &access)?;
        Ok(answer)
    })
    .await
}

async fn edit(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    personal::no_query(&request)?;
    let edit: Edit = personal::json_body(request).await?;
    if edit.titles.len() > MAX_TITLES {
        return Err(refused("too many titles"));
    }
    let clean = |value: &str| disc_names::clean(value).map_err(refused);
    let (album, artist) = (clean(&edit.album)?, clean(&edit.artist)?);
    let year = disc_names::clean_year(&edit.year).map_err(refused)?;
    let mut titles = HashMap::new();
    for row in &edit.titles {
        let key = EntityRef::parse_token(&row.reference)
            .filter(|reference| reference.kind == EntityKind::Track)
            .ok_or_else(|| refused("invalid track reference"))?
            .key;
        if titles.insert(key, clean(&row.title)?).is_some() {
            return Err(refused("a track is named twice"));
        }
    }
    inspection::inspect(state, move |state| {
        let mut held = held(state, &access)?;
        let (_, tracks) = disc_tracks(&held.catalog, &edit.reference)?;
        // The form shows every disc track. A missing or foreign one means it is out of date.
        if titles.len() != tracks.len() || tracks.iter().any(|(_, key)| !titles.contains_key(key)) {
            return Err(changed());
        }
        let mut saved = false;
        for (_, key) in tracks {
            saved |= disc_names::set(
                &mut held.personal,
                DiscName {
                    title: titles.remove(&key).flatten(),
                    artist: artist.clone(),
                    album: album.clone(),
                    year: year.clone(),
                    track: key,
                },
            );
        }
        confirm(state, &access)?;
        if saved {
            user::save(&held.personal, &user::user_path(&state.data_dir)).map_err(|_| storage())?;
        }
        Ok(value!({"saved": saved, "scan_required": saved}))
    })
    .await
}
