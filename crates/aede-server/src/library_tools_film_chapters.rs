//! Whether a film is listed as one track or by its chapters. The choice is saved apart from the
//! film and applied by the next scan; ratings and notes stay with the track they were given to.
use super::*;
use aede_core::film_chapters;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    reference: String,
    split: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selected {
    #[serde(rename = "ref")]
    reference: String,
}

pub(super) fn routes() -> Router<ApiState> {
    Router::new().route(
        "/api/admin/v1/library-tools/film-chapters",
        get(read).post(edit),
    )
}

/// The files behind one track or edition, each with its catalogue tracks.
fn files(catalog: &Catalog, token: &str) -> Result<BTreeMap<Id, Vec<Id>>, ApiError> {
    bounded_text(token, "ref", MAX_REFERENCE_BYTES)?;
    let missing = || {
        error(
            StatusCode::NOT_FOUND,
            "entity_not_found",
            "no track or edition matches this reference",
        )
    };
    let reference = EntityRef::parse_token(token).ok_or_else(missing)?;
    let id = reference.resolve(catalog).ok_or_else(missing)?;
    let tracks = match reference.kind {
        EntityKind::Track => vec![id],
        EntityKind::Release => catalog.release(id).ok_or_else(missing)?.track_ids.clone(),
        _ => return Err(refused("select a track or an edition")),
    };
    let mut files = BTreeMap::<Id, Vec<Id>>::new();
    for track in tracks.iter().filter_map(|&id| catalog.track(id)) {
        files.entry(track.file_id).or_default().push(track.id);
    }
    Ok(files)
}

/// Whether someone rated, annotated or listed one of these tracks.
fn stated(held: &Held, tracks: &[Id]) -> bool {
    let references: Vec<_> = tracks
        .iter()
        .filter_map(|&id| EntityRef::of(&held.catalog, EntityKind::Track, id))
        .collect();
    let personal = &held.personal;
    personal
        .annotations
        .iter()
        .any(|row| references.contains(&row.target))
        || personal
            .playlists
            .iter()
            .any(|list| list.tracks.iter().any(|track| references.contains(track)))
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
        let mut items = Vec::new();
        for (file, tracks) in files(&held.catalog, &selected.reference)? {
            let (Some(file), Some(&track)) = (held.catalog.file(file), tracks.first()) else {
                continue;
            };
            let chosen = held.personal.split_films.contains(&file.path);
            // An absent drive or a damaged film offers no division, but a choice can be undone.
            let count = film_chapters::count(file).ok().flatten();
            if count.is_none() && !chosen {
                continue;
            }
            let (chapters, named) = count.unwrap_or_default();
            let Some(reference) =
                crate::catalog::reference(&held.catalog, EntityKind::Track, track)
            else {
                continue;
            };
            items.push(value!({
                "reference": reference,
                "name": std::path::Path::new(&file.path)
                    .file_name()
                    .map(|name| name.to_string_lossy()),
                "chapters": chapters,
                "named": named,
                "split": chosen,
                "listed": film_chapters::is_split(file),
                "personal": stated(&held, &tracks),
            }));
        }
        confirm(state, &access)?;
        Ok(value!({"reference": selected.reference, "items": items}))
    })
    .await
}

async fn edit(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    personal::no_query(&request)?;
    let edit: Edit = personal::json_body(request).await?;
    inspection::inspect(state, move |state| {
        let mut held = held(state, &access)?;
        let found = files(&held.catalog, &edit.reference)?;
        let mut found = found.keys().filter_map(|&id| held.catalog.file(id));
        let (Some(file), None) = (found.next(), found.next()) else {
            return Err(refused("select a track of one film"));
        };
        if edit.split && film_chapters::count(file).ok().flatten().is_none() {
            return Err(error(
                StatusCode::CONFLICT,
                "film_chapters_unsupported",
                "this file has no chapters that can be listed as tracks",
            ));
        }
        let path = file.path.clone();
        let saved = film_chapters::set(&mut held.personal.split_films, &path, edit.split);
        confirm(state, &access)?;
        if saved {
            user::save(&held.personal, &user::user_path(&state.data_dir)).map_err(|_| storage())?;
        }
        Ok(value!({"saved": saved, "scan_required": saved}))
    })
    .await
}
