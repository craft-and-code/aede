//! Bounded navigation over retained catalogue relationships; no provider reads.
use super::*;
use aede_core::musicbrainz::id_key;
use aede_core::sources::Side;
use serde_json::{Value, json};

const PREVIEW_LIMIT: usize = 100;

pub(super) fn memberships(catalog: &Catalog, sources: &Sources, artist: Id) -> Value {
    memberships_limited(catalog, sources, artist, PREVIEW_LIMIT)
}

pub(super) fn memberships_limited(
    catalog: &Catalog,
    sources: &Sources,
    artist: Id,
    limit: usize,
) -> Value {
    let artists = super::credit_artists::CreditArtists::new(catalog, sources);
    let mut rows = BTreeMap::new();
    for link in sources
        .membership_links(catalog)
        .into_iter()
        .filter(|link| link.trusted && link.artist_id == artist)
    {
        let row = link.membership;
        let side = match row.side {
            Side::Player => "member",
            Side::Group => "group",
        };
        let key = (
            side,
            row.name.clone(),
            row.began.clone(),
            row.mbid.clone(),
            row.ended.clone(),
            row.kind.clone(),
            row.attributes.clone(),
            row.over,
            row.credited_as.clone(),
        );
        let local = artists
            .exact(&row.mbid)
            .and_then(|id| reference(catalog, EntityKind::Artist, id));
        let contributor = (local.is_none()
            && link.source == sources::MUSICBRAINZ
            && aede_core::musicbrainz::valid_id(&row.mbid))
        .then(|| json!({"reference": format!("artist:mbid:{}", row.mbid)}));
        let value = json!({
            "reference": local, "contributor": contributor,
            "name": row.name, "artist_mbid": row.mbid, "credited_as": row.credited_as,
            "side": side, "role": row.kind, "attributes": row.attributes,
            "began": row.began, "ended": row.ended, "over": row.over, "source": link.source,
        });
        rows.entry(key).or_insert(value);
    }
    let total = rows.len();
    json!({"items": rows.into_values().take(limit).collect::<Vec<_>>(), "total": total})
}

type Roles = BTreeMap<Id, BTreeSet<String>>;

pub(super) fn contribution_roles(
    catalog: &Catalog,
    sources: &Sources,
    artist: Id,
    include_principal: bool,
) -> (Roles, Roles) {
    let artists = super::credit_artists::CreditArtists::new(catalog, sources);
    let mut tracks = Roles::new();
    let mut editions = Roles::new();
    let mut contextual_tracks = BTreeMap::<Id, BTreeSet<Id>>::new();
    let own_release = |release: Option<Id>| {
        release
            .and_then(|id| catalog.release(id))
            .and_then(|row| row.album_artist_id)
            == Some(artist)
    };
    let mut add_track = |id: Id, role: &str| {
        if let Some(track) = catalog.track(id)
            && (include_principal || role != "main" || !own_release(track.release_id))
        {
            tracks.entry(id).or_default().insert(role.into());
        }
    };
    for credit in catalog.credits.iter().filter(|row| row.artist_id == artist) {
        match credit.entity_kind {
            EntityKind::Track => {
                add_track(credit.entity_id, &credit.role);
                if let Some(track) = catalog.track(credit.entity_id) {
                    contextual_tracks
                        .entry(track.recording_id)
                        .or_default()
                        .insert(track.id);
                }
            }
            EntityKind::Release
                if credit.role != "main" || !own_release(Some(credit.entity_id)) =>
            {
                editions
                    .entry(credit.entity_id)
                    .or_default()
                    .insert(credit.role.clone());
            }
            EntityKind::Recording => {
                for id in catalog.tracks_of_recording(credit.entity_id) {
                    add_track(id, &credit.role);
                }
            }
            EntityKind::Work => {
                if let Some(work) = catalog.work(credit.entity_id) {
                    for &recording in &work.recording_ids {
                        for id in catalog.tracks_of_recording(recording) {
                            add_track(id, &credit.role);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let sourced = sources.credit_links(catalog);
    let mut by_recording = BTreeMap::<Id, Vec<_>>::new();
    for link in sourced.iter().filter(|link| link.trusted && !link.excluded) {
        let exact = artists.credit(&link.credit) == Some(artist);
        for &recording in &*link.applicable_recording_ids {
            if exact {
                for id in catalog.tracks_of_recording(recording) {
                    add_track(id, &link.credit.role);
                }
            } else if link.source == sources::MUSICBRAINZ
                && contextual_tracks.contains_key(&recording)
            {
                by_recording
                    .entry(recording)
                    .or_default()
                    .push(&link.credit);
            }
        }
    }
    // Index only locally credited placements with evidence needing a contextual link.
    let relevant: BTreeSet<_> = by_recording
        .keys()
        .flat_map(|id| &contextual_tracks[id])
        .copied()
        .collect();
    let mut local = BTreeMap::<Id, Vec<_>>::new();
    for row in catalog
        .credits
        .iter()
        .filter(|row| row.entity_kind == EntityKind::Track && relevant.contains(&row.entity_id))
    {
        local.entry(row.entity_id).or_default().push(row);
    }
    for (recording, links) in by_recording {
        for id in &contextual_tracks[&recording] {
            let context = artists.contextual(
                local.get(id).into_iter().flatten().copied(),
                links.iter().copied(),
            );
            for link in &links {
                if context.get(aede_core::musicbrainz::id_key(&link.artist_mbid).as_ref())
                    == Some(&artist)
                {
                    add_track(*id, &link.role);
                }
            }
        }
    }
    for link in sources.edition_credit_links(catalog) {
        if link.trusted && !link.excluded && artists.credit(&link.credit) == Some(artist) {
            editions
                .entry(link.release_id)
                .or_default()
                .insert(link.credit.role);
        }
    }
    (tracks, editions)
}

pub(super) fn contributions(catalog: &Catalog, sources: &Sources, artist: Id) -> Value {
    contributions_limited(catalog, sources, artist, PREVIEW_LIMIT)
}

pub(super) fn contributions_limited(
    catalog: &Catalog,
    sources: &Sources,
    artist: Id,
    limit: usize,
) -> Value {
    let (tracks, editions) = contribution_roles(catalog, sources, artist, false);
    let track_total = tracks.len();
    let edition_total = editions.len();
    let tracks: Vec<_> = tracks
        .into_iter()
        .filter_map(|(id, roles)| {
            let mut row = track_row(catalog, id)?;
            row["roles"] = json!(roles);
            Some(row)
        })
        .take(limit)
        .collect();
    let editions: Vec<_> = editions
        .into_iter()
        .filter_map(|(id, roles)| {
            Some(json!({
                "reference": reference(catalog, EntityKind::Release, id)?,
                "title": catalog.release(id)?.title, "roles": roles,
            }))
        })
        .take(limit)
        .collect();
    json!({"tracks": {"items": tracks, "total": track_total}, "editions": {"items": editions, "total": edition_total}})
}

pub(super) fn versions(catalog: &Catalog, sources: &Sources, track: Id) -> Result<Value, ApiError> {
    let track = catalog.track(track).ok_or_else(unavailable)?;
    let current = catalog
        .recording(track.recording_id)
        .ok_or_else(unavailable)?;
    let source_links = sources.work_links(catalog);
    let canonical = current
        .work_ids
        .iter()
        .filter_map(|&id| catalog.work(id))
        .map(|work| id_key(&work.mbid));
    let works: BTreeSet<_> = canonical
        .chain(
            source_links
                .iter()
                .filter(|link| link.trusted && link.recording_id == current.id)
                .map(|link| id_key(&link.work.mbid)),
        )
        .collect();
    let mut others = BTreeMap::<Id, BTreeSet<&str>>::new();
    for work in catalog
        .works
        .iter()
        .filter(|work| works.contains(id_key(&work.mbid).as_ref()))
    {
        for &id in &work.recording_ids {
            others.entry(id).or_default();
        }
    }
    for link in source_links
        .iter()
        .filter(|link| link.trusted && works.contains(id_key(&link.work.mbid).as_ref()))
    {
        others.entry(link.recording_id).or_default().extend(
            link.work
                .attributes
                .iter()
                .map(|attribute| attribute.name.as_str()),
        );
    }
    others.remove(&current.id);
    let same: Vec<_> = current
        .track_ids
        .iter()
        .copied()
        .filter(|&id| id != track.id)
        .collect();
    let same_total = same.len();
    let same: Vec<_> = same
        .into_iter()
        .filter_map(|id| track_row(catalog, id))
        .take(PREVIEW_LIMIT)
        .collect();
    let other_total = others
        .keys()
        .filter_map(|&id| catalog.recording(id))
        .map(|recording| recording.track_ids.len())
        .sum::<usize>();
    let other: Vec<_> = others
        .iter()
        .flat_map(|(&id, qualifiers)| {
            catalog
                .recording(id)
                .into_iter()
                .flat_map(|recording| &recording.track_ids)
                .filter_map(move |&id| {
                    let mut row = track_row(catalog, id)?;
                    row["qualifiers"] = json!(qualifiers);
                    Some(row)
                })
        })
        .take(PREVIEW_LIMIT)
        .collect();
    Ok(
        json!({"same_recording": {"items": same, "total": same_total}, "same_work": {"items": other, "total": other_total}}),
    )
}

fn track_row(catalog: &Catalog, id: Id) -> Option<Value> {
    let track = catalog.track(id)?;
    let album = track.release_id.and_then(|id| catalog.release(id));
    Some(json!({
        "reference": reference(catalog, EntityKind::Track, id)?,
        "title": track.title,
        "album_title": album.map(|release| &release.title),
        "release": album.and_then(|release| reference(catalog, EntityKind::Release, release.id)),
    }))
}
