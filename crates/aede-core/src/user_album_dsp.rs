//! Stable release/owner bindings, independent of renderer presets and device settings.
use super::*;
use std::sync::Arc;
/// Content revision for optimistic private edits, not an integrity/authentication claim.
pub fn album_dsp_revision(profile: Option<&AlbumProfile>) -> Option<String> {
    use md5::{Digest, Md5};
    profile.map(|p| format!("{:x}", Md5::digest(p.document().as_bytes())))
}
/// One immutable owner snapshot for queued playback preparation.
#[derive(Default)]
pub struct AlbumDspBindings(BTreeMap<EntityRef, Arc<AlbumProfile>>);
impl AlbumDspBindings {
    /// Capture immutable corrections for exactly one owner.
    pub fn new(data: &UserData, owner: &str) -> Self {
        Self(
            data.annotations
                .iter()
                .filter(|a| a.owner == owner && a.target.kind == EntityKind::Release)
                .filter_map(|a| {
                    a.album_dsp
                        .as_ref()
                        .map(|profile| (a.target.clone(), profile.clone()))
                })
                .collect(),
        )
    }
    /// Read the captured correction for one stable release.
    pub fn for_album(&self, album: Option<&EntityRef>) -> Option<Arc<AlbumProfile>> {
        album.and_then(|album| self.0.get(album)).cloned()
    }
    /// Resolve catalogue tracks once; image members and SACD selections keep their canonical keys.
    pub fn track_sources(&self, catalog: &Catalog) -> BTreeMap<String, Arc<AlbumProfile>> {
        if self.0.is_empty() {
            return BTreeMap::new();
        }
        catalog
            .tracks
            .iter()
            .filter_map(|track| {
                let album = EntityRef::of(catalog, EntityKind::Release, track.release_id?)?;
                let profile = self.0.get(&album)?;
                let file = catalog.file(track.file_id)?;
                Some((track.source_key(&file.path), profile.clone()))
            })
            .collect()
    }
}
#[cfg(test)]
#[path = "user_album_dsp_tests.rs"]
mod tests;
