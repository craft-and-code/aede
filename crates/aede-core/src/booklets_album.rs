//! One captured album source serves terminal presence hints and authenticated PDF delivery.
use super::*;
use crate::model::{Catalog, Release};
use std::collections::{BTreeMap, BTreeSet};

/// Catalogue-owned folders and library boundaries, captured without filesystem access.
/// Visibility and authentication remain the caller's responsibility.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlbumSource {
    pub(super) folders: Vec<PathBuf>,
    pub(super) roots: Vec<String>,
    pub(super) excluded: Vec<String>,
    /// Films whose chapters are already this edition's tracks.
    pub(super) divided: BTreeSet<PathBuf>,
}
impl AlbumSource {
    /// Include the release folder and the physical parents of its visible tracks.
    pub fn new(catalog: &Catalog, release: &Release) -> Result<Self, Error> {
        let mut folders = BTreeSet::new();
        let mut divided = BTreeSet::new();
        if !release.folder.is_empty() {
            folders.insert(PathBuf::from(&release.folder));
        }
        for id in &release.track_ids {
            // The physical file: a chapter's own view does not say that its film is divided.
            let Some(file) = catalog
                .track(*id)
                .and_then(|track| catalog.file(track.file_id))
            else {
                continue;
            };
            if let Some(folder) = Path::new(&file.path).parent() {
                folders.insert(folder.to_owned());
            }
            if crate::film_chapters::is_split(file) {
                divided.insert(PathBuf::from(&file.path));
            }
        }
        if folders.len() > 64 {
            return Err(Error::TooLarge);
        }
        Ok(Self {
            folders: folders.into_iter().collect(),
            roots: catalog.roots.clone(),
            excluded: catalog.excluded.clone(),
            divided,
        })
    }
    /// Discover at most 32 unique documents without opening PDF content.
    pub fn discover(&self) -> Result<Vec<Booklet>, Error> {
        self.discover_booklets(|_| true)
    }

    fn discover_booklets(
        &self,
        selected: impl Fn(&Booklet) -> bool,
    ) -> Result<Vec<Booklet>, Error> {
        let mut found = BTreeMap::new();
        for folder in &self.folders {
            let entries =
                match discover_named(folder, &self.roots, &self.excluded, is_booklet, &selected) {
                    Ok(entries) => entries,
                    Err(Error::Unavailable) => continue,
                    Err(error) => return Err(error),
                };
            for entry in entries {
                found.insert(entry.id.clone(), entry);
            }
            if found.len() > 32 {
                return Err(Error::TooLarge);
            }
        }
        let mut found: Vec<_> = found.into_values().collect();
        found.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        Ok(found)
    }
    /// Rediscover the document and retain the same bounded identity-checked reader.
    pub fn read(&self, id: &str) -> Result<Vec<u8>, Error> {
        let selected = self
            .discover_booklets(|entry| entry.id == id)?
            .pop()
            .ok_or(Error::Changed)?;
        let folder = selected.path.parent().ok_or(Error::Unavailable)?.to_owned();
        read_selected(&folder, &self.roots, &self.excluded, selected)
    }
}
