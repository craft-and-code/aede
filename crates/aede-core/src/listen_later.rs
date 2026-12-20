//! Owner-private listen-later snapshots and acknowledged, non-overlapping source coverage.
use crate::{
    model::{Catalog, EntityKind, Id},
    user::{AlbumSelection, EntityRef, UserData},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
#[path = "listen_later_codec.rs"]
pub(crate) mod codec;
#[path = "listen_later_progress.rs"]
mod progress;
/// Pending selections and durable source-qualified completion proofs share one private store.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Store {
    /// Pending explicit entries.
    pub entries: Vec<Entry>,
    /// Full-source proofs retained after a pending item leaves the list.
    pub completed: Vec<Completion>,
}
impl Store {
    /// Clear one owner's pending selections while preserving completed listening evidence.
    pub fn clear_pending_for(&mut self, owner: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.owner != owner);
        self.entries.len() != before
    }
}
/// Cumulative source coverage can establish completion without inventing a full individual visit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Completion {
    /// Immutable private owner.
    pub owner: String,
    /// Canonical track placement.
    pub reference: String,
    /// Exact catalogue revision of the heard source.
    pub revision: String,
    /// Confirmation time, in Unix seconds.
    pub at: u64,
}
impl std::ops::Deref for Store {
    type Target = Vec<Entry>;
    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}
impl std::ops::DerefMut for Store {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.entries
    }
}
/// A queued explicit track or edition; artist additions expand through the existing catalogue rules.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// Immutable private owner.
    pub owner: String,
    /// Canonical explicit track/edition reference.
    pub reference: String,
    /// Exact admission timestamp as decimal text, independent of JSON floating-point precision.
    pub generation: String,
    /// Display timestamp in Unix seconds.
    pub added_at: u64,
    /// Source-bound coverage, never inferred from elapsed duration.
    pub tracks: Vec<TrackCoverage>,
}
/// One original source's conservative interval union.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackCoverage {
    /// Canonical track placement.
    pub reference: String,
    /// Current catalogue file identity evidence, without reading source bytes.
    pub revision: String,
    /// Source-time microsecond ranges; overlapping/repeated passages are counted once.
    pub spans: Vec<[u64; 2]>,
    /// Source end confirmed by real decoder EOF and client consumption.
    pub end_us: Option<u64>,
    /// Fragment budget reached; retained evidence remains a lower bound.
    pub limited: bool,
}
pub(crate) const MAX_ENTRIES: usize = 1024;
pub(crate) const OWNER_ENTRIES: usize = 256;
pub(crate) const MAX_ENTRY_TRACKS: usize = 4096;
pub(crate) const MAX_TRACKS: usize = 16384;
pub(crate) const MAX_COMPLETIONS: usize = 262_144;
pub(crate) const MAX_SPANS: usize = 64;
pub(crate) const MAX_US: u64 = 7 * 86400 * 1_000_000;
pub(crate) fn invalid() -> &'static str {
    "invalid listen-later data"
}
fn reference(raw: &str) -> Result<EntityRef, &'static str> {
    if raw.len() > 16384 || raw.chars().any(char::is_control) {
        return Err(invalid());
    }
    EntityRef::parse_token(raw).ok_or_else(invalid)
}
fn track(catalog: &Catalog, id: Id) -> Option<TrackCoverage> {
    let track = catalog.track(id)?;
    let file = catalog.file(track.file_id)?;
    let mut revision = format!(
        "{}:{}:{}:{}",
        file.size,
        file.mtime,
        catalog
            .file_mtime_subseconds
            .get(&file.path)
            .copied()
            .unwrap_or(0),
        catalog
            .file_metadata_revisions
            .get(&file.path)
            .copied()
            .unwrap_or(0)
    );
    if let Some((start, end)) = catalog
        .image_entry(track)
        .and_then(|member| member.cue_frames())
    {
        revision.push_str(&format!(":cue:{start}:{end}"));
    }
    Some(TrackCoverage {
        reference: EntityRef::of(catalog, EntityKind::Track, id)?.to_token(),
        revision,
        spans: Vec::new(),
        end_us: None,
        limited: false,
    })
}
fn album_members(catalog: &Catalog, id: Id, selection: &AlbumSelection) -> Option<Vec<Id>> {
    let mut members = catalog.release(id)?.track_ids.clone();
    selection.retain_tracks(catalog, &mut members);
    let mut seen = BTreeSet::new();
    members.retain(|&id| seen.insert(id));
    Some(members)
}
fn members(
    catalog: &Catalog,
    target: &EntityRef,
    selection: &AlbumSelection,
) -> Result<Vec<TrackCoverage>, &'static str> {
    let id = target
        .resolve(catalog)
        .ok_or("listen-later target unavailable")?;
    let ids = match target.kind {
        EntityKind::Track => vec![id],
        EntityKind::Release => album_members(catalog, id, selection).ok_or_else(invalid)?,
        _ => return Err(invalid()),
    };
    if ids.len() > MAX_ENTRY_TRACKS {
        return Err("listen-later selection exceeds track limit");
    }
    ids.into_iter()
        .map(|id| track(catalog, id).ok_or_else(invalid))
        .collect()
}
/// Reuse principal albums and performing collaborations, excluding writing-only credits.
pub fn artist_albums(catalog: &Catalog, id: Id) -> BTreeSet<Id> {
    catalog
        .releases_as_album_artist(id)
        .into_iter()
        .chain(catalog.guest_appearances(id))
        .collect()
}
fn targets(catalog: &Catalog, target: &EntityRef) -> Result<Vec<EntityRef>, &'static str> {
    if matches!(target.kind, EntityKind::Artist | EntityKind::Label) {
        let id = target.resolve(catalog).ok_or("selection unavailable")?;
        let albums: Vec<_> = if target.kind == EntityKind::Label {
            catalog.releases_of_label(id)
        } else {
            artist_albums(catalog, id).into_iter().collect()
        };
        if albums.is_empty() {
            return Err("selection has no available albums");
        }
        albums
            .into_iter()
            .map(|id| EntityRef::of(catalog, EntityKind::Release, id).ok_or_else(invalid))
            .collect()
    } else if matches!(target.kind, EntityKind::Track | EntityKind::Release) {
        Ok(vec![target.clone()])
    } else {
        Err(invalid())
    }
}
/// Atomic, idempotent selection. Re-adding an existing item preserves its original progress.
pub fn set(
    catalog: &Catalog,
    data: &mut UserData,
    owner: &str,
    target: &EntityRef,
    selected: bool,
    stamp: u64,
) -> Result<(), &'static str> {
    set_targets(
        catalog,
        data,
        owner,
        targets(catalog, target)?,
        selected,
        stamp,
    )
}

/// Compact complete playable editions without widening a partial collection selection.
pub fn collection_targets(
    catalog: &Catalog,
    tracks: &[Id],
    selection: &AlbumSelection,
) -> Option<Vec<EntityRef>> {
    let mut matched = BTreeSet::new();
    let mut albums = BTreeMap::<Id, Vec<EntityRef>>::new();
    let mut targets = Vec::new();
    for &id in tracks {
        let track = catalog.track(id)?;
        let reference = EntityRef::of(catalog, EntityKind::Track, id)?;
        if !selection.includes(&reference, None) || !matched.insert(id) {
            continue;
        }
        if matched.len() > MAX_TRACKS {
            return None;
        }
        if let Some(album) = track.release_id {
            albums.entry(album).or_default().push(reference);
        } else {
            targets.push(reference);
        }
    }
    for (id, tracks) in albums {
        let complete = (2..=MAX_ENTRY_TRACKS).contains(&tracks.len())
            && album_members(catalog, id, selection).is_some_and(|members| {
                members.len() == tracks.len() && members.iter().all(|id| matched.contains(id))
            });
        if complete {
            targets.push(EntityRef::of(catalog, EntityKind::Release, id)?);
        } else {
            targets.extend(tracks);
        }
    }
    (!targets.is_empty() && targets.len() <= OWNER_ENTRIES).then_some(targets)
}

/// Apply a bounded collection selection in a single private-store update.
pub fn set_collection(
    catalog: &Catalog,
    data: &mut UserData,
    owner: &str,
    tracks: &[Id],
    selected: bool,
    stamp: u64,
) -> Result<(), &'static str> {
    let selection = AlbumSelection::new(data, owner);
    let refs = collection_targets(catalog, tracks, &selection)
        .ok_or("listen-later collection has no eligible tracks or exceeds the selection limit")?;
    set_targets(catalog, data, owner, refs, selected, stamp)
}

fn selection_key(catalog: &Catalog, target: EntityRef) -> EntityRef {
    if target.kind == EntityKind::Release
        && let Some(id) = target.resolve(catalog)
        && let Some(canonical) = EntityRef::of(catalog, EntityKind::Release, id)
    {
        return canonical;
    }
    target
}

fn set_targets(
    catalog: &Catalog,
    data: &mut UserData,
    owner: &str,
    refs: Vec<EntityRef>,
    selected: bool,
    stamp: u64,
) -> Result<(), &'static str> {
    if owner.is_empty() || owner.len() > 256 || stamp == 0 {
        return Err(invalid());
    }
    let refs = refs
        .into_iter()
        .map(|target| selection_key(catalog, target));
    let mut next = data.listen_later.clone();
    if !selected {
        let keys: BTreeSet<_> = refs.collect();
        next.retain(|row| {
            row.owner != owner
                || !reference(&row.reference)
                    .is_ok_and(|target| keys.contains(&selection_key(catalog, target)))
        });
    } else {
        let selection = AlbumSelection::new(data, owner);
        let mut pending: BTreeSet<_> = next
            .iter()
            .filter(|row| row.owner == owner)
            .filter_map(|row| reference(&row.reference).ok())
            .map(|target| selection_key(catalog, target))
            .collect();
        for target in refs {
            if !pending.insert(target.clone()) {
                continue;
            }
            let tracks = members(catalog, &target, &selection)?;
            if tracks.is_empty() {
                return Err("listen-later selection has no eligible tracks");
            }
            next.push(Entry {
                owner: owner.into(),
                reference: target.to_token(),
                generation: stamp.to_string(),
                added_at: stamp / 1_000_000_000,
                tracks,
            });
        }
    }
    codec::validate(&next).map_err(|_| "listen-later storage limit reached")?;
    data.listen_later = next;
    Ok(())
}
fn complete(track: &TrackCoverage) -> bool {
    track.end_us.is_some_and(|end| {
        end > 0
            && track
                .spans
                .first()
                .is_some_and(|span| span[0] == 0 && span[1] >= end)
    })
}
/// Apply only validated native source intervals from visits admitted after the item's addition.
/// Earlier in-flight visits are conservatively excluded rather than credited retrospectively.
pub fn observe(
    catalog: &Catalog,
    data: &mut UserData,
    owner: &str,
    target: &EntityRef,
    started_stamp: u64,
    spans: &[[u64; 2]],
    end_us: Option<u64>,
) {
    if !data.listen_later.iter().any(|row| row.owner == owner) {
        return;
    }
    let Some(track_id) = target.resolve(catalog) else {
        return;
    };
    let Some(current) = track(catalog, track_id) else {
        return;
    };
    let selection = AlbumSelection::new(data, owner);
    let included_in_album = selection.includes(target, None);
    let mut observed = false;
    let mut completed_now = false;
    let mut remaining =
        MAX_TRACKS.saturating_sub(data.listen_later.iter().map(|row| row.tracks.len()).sum());
    for entry in data
        .listen_later
        .iter_mut()
        .filter(|row| row.owner == owner)
    {
        if !entry
            .generation
            .parse::<u64>()
            .is_ok_and(|stamp| started_stamp >= stamp)
        {
            continue;
        }
        let Ok(queued) = reference(&entry.reference) else {
            continue;
        };
        let edition = match queued.kind {
            EntityKind::Release => {
                let Some(release) = queued.resolve(catalog).and_then(|id| catalog.release(id))
                else {
                    continue;
                };
                // A saved range does not make a former member eligible after a rescan.
                if !included_in_album || !release.track_ids.contains(&track_id) {
                    continue;
                }
                Some(release)
            }
            EntityKind::Track if entry.reference == current.reference => None,
            _ => continue,
        };
        let tracked = entry
            .tracks
            .iter()
            .any(|saved| saved.reference == current.reference);
        // Editions follow current catalogue membership. A newly scanned placement must
        // acquire its own coverage; other tracks' retained evidence is never copied.
        if !tracked
            && members(catalog, &queued, &selection)
                .is_ok_and(|tracks| tracks.iter().any(|row| row.reference == current.reference))
        {
            if (remaining == 0 || entry.tracks.len() == MAX_ENTRY_TRACKS)
                && let Some(release) = edition
                && let Some(current_members) = release
                    .track_ids
                    .iter()
                    .map(|&id| EntityRef::of(catalog, EntityKind::Track, id).map(|r| r.to_token()))
                    .collect::<Option<BTreeSet<_>>>()
            {
                // Reclaim only obsolete coverage when the current membership is fully known.
                // Hidden members still belong to the edition and retain their coverage.
                let before = entry.tracks.len();
                entry
                    .tracks
                    .retain(|saved| current_members.contains(&saved.reference));
                remaining += before - entry.tracks.len();
            }
            if remaining > 0 && entry.tracks.len() < MAX_ENTRY_TRACKS {
                entry.tracks.push(current.clone());
                remaining -= 1;
            }
        }
        for saved in entry
            .tracks
            .iter_mut()
            .filter(|row| row.reference == current.reference)
        {
            if saved.revision != current.revision {
                *saved = current.clone();
            }
            let was_complete = complete(saved);
            progress::observe(saved, spans, end_us);
            completed_now |= !was_complete && complete(saved);
            observed = true;
        }
    }
    if !observed {
        return;
    }
    let proofs: Vec<_> = data
        .listen_later
        .iter()
        .filter(|entry| entry.owner == owner)
        .flat_map(|entry| entry.tracks.iter())
        .filter(|saved| {
            completed_now
                && saved.reference == current.reference
                && saved.revision == current.revision
                && complete(saved)
        })
        .map(|saved| Completion {
            owner: owner.into(),
            reference: saved.reference.clone(),
            revision: saved.revision.clone(),
            at: crate::clock::now_seconds(),
        })
        .collect();
    for proof in proofs {
        if let Some(previous) = data
            .listen_later
            .completed
            .iter_mut()
            .find(|known| known.owner == proof.owner && known.reference == proof.reference)
        {
            *previous = proof;
        } else if data.listen_later.completed.len() < MAX_COMPLETIONS {
            data.listen_later.completed.push(proof);
        }
    }
    data.listen_later.retain(|entry| {
        if entry.owner != owner {
            return true;
        }
        let Ok(target) = reference(&entry.reference) else {
            return true;
        };
        let Ok(current) = members(catalog, &target, &selection) else {
            return true;
        };
        current.is_empty()
            || !current.iter().all(|track| {
                entry.tracks.iter().any(|saved| {
                    saved.reference == track.reference
                        && saved.revision == track.revision
                        && complete(saved)
                })
            })
    });
}
/// Read-only projection; no stale content, other owner's data or historical completion is credited.
pub fn project(catalog: &Catalog, data: &UserData, owner: &str) -> Value {
    project_with_label_totals(catalog, data, owner, &BTreeMap::new())
}

pub(crate) fn project_with_label_totals(
    catalog: &Catalog,
    data: &UserData,
    owner: &str,
    label_totals: &BTreeMap<Id, usize>,
) -> Value {
    let mut items = Vec::new();
    let mut selected_ids = BTreeSet::new();
    let mut entries = data
        .listen_later
        .iter()
        .filter(|entry| entry.owner == owner)
        .peekable();
    if entries.peek().is_none() {
        return json!({"version":1,"items":[],"artists":[]});
    }
    let selection = AlbumSelection::new(data, owner);
    for entry in entries {
        let target = reference(&entry.reference).ok();
        let id = target.as_ref().and_then(|target| target.resolve(catalog));
        let title = target
            .as_ref()
            .zip(id)
            .and_then(|(target, id)| match target.kind {
                EntityKind::Track => catalog.track(id).map(|track| track.title.clone()),
                EntityKind::Release => catalog.release(id).map(|release| release.title.clone()),
                _ => None,
            });
        let release = target
            .as_ref()
            .filter(|target| target.kind == EntityKind::Track)
            .and_then(|_| catalog.track(id?))
            .and_then(|track| track.release_id)
            .and_then(|album| EntityRef::of(catalog, EntityKind::Release, album));
        let current = target
            .as_ref()
            .and_then(|target| members(catalog, target, &selection).ok());
        let available =
            title.is_some() && current.as_ref().is_some_and(|tracks| !tracks.is_empty());
        let (completed, progress_limited) = current.as_ref().map_or((0, id.is_some()), |tracks| {
            let saved: BTreeMap<_, _> = entry
                .tracks
                .iter()
                .map(|saved| (saved.reference.as_str(), saved))
                .collect();
            tracks
                .iter()
                .filter_map(|track| {
                    saved
                        .get(track.reference.as_str())
                        .copied()
                        .filter(|saved| saved.revision == track.revision)
                })
                .fold((0, false), |(completed, limited), saved| {
                    (
                        completed + usize::from(complete(saved)),
                        limited || saved.limited,
                    )
                })
        });
        if target.is_some_and(|target| target.kind == EntityKind::Release) {
            selected_ids.extend(id);
        }
        let mut item = json!({"reference":entry.reference,"title":title,"available":available,"added_at":entry.added_at,"completed_tracks":completed,"track_count":current.as_ref().map_or(entry.tracks.len(),Vec::len),"progress_limited":progress_limited});
        if let Some(release) = release {
            item["release"] = json!(release.to_token());
        }
        items.push(item);
    }
    if selected_ids.is_empty() {
        return json!({"version":1,"order":"insertion","items":items,"artists":[]});
    }
    let mut by_artist = BTreeMap::<Id, BTreeSet<Id>>::new();
    let mut by_label = BTreeMap::<Id, (usize, usize)>::new();
    let mut counted_labels = BTreeSet::new();
    for release in &catalog.releases {
        let selected = usize::from(selected_ids.contains(&release.id));
        counted_labels.clear();
        for &label in &release.label_ids {
            if counted_labels.insert(label) {
                let (total, pending) = by_label.entry(label).or_default();
                *total += 1;
                *pending += selected;
            }
        }
        if let Some(artist) = release.album_artist_id {
            by_artist.entry(artist).or_default().insert(release.id);
        }
    }
    for credit in &catalog.credits {
        if !crate::model::is_performing_role(&credit.role) {
            continue;
        }
        let release = match credit.entity_kind {
            EntityKind::Release => Some(credit.entity_id),
            EntityKind::Track => catalog
                .track(credit.entity_id)
                .and_then(|track| track.release_id),
            _ => None,
        };
        if let Some(release) = release {
            by_artist
                .entry(credit.artist_id)
                .or_default()
                .insert(release);
        }
    }
    let artists: Vec<_> = by_artist
        .into_iter()
        .filter_map(|(id, albums)| {
            let count = albums.intersection(&selected_ids).count();
            if count == 0 {
                return None;
            }
            let reference = EntityRef::of(catalog, EntityKind::Artist, id)?;
            Some(json!({"reference":reference.to_token(),"selected":count==albums.len(),"partial":count<albums.len()}))
        })
        .collect();
    let labels: Vec<_> = by_label
        .into_iter()
        .filter_map(|(label, (available, pending))| {
            if pending == 0 {
                return None;
            }
            let reference = EntityRef::of(catalog, EntityKind::Label, label)?;
            let total = label_totals.get(&label).copied().unwrap_or(available);
            Some(json!({"reference":reference.to_token(),"selected":pending == total,"partial":pending < total}))
        })
        .collect();
    json!({"version":1,"order":"insertion","items":items,"artists":artists,"labels":labels})
}
#[cfg(test)]
#[path = "listen_later_tests.rs"]
mod tests;

/// Current source-qualified cumulative completion dates, indexed once per catalogue projection.
pub fn completion_times(
    catalog: &Catalog,
    data: &UserData,
    owner: &str,
) -> BTreeMap<EntityRef, u64> {
    let proofs: BTreeMap<_, _> = data
        .listen_later
        .completed
        .iter()
        .filter(|proof| proof.owner == owner)
        .map(|proof| (proof.reference.as_str(), proof))
        .collect();
    if proofs.is_empty() {
        return BTreeMap::new();
    }
    catalog
        .tracks
        .iter()
        .filter_map(|item| {
            let current = track(catalog, item.id)?;
            let proof = proofs.get(current.reference.as_str())?;
            (proof.revision == current.revision)
                .then(|| {
                    EntityRef::parse_token(&current.reference)
                        .map(|reference| (reference, proof.at))
                })
                .flatten()
        })
        .collect()
}
