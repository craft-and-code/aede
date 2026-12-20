//! Owner-private completion evidence, independent of the bounded recent history.
use crate::{
    model::{Catalog, EntityKind, Id},
    user::{EntityRef, UserData},
};
use std::collections::BTreeSet;
/// Confirmed complete track identities for exactly one owner. Legacy recent visits remain usable.
pub fn completed_tracks(data: &UserData, owner: &str) -> BTreeSet<EntityRef> {
    // History and ordinary counter reads give precedence to the first retained row.
    let mut seen = BTreeSet::new();
    data.counts
        .iter()
        .filter(|row| row.owner == owner && seen.insert(&row.track) && row.completed_count > 0)
        .map(|row| row.track.clone())
        .chain(
            data.plays
                .iter()
                .filter(|row| row.owner == owner && row.completed)
                .map(|row| row.track.clone()),
        )
        .collect()
}
/// An edition is complete only when every placement has a full visit or current-source proof.
/// Different sessions may contribute; empty releases, partial visits and scrobbles do not qualify.
pub fn completed_albums(catalog: &Catalog, data: &UserData, owner: &str) -> BTreeSet<Id> {
    let mut completed = completed_tracks(data, owner);
    completed.extend(crate::listen_later::completion_times(catalog, data, owner).into_keys());
    albums_with_completed_tracks(catalog, &completed)
}

pub(crate) fn albums_with_completed_tracks(
    catalog: &Catalog,
    completed: &BTreeSet<EntityRef>,
) -> BTreeSet<Id> {
    if completed.is_empty() {
        return BTreeSet::new();
    }
    catalog
        .releases
        .iter()
        .filter(|release| {
            !release.track_ids.is_empty()
                && release.track_ids.iter().all(|id| {
                    EntityRef::of(catalog, EntityKind::Track, *id)
                        .is_some_and(|reference| completed.contains(&reference))
                })
        })
        .map(|release| release.id)
        .collect()
}
#[cfg(test)]
#[path = "listening_tests.rs"]
mod tests;
