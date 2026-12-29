//! A bounded cross-kind projection; matching lives in the shared core, not clients.
use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters {
    q: String,
    kind: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
    music: Option<bool>,
    approximate: Option<bool>,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/global-search", get(search))
}
async fn search(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let input = parsed_query(input)?;
    let kind = input.kind.unwrap_or_else(|| "all".into());
    if input.music.is_some() && kind != "all" {
        return Err(invalid_query("music is supported only with kind=all"));
    }
    let expression = if input.q.starts_with("browse-v1:") {
        Some(input.q.as_str())
    } else {
        input.q.strip_prefix("aede:")
    };
    let structured = if let Some(expression) = expression {
        if expression.len() > 8192 || !matches!(kind.as_str(), "albums" | "tracks") {
            return Err(invalid_query(
                "a collection rule requires an albums or tracks result",
            ));
        }
        aede_core::collections::validate_smart_rule(expression).map_err(invalid_query)?;
        Some(
            aede_core::query::parse(expression)
                .map_err(|error| invalid_query(error.to_string()))?,
        )
    } else {
        if input.q.trim().is_empty() || input.q.len() > 512 || input.q.chars().any(char::is_control)
        {
            return Err(invalid_query(
                "search text must contain 1 to 512 bytes without control characters",
            ));
        }
        None
    };
    use crate::catalog_commands::music_entities::search as music;
    use aede_core::search::CollectionScope;
    let mut collection_expressions: std::collections::BTreeMap<_, _> =
        if let Some(expression) = expression {
            [(kind.clone(), expression.to_owned())]
                .into_iter()
                .collect()
        } else if let Some(scope) = music::scope(&kind) {
            aede_core::search::collection_expression(&input.q, scope)
                .map(|expression| ("tracks".to_owned(), expression))
                .into_iter()
                .collect()
        } else if kind == "collections" {
            Default::default()
        } else {
            [
                (
                    "all",
                    if kind == "all" && input.music == Some(true) {
                        CollectionScope::Music
                    } else {
                        CollectionScope::All
                    },
                ),
                ("artists", CollectionScope::Artists),
                ("albums", CollectionScope::Albums),
                ("tracks", CollectionScope::Tracks),
            ]
            .into_iter()
            .filter_map(|(kind, scope)| {
                aede_core::search::collection_expression(&input.q, scope)
                    .map(|expression| (kind.to_owned(), expression))
            })
            .collect()
        };
    if !["all", "artists", "albums", "tracks", "collections"].contains(&kind.as_str())
        && !music::KINDS.contains(&kind.as_str())
    {
        return Err(invalid_query("unsupported search kind"));
    }
    let offset = input.offset.unwrap_or(0);
    let limit = input.limit.unwrap_or(8);
    if !(1..=50).contains(&limit) || offset > 1_000_000 {
        return Err(invalid_query("search page exceeds its bounds"));
    }
    let allow_approximate = input.approximate == Some(true) && structured.is_none();
    spawn_personal(state.inspection_slots.clone(), move || {
        let (_guard, catalog, data) = locked_personal_read(&state)?;
        owner.recheck(&state)?;
        let sources = if kind == "collections" {
            Default::default()
        } else {
            inspection::held_sources(&state)?
        };
        let context =
            aede_core::query::Context::new(&catalog, &data, &owner.id).with_sources(&sources);
        let mut matches = if kind == "collections" {
            aede_core::search::Matches {
                collections: aede_core::search::collections(&data, &owner.id, &input.q),
                ..Default::default()
            }
        } else if let Some(rule) = structured {
            let tracks = aede_core::query::run(&rule, &context);
            let mut matches = aede_core::search::Matches::default();
            if kind == "albums" {
                let mut seen = std::collections::BTreeSet::new();
                matches.albums = tracks
                    .into_iter()
                    .filter_map(|id| catalog.track(id)?.release_id)
                    .filter(|id| seen.insert(*id))
                    .collect();
            } else {
                matches.tracks = tracks;
            }
            matches
        } else if music::KINDS.contains(&kind.as_str()) {
            aede_core::search::Matches::default()
        } else {
            aede_core::search::catalogue(&context, &input.q)
        };
        let mut groups = serde_json::Map::new();
        let mut music_found = false;
        for category in music::KINDS {
            if kind == category || (kind == "all" && input.music == Some(true)) {
                let rows = music::items(&context, category, &input.q);
                let total = rows.len();
                music_found |= total != 0;
                groups.insert(
                    category.into(),
                    serde_json::json!({
                        "items": rows.into_iter().skip(offset).take(limit).collect::<Vec<_>>(),
                        "total": total, "offset": offset, "limit": limit
                    }),
                );
            }
        }
        // Compare totals before pagination. A page beyond the last exact
        // result must never turn into a different search.
        let mut approximate = false;
        if allow_approximate && !music_found {
            let scope = match kind.as_str() {
                "all"
                    if matches.artists.is_empty()
                        && matches.albums.is_empty()
                        && matches.tracks.is_empty()
                        && matches.collections.is_empty() =>
                {
                    Some(CollectionScope::All)
                }
                "artists" if matches.artists.is_empty() => Some(CollectionScope::Artists),
                "albums" if matches.albums.is_empty() => Some(CollectionScope::Albums),
                "tracks" if matches.tracks.is_empty() => Some(CollectionScope::Tracks),
                _ => None,
            };
            if let Some(scope) = scope {
                matches = aede_core::search::spelling_matches(&context, &input.q, scope);
                approximate = !(matches.artists.is_empty()
                    && matches.albums.is_empty()
                    && matches.tracks.is_empty());
                if approximate {
                    collection_expressions.clear();
                }
            }
        }
        for (name, ids, entity_kind) in [
            ("artists", &matches.artists, EntityKind::Artist),
            ("albums", &matches.albums, EntityKind::Release),
            ("tracks", &matches.tracks, EntityKind::Track),
        ] {
            if kind != "all" && kind != name {
                continue;
            }
            let items = ids
                .iter()
                .skip(offset)
                .take(limit)
                .map(|id| {
                    let reference = EntityRef::of(&catalog, entity_kind, *id)
                        .ok_or_else(unavailable)?
                        .to_token();
                    let (title, detail, release) = match entity_kind {
                        EntityKind::Artist => {
                            let row = catalog.artist(*id).ok_or_else(unavailable)?;
                            (
                                row.name.as_str(),
                                String::new(),
                                catalog
                                    .releases
                                    .iter()
                                    .find(|r| r.album_artist_id == Some(*id))
                                    .map(|r| r.id),
                            )
                        }
                        EntityKind::Release => {
                            let row = catalog.release(*id).ok_or_else(unavailable)?;
                            (
                                row.title.as_str(),
                                row.album_artist_id
                                    .and_then(|id| catalog.artist(id))
                                    .map(|a| a.name.clone())
                                    .unwrap_or_default(),
                                Some(*id),
                            )
                        }
                        _ => {
                            let row = catalog.track(*id).ok_or_else(unavailable)?;
                            (
                                row.title.as_str(),
                                row.release_id
                                    .and_then(|id| catalog.release(id))
                                    .map(|a| a.title.clone())
                                    .unwrap_or_default(),
                                row.release_id,
                            )
                        }
                    };
                    let release = release
                        .and_then(|id| EntityRef::of(&catalog, EntityKind::Release, id))
                        .map(|reference| reference.to_token());
                    Ok(serde_json::json!({
                        "reference": reference, "title": title, "detail": detail, "release": release
                    }))
                })
                .collect::<Result<Vec<_>, ApiError>>()?;
            groups.insert(
                name.into(),
                serde_json::json!({
                    "items": items, "total": ids.len(), "offset": offset, "limit": limit
                }),
            );
        }
        if kind == "all" || kind == "collections" {
            let items = matches
                .collections
                .iter()
                .skip(offset)
                .take(limit)
                .map(|index| {
                    let row = &data.collections[*index];
                    serde_json::json!({
                        "id": row.id, "title": row.name, "detail": "", "release": null
                    })
                })
                .collect::<Vec<_>>();
            groups.insert("collections".into(), serde_json::json!({
                "items": items, "total": matches.collections.len(), "offset": offset, "limit": limit
            }));
        }
        let mut response = serde_json::json!({
                "q": input.q, "kind": kind, "scanned_at": catalog.scanned_at,
                "collection_expressions": collection_expressions,
                "catalog_revision": state.parental.catalog_revision().to_string(), "groups": groups
        });
        if approximate {
            response["approximate"] = true.into();
        }
        owner.admit(&state, Json(response))
    })?
    .await
    .map_err(|_| unavailable())?
}
#[cfg(test)]
#[path = "personal_global_search_tests.rs"]
mod tests;
