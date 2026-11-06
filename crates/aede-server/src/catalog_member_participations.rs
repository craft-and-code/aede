//! A member's explicit track credits, collapsed only for fully covered local editions.
use super::*;
use crate::catalog_commands::credit_artists::CreditArtists;

const PAGE_SIZE: usize = 50;

pub(super) fn page(
    catalog: &Catalog,
    sources: &Sources,
    requested: &EntityRef,
    offset: usize,
) -> Result<Value, ApiError> {
    let mbid = requested
        .key
        .strip_prefix("mbid:")
        .filter(|id| aede_core::musicbrainz::valid_id(id));
    let local = match mbid {
        Some(mbid) => CreditArtists::new(catalog, sources).exact(mbid),
        None => requested.resolve(catalog),
    };
    let (mut card, tracks) = if let Some(artist) = local.and_then(|id| catalog.artist(id)) {
        let (tracks, _) = crate::catalog_commands::music_links::contribution_roles(
            catalog, sources, artist.id, true,
        );
        let mut value = card(requested, &artist.name, artist.mbid.as_deref(), vec![]);
        value["artist"] =
            json!(reference(catalog, EntityKind::Artist, artist.id).ok_or_else(unavailable)?);
        (value, tracks.into_keys().collect::<BTreeSet<_>>())
    } else {
        let mbid = mbid.ok_or_else(missing)?;
        let artist = aede_core::contributors::sourced_by_mbid(catalog, sources, mbid);
        let name = artist
            .as_ref()
            .map(|artist| artist.name.clone())
            .or_else(|| member_name(catalog, sources, mbid))
            .ok_or_else(missing)?;
        let tracks = artist
            .into_iter()
            .flat_map(|artist| artist.recording_ids)
            .flat_map(|id| catalog.tracks_of_recording(id))
            .collect();
        (card(requested, &name, Some(mbid), vec![]), tracks)
    };
    let complete: BTreeSet<_> = tracks
        .iter()
        .filter_map(|&id| catalog.track(id)?.release_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|&id| {
            catalog.release(id).is_some_and(|release| {
                !release.track_ids.is_empty()
                    && release.track_ids.iter().all(|id| tracks.contains(id))
            })
        })
        .collect();
    let selection: Vec<_> = complete
        .iter()
        .map(|&id| (EntityKind::Release, id, "album"))
        .chain(tracks.iter().filter_map(|&id| {
            let track = catalog.track(id)?;
            (!track
                .release_id
                .is_some_and(|release| complete.contains(&release)))
            .then_some((EntityKind::Track, id, "track"))
        }))
        .collect();
    let total = selection.len();
    let items = selection
        .into_iter()
        .skip(offset)
        .take(PAGE_SIZE)
        .map(|(kind, id, presentation)| {
            let mut row = named(catalog, kind, id).ok_or_else(unavailable)?;
            row["kind"] = json!(presentation);
            Ok(row)
        })
        .collect::<Result<Vec<_>, ApiError>>()?;
    card["participations"] = json!({"items":items,"offset":offset,"limit":PAGE_SIZE,"total":total});
    Ok(card)
}
