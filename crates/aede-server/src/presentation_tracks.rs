//! Lightweight ordered track pages; retained analyses are read on demand.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Parameters {
    #[serde(rename = "ref")]
    reference: Option<String>,
    q: Option<String>,
    artist: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
}
pub(super) async fn list(
    State(state): State<ApiState>,
    query: Result<Query<Parameters>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(query) = query.map_err(|e| invalid_query(e.body_text()))?;
    let (offset, limit) = bounds(Ok(Query(Paging {
        offset: query.offset,
        limit: query.limit,
    })))?;
    if query.q.as_ref().is_some_and(|q| q.len() > 1024) {
        return Err(invalid_query("track search is too long"));
    }
    let global = query.reference.is_none() && query.artist.is_none();
    if !global || crate::parental::supervised(&state) {
        runtime::ensure_graph(&state).await?;
    }
    inspection::inspect(state, move |state| {
        if global
            && let Some(value) = runtime::sqlite_page(state, |reader| {
                let page = reader
                    .tracks(
                        &state.data_dir,
                        offset,
                        limit,
                        query.q.as_deref().unwrap_or_default(),
                    )
                    .map_err(runtime::sqlite_read_failed)?;
                let mut value = render_rows(&page.catalog, &page.ids, 0, limit)?;
                value["offset"] = json!(offset);
                value["total"] = json!(page.total);
                value["tracks_on_demand"] = json!(true);
                value["tracks_revision"] = json!(reader.revision.to_string());
                value["catalog_revision"] = value["tracks_revision"].clone();
                Ok(value)
            })?
        {
            return Ok(value);
        }
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        listing(
            catalog,
            query.reference.as_deref(),
            offset,
            limit,
            query.q.as_deref(),
            query.artist.as_deref(),
        )
    })
    .await
}
#[cfg(test)]
pub(super) fn page(
    catalog: &Catalog,
    token: &str,
    offset: usize,
    limit: usize,
) -> Result<Value, ApiError> {
    listing(catalog, Some(token), offset, limit, None, None)
}
pub(crate) fn listing(
    c: &Catalog,
    token: Option<&str>,
    offset: usize,
    limit: usize,
    query: Option<&str>,
    artist: Option<&str>,
) -> Result<Value, ApiError> {
    let mut ids: Vec<_> = if let Some(token) = token {
        if token.len() > MAX_REFERENCE_BYTES {
            return Err(invalid_query("reference is too long"));
        }
        let id = catalog::filter_reference(c, token, EntityKind::Release)?;
        c.release(id).ok_or_else(unavailable)?.track_ids.clone()
    } else {
        c.tracks.iter().map(|t| t.id).collect()
    };
    if let Some(token) = artist {
        if token.len() > MAX_REFERENCE_BYTES {
            return Err(invalid_query("artist reference is too long"));
        }
        let artist = catalog::filter_reference(c, token, EntityKind::Artist)?;
        let credited: std::collections::HashSet<_> = c
            .credits
            .iter()
            .filter(|credit| credit.artist_id == artist && credit.entity_kind == EntityKind::Track)
            .map(|credit| credit.entity_id)
            .collect();
        ids.retain(|id| credited.contains(id));
    }
    let query = query
        .map(aede_core::text::normalize)
        .filter(|q| !q.is_empty());
    // A search visits each credit once rather than rescanning the credit table per track.
    let mut credited = std::collections::HashSet::new();
    if let Some(query) = &query {
        let artists: std::collections::HashSet<_> = c
            .artists
            .iter()
            .filter(|a| aede_core::text::normalize(&a.name).contains(query))
            .map(|a| a.id)
            .collect();
        for credit in &c.credits {
            if credit.entity_kind == EntityKind::Track
                && (artists.contains(&credit.artist_id)
                    || aede_core::text::normalize(&credit.role).contains(query))
            {
                credited.insert(credit.entity_id);
            }
        }
    }
    let rows: Vec<_> = ids
        .into_iter()
        .filter(|id| {
            c.track(*id).is_some_and(|t| {
                query.as_ref().is_none_or(|q| {
                    store::sqlite::track_search_fields(c, t)
                        .any(|field| text::normalize(field).contains(q))
                        || credited.contains(id)
                })
            })
        })
        .collect();
    let mut page = render_rows(c, &rows, offset, limit)?;
    if let Some(token) = token {
        let id = catalog::filter_reference(c, token, EntityKind::Release)?;
        let release = c.release(id).ok_or_else(unavailable)?;
        let discs: std::collections::BTreeSet<_> = release
            .track_ids
            .iter()
            .filter_map(|id| c.track(*id))
            .map(|track| track.disc_no.filter(|n| *n > 0))
            .collect();
        page["storage"] = json!({
            "total_bytes":c.release_source_bytes(id,None),
            "discs":discs.into_iter().map(|disc|json!({"disc":disc,"bytes":c.release_source_bytes(id,Some(disc))})).collect::<Vec<_>>()
        });
    }
    Ok(page)
}

pub(crate) fn render_rows(
    c: &Catalog,
    rows: &[Id],
    offset: usize,
    limit: usize,
) -> Result<Value, ApiError> {
    let items = rows.iter().skip(offset).take(limit).map(|id| {
        let track = c.track(*id).ok_or_else(unavailable)?;
        let file = c.file_of_track(track).ok_or_else(unavailable)?;
        let release = track.release_id.and_then(|id| c.release(id));
        let reference = release.map(|r| reference_of(c, EntityKind::Release, r.id)).transpose()?;
        let analyses: Vec<_> = c.analyses_of(&file).filter(|record| record.source == "flaccompagnon").collect();
        Ok(json!({
            "reference":reference_of(c,EntityKind::Track,*id)?, "title":track.title,
            "release":reference,
            "album":release.zip(reference.as_deref()).map(|(release, reference)| super::playback_album(c, release, reference)),
            "album_title":release.map(|r| r.title.as_str()),
            "disc_no":track.disc_no,"track_no":track.track_no,
            "album_position":release.and_then(|r| r.track_ids.iter().position(|id| *id == track.id)).map(|p| p+1),
            "duration_ms":track.duration_ms,
            "image_member":track.image_member,
            "analysis_current":track.sacd.is_none() && track.image_member.is_none() && super::analysis_coverage::status(&file, (!analyses.is_empty()).then_some(&analyses)) == "current",
            "analysis_available":track.sacd.is_none() && track.image_member.is_none() && c.analyses_of(&file).next().is_some(),
            "lyrics_available":track.sacd.is_none() && aede_core::lyrics::has_source(Path::new(&file.path), file.first_tag("lyrics"), file.lyrics_path.as_deref().map(Path::new)),
            "spectrum_available":track.sacd.is_none() && track.image_member.is_none() && aede_core::spectrum::picture_for(Path::new(&file.path)).is_file()
        }))
    }).collect::<Result<Vec<_>,ApiError>>()?;
    Ok(
        json!({"items":items,"total":rows.len(),"offset":offset,"limit":limit,"scanned_at":c.scanned_at}),
    )
}
