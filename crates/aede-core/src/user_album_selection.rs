//! Owner-private omissions for album expansion and bulk audio exports.
use super::{EntityRef, UserData};
use crate::model::{Catalog, EntityKind, Id};
use std::collections::BTreeSet;

/// One owner snapshot, indexed once for an entire multi-album selection.
pub struct AlbumSelection {
    hidden: BTreeSet<EntityRef>,
}
impl AlbumSelection {
    /// Capture private omissions without changing the catalogue or saved lists.
    pub fn new(data: &UserData, owner: &str) -> Self {
        let mut seen = BTreeSet::new();
        Self {
            hidden: data
                .annotations
                .iter()
                .filter(|row| row.owner == owner && row.target.kind == EntityKind::Track)
                .filter(|row| seen.insert(row.target.clone()))
                .filter(|row| row.album_hidden)
                .map(|row| row.target.clone())
                .collect(),
        }
    }
    /// An explicit row play is the only exception to an album omission.
    pub fn includes(&self, track: &EntityRef, explicit: Option<&EntityRef>) -> bool {
        explicit == Some(track) || !self.hidden.contains(track)
    }
    /// Narrow a bulk audio selection in place, preserving order and repeated occurrences.
    /// Unknown IDs remain for the caller's ordinary catalogue validation to reject.
    pub fn retain_tracks(&self, catalog: &Catalog, tracks: &mut Vec<Id>) {
        tracks.retain(|id| {
            EntityRef::of(catalog, EntityKind::Track, *id)
                .is_none_or(|track| self.includes(&track, None))
        });
    }
}

#[cfg(test)]
#[path = "user_album_selection_tests.rs"]
mod tests;
