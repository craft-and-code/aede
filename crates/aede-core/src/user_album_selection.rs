//! Personal omissions apply only when expanding albums, never to explicit tracks.
use super::{EntityRef, UserData};
use crate::model::EntityKind;
use std::collections::BTreeSet;

/// One owner snapshot, indexed once for an entire multi-album selection.
pub struct AlbumSelection {
    hidden: BTreeSet<EntityRef>,
}
impl AlbumSelection {
    /// Capture private omissions without changing the catalogue or saved lists.
    pub fn new(data: &UserData, owner: &str) -> Self {
        Self {
            hidden: data
                .annotations
                .iter()
                .filter(|row| {
                    row.owner == owner && row.album_hidden && row.target.kind == EntityKind::Track
                })
                .map(|row| row.target.clone())
                .collect(),
        }
    }
    /// An explicit row play is the only exception to an album omission.
    pub fn includes(&self, track: &EntityRef, explicit: Option<&EntityRef>) -> bool {
        explicit == Some(track) || !self.hidden.contains(track)
    }
}

#[cfg(test)]
#[path = "user_album_selection_tests.rs"]
mod tests;
