//! Catalogue coverage from the same local artwork locations used for presentation.
use super::*;
use serde_json::{Value, json};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Family {
    Logo,
    Background,
    Banner,
    Portrait,
    All,
}

const FAMILIES: [(Family, &str, Kind); 4] = [
    (Family::Logo, "logo", Kind::Logo),
    (Family::Background, "background", Kind::Background),
    (Family::Banner, "banner", Kind::Banner),
    (Family::Portrait, "portrait", Kind::Artist),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Parameters {
    kind: Family,
    offset: Option<String>,
    limit: Option<String>,
}

#[cfg(test)]
#[path = "artwork_report_tests.rs"]
mod tests;

pub(super) async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let Query(input) = input.map_err(|failure| invalid_query(failure.body_text()))?;
    personal::empty_body(&personal::body(request).await?)?;
    let (offset, limit) = page_bounds(input.offset.as_deref(), input.limit.as_deref())?;
    inspection::inspect(state, move |state| {
        let sources = inspection::held_sources(state)?;
        let mut counts = [0usize; 4];
        let mut items = Vec::new();
        let selected = input.kind as usize;
        let mut artist_count = 0;
        let mut missing_artists = 0;
        let mut matched = 0;
        let mut collect = |catalog: &Catalog, artist: &aede_core::model::Artist| {
            artist_count += 1;
            let folders = artist_folders(catalog, &sources, artist.id, &state.data_dir);
            let mut missing = Vec::new();
            let mut selected_missing = false;
            let retained_logo = aede_core::label_logo::retained_origin(
                &state.data_dir,
                EntityKind::Artist,
                &artist.key,
            )
            .is_some();
            for (family, name, kind) in FAMILIES {
                if !(matches!(family, Family::Logo) && retained_logo
                    || folders
                        .iter()
                        .any(|folder| beside(folder.clone(), kind).is_some())
                    || matches!(family, Family::Portrait)
                        && folder_portrait(catalog, artist.id).is_some())
                {
                    let index = family as usize;
                    missing.push(name);
                    counts[index] += 1;
                    selected_missing |= index == selected;
                }
            }
            if missing.is_empty() {
                return;
            }
            missing_artists += 1;
            if matches!(input.kind, Family::All) || selected_missing {
                if matched >= offset && items.len() < limit {
                    let reference = EntityRef::new(EntityKind::Artist, artist.key.clone());
                    let mbid =
                        aede_core::label_logo::Identity::artist(catalog, &sources, artist.id)
                            .and_then(|identity| identity.mbid);
                    items.push(json!({
                        "reference": reference.to_token(),
                        "name": artist.name,
                        "musicbrainz_id": mbid,
                        "missing": missing,
                        "logo_searchable": cfg!(feature = "fetch") && missing.contains(&"logo")
                            && aede_core::label_logo::Identity::artist(catalog, &sources, artist.id)
                                .is_some_and(|identity| identity.mbid.is_some()),
                    }));
                }
                matched += 1;
            }
        };
        if runtime::sqlite_page(state, |reader| {
            const BATCH: usize = 128;
            let mut first = 0;
            loop {
                let catalog = reader
                    .artists_for_artwork(first, BATCH)
                    .map_err(runtime::sqlite_read_failed)?;
                for artist in &catalog.artists {
                    collect(&catalog, artist);
                }
                if catalog.artists.len() < BATCH {
                    break;
                }
                first = i64::from(catalog.artists[BATCH - 1].id) + 1;
            }
            Ok(())
        })?
        .is_none()
        {
            let guard = state.catalog.blocking_read();
            let catalog = guard.as_ref().ok_or_else(unavailable)?;
            let principals: std::collections::HashSet<_> = catalog
                .releases
                .iter()
                .filter_map(|release| release.album_artist_id)
                .collect();
            for artist in catalog
                .artists
                .iter()
                .filter(|artist| principals.contains(&artist.id))
            {
                collect(catalog, artist);
            }
        }
        let missing: serde_json::Map<String, Value> = FAMILIES
            .into_iter()
            .map(|(family, name, _)| (name.into(), counts[family as usize].into()))
            .collect();
        Ok(json!({
            "kind": FAMILIES.get(selected).map_or("all", |family| family.1),
            "artist_count": artist_count,
            "missing_artists": missing_artists,
            "missing": missing,
            "items": items,
            "offset": offset,
            "limit": limit,
            "logo_import_supported": state.admin.is_some(),
        }))
    })
    .await
}
