//! Cheap owner-scoped inventory; foreign owners never contribute private values.
use super::{Index, Metric};
use crate::{
    model::EntityKind,
    user::{EntityRef, UserData},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
pub(super) fn summary(
    index: &Index<'_>,
    data: &UserData,
    owner: &str,
    tracks: &BTreeMap<EntityRef, Metric>,
    albums: usize,
    artists: usize,
    completed: usize,
) -> Value {
    let mut annotations = BTreeMap::new();
    for row in data.annotations.iter().filter(|row| row.owner == owner) {
        // Keep the first record for exact legacy duplicates, as UserData::find does.
        annotations.entry(&row.target).or_insert(row);
    }
    let loved = |reference: &EntityRef| annotations.get(reference).is_some_and(|row| row.loved);
    let favourite_albums = index
        .catalog
        .releases
        .iter()
        .filter(|release| {
            EntityRef::of(index.catalog, EntityKind::Release, release.id)
                .is_some_and(|reference| loved(&reference))
        })
        .count();
    let count_loved = |kind| {
        annotations
            .iter()
            .filter(|(reference, row)| reference.kind == kind && row.loved)
            .count()
    };
    let tags: BTreeSet<_> = annotations
        .values()
        .flat_map(|row| row.tags.iter())
        .collect();
    let ratings: Vec<_> = annotations.values().filter_map(|row| row.rating).collect();
    let average_rating = (!ratings.is_empty()).then(|| {
        ratings.iter().map(|rating| f64::from(*rating)).sum::<f64>() / ratings.len() as f64
    });
    json!({"favourite_albums":favourite_albums,"favourite_artists":count_loved(EntityKind::Artist),"favourite_tracks":count_loved(EntityKind::Track),
        "favourites":annotations.values().filter(|row|row.loved).count(),"average_rating":average_rating,
        "rated_items":annotations.values().filter(|row|row.rating.is_some()).count(),"noted_items":annotations.values().filter(|row|row.note.as_ref().is_some_and(|note|!note.trim().is_empty())).count(),"tags":tags.len(),
        "playlists":data.playlists.iter().filter(|row|row.owner==owner).count(),"collections":data.collections.iter().filter(|row|row.owner==owner).count(),
        "unique_played_tracks":tracks.iter().filter(|(reference,metric)|metric.visits>0 && index.tracks.contains_key(reference)).count(),"unique_played_albums":albums,"unique_played_artists":artists,"completed_albums":completed})
}
