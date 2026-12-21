//! Shared album/discography destinations for the CLI and explicit server publication.
use super::Style;
use crate::model::{Catalog, Id};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
/// Explicit folder-publication scope; legacy callers retain both destinations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublicationScope {
    /// Only the selected album folder.
    Album,
    /// Only the principal artist's shared folder.
    Artist,
    /// Album and artist folders.
    #[default]
    Both,
}
impl PublicationScope {
    /// Parse the shared CLI/API spelling without changing legacy defaults.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "album" => Some(Self::Album),
            "artist" => Some(Self::Artist),
            "both" => Some(Self::Both),
            _ => None,
        }
    }
    /// Stable CLI/API spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Album => "album",
            Self::Artist => "artist",
            Self::Both => "both",
        }
    }
}
/// Build exact album/artist destinations without applying personal inclusion rules.
pub fn publication(
    catalog: &Catalog,
    release_id: Id,
    scope: PublicationScope,
) -> Result<BTreeMap<PathBuf, Vec<Id>>, String> {
    let release = catalog.release(release_id).ok_or("album unavailable")?;
    let folder = PathBuf::from(&release.folder);
    let mut selected = BTreeMap::new();
    if scope != PublicationScope::Artist {
        selected.insert(
            folder.clone(),
            albums(catalog, &[])
                .remove(&folder)
                .ok_or("album unavailable")?,
        );
    }
    if scope != PublicationScope::Album {
        if let Some(artist) = release.album_artist_id {
            let releases: Vec<_> = catalog
                .releases
                .iter()
                .filter(|row| row.album_artist_id == Some(artist))
                .collect();
            if let Some(folder) = crate::coverart::shared_artist_folder(&releases)
                && let Some(tracks) = discographies(catalog, &[]).remove(&folder)
            {
                selected.entry(folder).or_insert(tracks);
            }
        }
        if scope == PublicationScope::Artist && selected.is_empty() {
            return Err("artist playlist folder unavailable".into());
        }
    }
    Ok(selected)
}
fn in_scope(path: &str, scope: &[String]) -> bool {
    scope.is_empty() || scope.iter().any(|root| crate::text::is_under(path, root))
}
fn lines(text: &str) -> usize {
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .count()
}
/// One playlist per album folder, holding that album in its own order.
pub fn albums(catalog: &Catalog, scope: &[String]) -> BTreeMap<PathBuf, Vec<Id>> {
    let mut by_folder: BTreeMap<PathBuf, Vec<Id>> = BTreeMap::new();
    for release in &catalog.releases {
        if !in_scope(&release.folder, scope) {
            continue;
        }
        // A box set laid out as `Album/Disc 1`, `Album/Disc 2` is *one*
        // release living in the parent, so its playlist goes there and spans
        // the discs — which is exactly the file somebody wants when the tracks
        // are numbered 1..17 twice over.
        let folder = PathBuf::from(&release.folder);
        by_folder
            .entry(folder)
            .or_default()
            .extend(&release.track_ids);
    }
    by_folder
}

/// Render one deduplicated relative-path playlist per physical folder.
pub fn render_folders(
    catalog: &Catalog,
    folders: BTreeMap<PathBuf, Vec<Id>>,
    style: Style,
) -> Result<Vec<(PathBuf, String)>, String> {
    let mut out = Vec::new();
    for (folder, mut tracks) in folders {
        let mut seen = std::collections::BTreeSet::new();
        tracks.retain(|id| seen.insert(*id));
        let text = super::try_render(catalog, &tracks, Some(&folder), style)?;
        if lines(&text) == 0 {
            continue;
        }
        out.push((folder.join(super::file_name(&folder)), text));
    }
    Ok(out)
}

/// One playlist per artist folder, holding every album of that artist in order.
///
/// The artist folder is not a thing the catalog holds — it is inferred as the
/// folder every one of that artist's albums sits in. Where they do not share
/// one, or share only a watched root, nothing is written: a library laid out
/// flat would otherwise get one playlist per artist dumped in its root, which
/// is not tidying but littering.
/// A folder scope must include every edition that contributes to the same output.
pub fn discographies(catalog: &Catalog, scope: &[String]) -> BTreeMap<PathBuf, Vec<Id>> {
    let mut by_artist: BTreeMap<Id, Vec<&crate::model::Release>> = BTreeMap::new();
    for release in &catalog.releases {
        if let Some(artist) = release.album_artist_id {
            by_artist.entry(artist).or_default().push(release);
        }
    }

    let reserved_folders: BTreeSet<&Path> = catalog
        .roots
        .iter()
        .map(Path::new)
        .chain(
            catalog
                .releases
                .iter()
                .map(|release| Path::new(&release.folder)),
        )
        .collect();
    let mut by_folder: BTreeMap<PathBuf, Vec<&crate::model::Release>> = BTreeMap::new();
    for (_, releases) in by_artist {
        let Some(folder) = crate::coverart::shared_artist_folder(&releases) else {
            continue;
        };
        // An album already owns this playlist name even when it belongs to a
        // different artist or falls outside the current selection.
        if reserved_folders.contains(folder.as_path()) {
            continue;
        }
        by_folder.entry(folder).or_default().extend(releases);
    }
    by_folder
        .into_iter()
        // Check the complete destination, including artists who share it. A
        // partial scope cannot safely replace the whole discography at that path.
        .filter(|(_, releases)| releases.iter().all(|release| in_scope(&release.folder, scope)))
        .map(|(folder, mut releases)| {
            releases.sort_by_key(|&release| {
                let year = release.known_year();
                (year.is_none(), year, release.title.as_str())
            });
            let tracks = releases.iter().flat_map(|r| r.track_ids.iter().copied()).collect();
            (folder, tracks)
        })
        .collect()
}

#[cfg(test)]
#[path = "folders_tests.rs"]
mod tests;
