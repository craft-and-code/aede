//! One graph index keeps ranking linear in catalogue size and retained history.
use crate::{
    model::{Catalog, EntityKind, Id, Track},
    user::EntityRef,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Default, Clone)]
pub(super) struct Metric {
    pub(super) visits: u64,
    pub(super) completed: u64,
    pub(super) known_ms: u64,
    pub(super) retained_ms: u64,
    pub(super) retained_visits: u64,
    pub(super) last_at: u64,
    pub(super) last_completed_at: Option<u64>,
    pub(super) complete: bool,
    pub(super) native_visits: Option<u64>,
}
pub(super) fn add(rows: &mut BTreeMap<Id, Metric>, id: Id, value: &Metric) {
    let metric = rows.entry(id).or_default();
    metric.visits = metric.visits.saturating_add(value.visits);
    metric.completed = metric.completed.saturating_add(value.completed);
    metric.known_ms = metric.known_ms.saturating_add(value.known_ms);
    metric.last_at = metric.last_at.max(value.last_at);
    metric.last_completed_at = metric.last_completed_at.max(value.last_completed_at);
}
pub(super) struct Index<'a> {
    pub(super) catalog: &'a Catalog,
    pub(super) tracks: BTreeMap<EntityRef, &'a Track>,
    performers: BTreeMap<Id, BTreeSet<Id>>,
    genres: BTreeMap<(EntityKind, Id), BTreeSet<Id>>,
}
impl<'a> Index<'a> {
    pub(super) fn new(catalog: &'a Catalog) -> Self {
        let tracks = catalog
            .tracks
            .iter()
            .filter_map(|track| Some((EntityRef::of(catalog, EntityKind::Track, track.id)?, track)))
            .collect();
        let mut performers = BTreeMap::<Id, BTreeSet<Id>>::new();
        for credit in &catalog.credits {
            if credit.entity_kind == EntityKind::Track
                && crate::model::is_performing_role(&credit.role)
            {
                performers
                    .entry(credit.entity_id)
                    .or_default()
                    .insert(credit.artist_id);
            }
        }
        let mut genres = BTreeMap::<(EntityKind, Id), BTreeSet<Id>>::new();
        for link in &catalog.genre_links {
            genres
                .entry((link.entity_kind, link.entity_id))
                .or_default()
                .insert(link.genre_id);
        }
        Self {
            catalog,
            tracks,
            performers,
            genres,
        }
    }
    pub(super) fn artists_of(&self, track: &Track) -> BTreeSet<Id> {
        if let Some(artist) = track
            .release_id
            .and_then(|id| self.catalog.release(id))
            .and_then(|release| release.album_artist_id)
        {
            return BTreeSet::from([artist]);
        }
        self.performers.get(&track.id).cloned().unwrap_or_default()
    }
    pub(super) fn genres_of(&self, track: &Track) -> BTreeSet<Id> {
        let mut entities = vec![
            (EntityKind::Track, track.id),
            (EntityKind::Recording, track.recording_id),
        ];
        if let Some(release) = track.release_id {
            entities.push((EntityKind::Release, release));
        }
        entities.extend(
            self.artists_of(track)
                .into_iter()
                .map(|id| (EntityKind::Artist, id)),
        );
        entities
            .into_iter()
            .filter_map(|key| self.genres.get(&key))
            .flat_map(|ids| ids.iter().copied())
            .collect()
    }
}
fn item(reference: String, title: &str, metric: &Metric) -> Value {
    json!({"reference":reference,"title":title,"play_count":metric.visits,"completed_track_visits":metric.completed,"known_native_ms":metric.known_ms,"last_played_at":metric.last_at})
}
fn order_key(a: (&str, &str, &Metric), b: (&str, &str, &Metric)) -> std::cmp::Ordering {
    b.2.visits
        .cmp(&a.2.visits)
        .then_with(|| crate::text::normalize(a.1).cmp(&crate::text::normalize(b.1)))
        .then(a.0.cmp(b.0))
}
pub(super) fn rank(
    catalog: &Catalog,
    kind: EntityKind,
    metrics: &BTreeMap<Id, Metric>,
    limit: usize,
) -> Vec<Value> {
    let mut rows: Vec<_> = metrics
        .iter()
        .filter(|(_, metric)| metric.visits > 0)
        .filter_map(|(id, metric)| {
            let title = match kind {
                EntityKind::Release => &catalog.release(*id)?.title,
                EntityKind::Artist => &catalog.artist(*id)?.name,
                EntityKind::Genre => &catalog.genre(*id)?.name,
                _ => return None,
            };
            Some((
                EntityRef::of(catalog, kind, *id)?.to_token(),
                title.clone(),
                metric.clone(),
            ))
        })
        .collect();
    rows.sort_by(|a, b| order_key((&a.0, &a.1, &a.2), (&b.0, &b.1, &b.2)));
    rows.into_iter()
        .take(limit)
        .map(|(reference, title, metric)| item(reference, &title, &metric))
        .collect()
}
pub(super) fn rank_tracks(
    index: &Index<'_>,
    metrics: &BTreeMap<EntityRef, Metric>,
    limit: usize,
) -> Vec<Value> {
    let mut rows: Vec<_> = metrics
        .iter()
        .filter(|(_, metric)| metric.visits > 0)
        .filter_map(|(reference, metric)| {
            let track = *index.tracks.get(reference)?;
            Some((
                reference.to_token(),
                track.title.clone(),
                metric.clone(),
                track,
            ))
        })
        .collect();
    rows.sort_by(|a, b| order_key((&a.0, &a.1, &a.2), (&b.0, &b.1, &b.2)));
    rows.into_iter()
        .take(limit)
        .map(|(reference, title, metric, track)| {
            let mut row = item(reference, &title, &metric);
            if let Some(release) = track
                .release_id
                .and_then(|id| EntityRef::of(index.catalog, EntityKind::Release, id))
            {
                row["release"] = Value::String(release.to_token());
            }
            row
        })
        .collect()
}
