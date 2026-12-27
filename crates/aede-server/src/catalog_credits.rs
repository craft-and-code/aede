//! Project existing trusted recording/work evidence without creating catalogue artists or credits.
use super::*;
use aede_core::musicbrainz;
use serde_json::{Value, json};
use std::collections::btree_map::Entry;

#[derive(Serialize)]
pub(super) struct TrackCredits {
    pub(super) external_credits: Vec<Value>,
    credit_status: &'static str,
}

pub(super) fn for_track(
    catalog: &Catalog,
    sources: &Sources,
    requested: &EntityRef,
) -> Result<TrackCredits, ApiError> {
    let track = requested
        .resolve(catalog)
        .and_then(|id| catalog.track(id))
        .ok_or_else(unavailable)?;
    let recording = track.recording_id;
    let links = sources.credit_links(catalog);
    let relevant = links.iter().filter(|link| {
        link.trusted && !link.excluded && link.applicable_recording_ids.contains(&recording)
    });
    let rows = external_rows(
        catalog,
        sources,
        EntityKind::Track,
        Some(track.id),
        relevant.map(|link| {
            (
                &link.credit,
                link.source.as_str(),
                link.fetched_at,
                link.work.as_ref(),
            )
        }),
    );
    let credit_status = if rows.is_empty() {
        use aede_core::credit_coverage::{CreditStatus, recording as coverage};
        match coverage(catalog, sources, recording).map(|row| row.status) {
            Some(CreditStatus::Credited) => "hidden",
            Some(status) => status.as_str(),
            None => "unidentified",
        }
    } else {
        "credited"
    };
    Ok(TrackCredits {
        external_credits: rows,
        credit_status,
    })
}

pub(super) fn external_rows<'a>(
    catalog: &Catalog,
    sources: &Sources,
    kind: EntityKind,
    id: Option<Id>,
    credits: impl Iterator<
        Item = (
            &'a aede_core::sources::CreditLink,
            &'a str,
            u64,
            Option<&'a aede_core::sources::WorkLink>,
        ),
    > + Clone,
) -> Vec<Value> {
    let artists = super::credit_artists::CreditArtists::new(catalog, sources);
    let contextual = artists.contextual(
        catalog
            .credits
            .iter()
            .filter(|credit| credit.entity_kind == kind && Some(credit.entity_id) == id),
        credits
            .clone()
            .filter(|(_, source, _, _)| *source == sources::MUSICBRAINZ)
            .map(|(credit, _, _, _)| credit),
    );
    let mut unique = BTreeMap::<String, (u64, Value)>::new();
    for (credit, source, fetched_at, work) in credits {
        let reference = artists
            .credit(credit)
            .or_else(|| {
                contextual
                    .get(musicbrainz::id_key(&credit.artist_mbid).as_ref())
                    .copied()
            })
            .and_then(|id| crate::catalog::reference(catalog, EntityKind::Artist, id));
        let contributor = (reference.is_none() && musicbrainz::valid_id(&credit.artist_mbid))
            .then(|| json!({"reference":format!("artist:mbid:{}", credit.artist_mbid)}));
        let row = json!({
            "reference": reference,
            "contributor": contributor,
            "artist_mbid": credit.artist_mbid,
            "name": credit.artist_name,
            "role": credit.role,
            "role_id": credit.role_id,
            "relation_id": credit.relation_id,
            "direction": credit.direction,
            "credited_as": credit.credited_as,
            "attributes": credit.attributes.iter().map(|attribute| json!({
                "id": attribute.id, "name": attribute.name, "value": attribute.value,
                "credited_as": attribute.credited_as,
            })).collect::<Vec<_>>(),
            "began": credit.began,
            "ended": credit.ended,
            "over": credit.over,
            "order": credit.order,
            "source": source,
            "work": work.map(|work| json!({"mbid":work.mbid,"title":work.title,
                "reference":musicbrainz::valid_id(&work.mbid).then(|| format!("work:{}",work.mbid))})),
        });
        // The same work can be observed through several local placements.
        // Collapse identical evidence while preserving distinct sources and wordings.
        match unique.entry(external_credit_key(&row, source)) {
            Entry::Vacant(entry) => {
                entry.insert((fetched_at, row));
            }
            Entry::Occupied(mut entry) => {
                let (previous_time, previous_row) = entry.get();
                if fetched_at > *previous_time
                    || (fetched_at == *previous_time
                        && row.to_string().cmp(&previous_row.to_string()).is_lt())
                {
                    entry.insert((fetched_at, row));
                }
            }
        }
    }
    let mut rows: Vec<_> = unique
        .into_values()
        .map(|(fetched_at, mut row)| {
            row["fetched_at"] = fetched_at.into();
            row
        })
        .collect();
    rows.sort_by(|a, b| {
        (
            !a["work"].is_null(),
            a["order"].as_u64().unwrap_or(u64::MAX),
            a["role"].as_str(),
            a["name"].as_str(),
        )
            .cmp(&(
                !b["work"].is_null(),
                b["order"].as_u64().unwrap_or(u64::MAX),
                b["role"].as_str(),
                b["name"].as_str(),
            ))
    });
    rows
}

fn external_credit_key(row: &Value, source: &str) -> String {
    if source != sources::MUSICBRAINZ {
        return row.to_string();
    }

    // Compare UUIDs case-insensitively while retaining the selected evidence as supplied.
    let mut key = row.clone();
    for field in ["artist_mbid", "role_id", "relation_id"] {
        normalize_uuid(&mut key[field]);
    }
    if let Some(attributes) = key["attributes"].as_array_mut() {
        for attribute in attributes {
            normalize_uuid(&mut attribute["id"]);
        }
    }
    if key["contributor"].is_object() {
        let artist = key["artist_mbid"].as_str().unwrap_or_default();
        key["contributor"]["reference"] = format!("artist:mbid:{artist}").into();
    }
    if key["work"].is_object() {
        normalize_uuid(&mut key["work"]["mbid"]);
        if key["work"]["reference"].is_string() {
            let work = key["work"]["mbid"].as_str().unwrap_or_default();
            key["work"]["reference"] = format!("work:{work}").into();
        }
    }
    key.to_string()
}

fn normalize_uuid(value: &mut Value) {
    if let Some(id) = value.as_str()
        && let std::borrow::Cow::Owned(lowercase) = musicbrainz::id_key(id)
    {
        *value = lowercase.into();
    }
}

pub(super) fn for_edition(
    catalog: &Catalog,
    sources: &Sources,
    requested: &EntityRef,
) -> Result<Value, ApiError> {
    let id = requested.resolve(catalog).ok_or_else(unavailable)?;
    let release = catalog.release(id).ok_or_else(unavailable)?;
    let reference = EntityRef::of(catalog, EntityKind::Release, id).ok_or_else(unavailable)?;
    let first_release = sources
        .edition_sources_for(catalog, id)
        .get(id, sources::MUSICBRAINZ)
        .filter(|record| sources.is_trusted(catalog, record))
        .and_then(|record| match &record.facts {
            Facts::Release(facts) => facts
                .first_released
                .as_deref()
                .map(|date| json!({"date": date, "source": record.source})),
            _ => None,
        });
    let links = sources.edition_credit_links_for(catalog, &reference);
    let external = external_rows(
        catalog,
        sources,
        EntityKind::Release,
        Some(id),
        links
            .iter()
            .filter(|link| link.release_id == id && link.trusted && !link.excluded)
            .map(|link| (&link.credit, link.source.as_str(), link.fetched_at, None)),
    );
    let credit_status = if external.is_empty() {
        match aede_core::credit_coverage::edition(catalog, sources, id)
            .map(|coverage| coverage.status)
        {
            Some(aede_core::credit_coverage::CreditStatus::Credited) => "hidden",
            Some(status) => status.as_str(),
            None => "unidentified",
        }
    } else {
        "credited"
    };
    Ok(json!({
        "date": release.date, "first_release": first_release, "media": release.media,
        "catalog_number": release.catalog_number, "barcode": release.barcode,
        "release_mbid": release.mbid, "release_group_mbid": release.release_group_mbid,
        "credits": crate::catalog::local_credits(catalog, EntityKind::Release, id)?,
        "external_credits": external, "credit_status": credit_status,
    }))
}

pub(super) fn edition_with_coverage(
    catalog: &Catalog,
    sources: &Sources,
    requested: &EntityRef,
) -> Result<Value, ApiError> {
    use aede_core::credit_coverage;
    let mut row = for_edition(catalog, sources, requested)?;
    let id = requested.resolve(catalog).ok_or_else(unavailable)?;
    if let (Some(edition), Some(recordings)) = (
        credit_coverage::edition(catalog, sources, id),
        credit_coverage::release_recordings(catalog, sources, id),
    ) {
        row["credit_coverage"] = json!({
            "recordings": recordings,
            "edition_status": edition.status.as_str(),
            "manual_edition_credits": edition.manual_credits,
        });
    }
    Ok(row)
}
