//! Optional current-catalogue artwork, never a filename/folder heuristic.
use super::*;

#[derive(Clone, Serialize)]
pub(super) struct Artwork {
    pub(super) albums: Vec<String>,
    pub(super) album_count: usize,
}

pub(super) fn for_tracks(catalog: &Catalog, tracks: &[Id]) -> Option<Artwork> {
    if tracks.is_empty() || tracks.len() > 4096 {
        return None;
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut albums = Vec::new();
    for track in tracks {
        let release = catalog.track(*track)?.release_id?;
        catalog.release(release)?;
        if seen.insert(release) && albums.len() < 4 {
            albums.push(EntityRef::of(catalog, EntityKind::Release, release)?.to_token());
        }
    }
    Some(Artwork {
        albums,
        album_count: seen.len(),
    })
}

#[cfg(test)]
#[path = "personal_m3u_artwork_tests.rs"]
mod tests;
