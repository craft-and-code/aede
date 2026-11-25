//! Lightweight ordered track pages; retained analyses are read on demand.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Parameters {
    #[serde(rename = "ref")]
    reference: Option<String>,
    q: Option<String>,
    artist: Option<String>,
    browse: Option<String>,
    histogram: Option<bool>,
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
    let filter = query
        .browse
        .as_deref()
        .map(|rule| {
            aede_core::query::browse::TrackFilter::from_browse(rule)
                .map_err(|err| invalid_query(err.to_string()))
        })
        .transpose()?;
    let histogram = query.histogram.unwrap_or(false);
    if (filter.is_some()
        && (query.reference.is_some() || query.artist.is_some() || query.q.is_some()))
        || (query.histogram.is_some() && filter.is_none())
    {
        return Err(invalid_query(
            "browse filters cannot be combined with other track selectors",
        ));
    }
    let release = parse_reference(query.reference.as_deref(), EntityKind::Release)?;
    let artist = parse_reference(query.artist.as_deref(), EntityKind::Artist)?;
    if crate::parental::supervised(&state) {
        runtime::ensure_graph(&state).await?;
    }
    inspection::inspect(state, move |state| {
        if let Some(value) = runtime::sqlite_page(state, |reader| {
            let search = query.q.as_deref().unwrap_or_default();
            let read_failed = runtime::sqlite_read_failed;
            let value = if let Some(release) = &release {
                let (catalog, _) = reader
                    .release_tracks(&release.key, Some(&state.data_dir))
                    .map_err(read_failed)?
                    .ok_or_else(missing_reference)?;
                let artist_token = if let Some(artist) = &artist {
                    let id = reader
                        .artist_id(&artist.key)
                        .map_err(read_failed)?
                        .ok_or_else(missing_reference)?;
                    if let Some(reference) = catalog::reference(&catalog, EntityKind::Artist, id) {
                        Some(reference)
                    } else {
                        let mut page = listing(
                            &catalog,
                            query.reference.as_deref(),
                            offset,
                            limit,
                            None,
                            None,
                            Some(&state.lyrics_timing),
                        )?;
                        page["items"] = json!([]);
                        page["total"] = json!(0);
                        return Ok(stamp(page, reader.revision));
                    }
                } else {
                    None
                };
                listing(
                    &catalog,
                    query.reference.as_deref(),
                    offset,
                    limit,
                    query.q.as_deref(),
                    artist_token.as_deref(),
                    Some(&state.lyrics_timing),
                )?
            } else {
                let (page, bins) = if let Some(artist) = &artist {
                    let page = reader
                        .artist_tracks(&state.data_dir, &artist.key, search, offset, limit)
                        .map_err(read_failed)?
                        .ok_or_else(missing_reference)?;
                    (page, None)
                } else if let Some(filter) = &filter {
                    reader
                        .tracks_filtered(&state.data_dir, offset, limit, filter, histogram)
                        .map_err(read_failed)?
                } else {
                    (
                        reader
                            .tracks(&state.data_dir, offset, limit, search)
                            .map_err(read_failed)?,
                        None,
                    )
                };
                let mut value = render_rows(&page.catalog, &page.ids, 0, limit, None)?;
                value["offset"] = json!(offset);
                value["total"] = json!(page.total);
                if let Some(bins) = bins {
                    value["histogram"] = json!(bins);
                }
                value
            };
            Ok(stamp(value, reader.revision))
        })? {
            return Ok(value);
        }
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        if let Some(filter) = &filter {
            let (rows, bins) = filter.select(catalog, histogram);
            let mut page = render_rows(catalog, &rows, offset, limit, None)?;
            if let Some(bins) = bins {
                page["histogram"] = json!(bins);
            }
            return Ok(page);
        }
        listing(
            catalog,
            query.reference.as_deref(),
            offset,
            limit,
            query.q.as_deref(),
            query.artist.as_deref(),
            release.as_ref().map(|_| state.lyrics_timing.as_ref()),
        )
    })
    .await
}
fn stamp(mut value: Value, revision: i64) -> Value {
    value["tracks_on_demand"] = json!(true);
    value["tracks_revision"] = json!(revision.to_string());
    value["catalog_revision"] = value["tracks_revision"].clone();
    value
}

fn missing_reference() -> ApiError {
    error(
        StatusCode::NOT_FOUND,
        "entity_not_found",
        "no entity matches this reference in the current catalog",
    )
}

fn parse_reference(token: Option<&str>, kind: EntityKind) -> Result<Option<EntityRef>, ApiError> {
    token
        .map(|token| {
            if token.len() > MAX_REFERENCE_BYTES {
                return Err(invalid_query("reference is too long"));
            }
            EntityRef::parse_token(token)
                .filter(|r| r.kind == kind && !r.key.trim().is_empty())
                .ok_or_else(|| {
                    invalid_query(format!("filter must be a {} reference", kind.as_str()))
                })
        })
        .transpose()
}
#[cfg(test)]
pub(super) fn page(
    catalog: &Catalog,
    token: &str,
    offset: usize,
    limit: usize,
) -> Result<Value, ApiError> {
    listing(catalog, Some(token), offset, limit, None, None, None)
}
pub(crate) fn listing(
    c: &Catalog,
    token: Option<&str>,
    offset: usize,
    limit: usize,
    query: Option<&str>,
    artist: Option<&str>,
    timing: Option<&aede_core::lyrics::TimingCache>,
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
    let mut page = render_rows(c, &rows, offset, limit, timing)?;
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
    timing: Option<&aede_core::lyrics::TimingCache>,
) -> Result<Value, ApiError> {
    let items = rows.iter().skip(offset).take(limit).map(|id| {
        let track = c.track(*id).ok_or_else(unavailable)?;
        let file = c.file_of_track(track).ok_or_else(unavailable)?;
        let release = track.release_id.and_then(|id| c.release(id));
        let reference = release.map(|r| reference_of(c, EntityKind::Release, r.id)).transpose()?;
        let analyses: Vec<_> = c.analyses_of(&file).filter(|record| record.source == "flaccompagnon").collect();
        let (lyrics_available, lyrics_synced) = super::lyrics::presentation_state(c, track, &file, timing);
        let mut row = json!({
            "reference":reference_of(c,EntityKind::Track,*id)?, "title":track.title,
            "release":reference,
            "album":release.zip(reference.as_deref()).map(|(release, reference)| super::playback_album(c, release, reference)),
            "album_title":release.map(|r| r.title.as_str()),
            "disc_no":track.disc_no,"track_no":track.track_no,
            "album_position":release.and_then(|r| r.track_ids.iter().position(|id| *id == track.id)).map(|p| p+1),
            "duration_ms":track.duration_ms,
            "source_file":{"id":file.id,"bytes":file.size},
            "image_member":track.image_member,
            "analysis_current":track.sacd.is_none() && track.image_member.is_none() && super::analysis_coverage::status(&file, (!analyses.is_empty()).then_some(&analyses)) == "current",
            "analysis_available":track.sacd.is_none() && track.image_member.is_none() && c.analyses_of(&file).next().is_some(),
            "lyrics_available":lyrics_available,
            "spectrum_available":track.sacd.is_none() && track.image_member.is_none() && aede_core::spectrum::picture_for(Path::new(&file.path)).is_file()
        });
        if let Some(synced) = lyrics_synced {
            row["lyrics_synced"] = json!(synced);
        }
        let (container, codec, sample_rate, bit_depth) = source_format(&file.properties);
        if !container.is_empty() || !codec.is_empty() || sample_rate.is_some() || bit_depth.is_some() {
            row["audio_format"] = json!({
                "container": container, "codec": codec, "sample_rate": sample_rate, "bit_depth": bit_depth
            });
        }
        Ok(row)
    }).collect::<Result<Vec<_>,ApiError>>()?;
    Ok(
        json!({"items":items,"total":rows.len(),"offset":offset,"limit":limit,"scanned_at":c.scanned_at}),
    )
}
