//! Evidence-backed relocation and compatibility with old album references.

use super::*;
use crate::json::Json;
use crate::model::AudioFile;
use crate::store::{StoreError, stored_fields};

/// Last observed identity evidence for a file named by personal data.
///
/// A basename alone never proves a move. Size, stream characteristics and
/// identifying tags must agree, as must an acoustic fingerprint when one was
/// available. This is a conservative relocation heuristic, not a byte checksum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackIdentity {
    /// Path at which the evidence was observed.
    pub path: String,
    /// File size in bytes.
    pub size: u64,
    /// Codec declared by the stream.
    pub codec: String,
    /// Duration measured from the stream.
    pub duration_ms: Option<u64>,
    /// Sampling frequency in hertz.
    pub sample_rate: Option<u32>,
    /// Stream precision when meaningful.
    pub bit_depth: Option<u16>,
    /// Number of channels.
    pub channels: Option<u16>,
    /// Identifying tags, without notes, lyrics or other large text fields.
    pub metadata: BTreeMap<String, Vec<String>>,
    /// Acoustic fingerprint, when already known without reading the file.
    pub fingerprint: Option<String>,
}

impl TrackIdentity {
    fn of(file: &AudioFile) -> Self {
        let metadata = [
            "title",
            "artist",
            "artists",
            "albumartist",
            "albumartists",
            "album",
            "tracknumber",
            "discnumber",
            "musicbrainz_recordingid",
            "musicbrainz_albumid",
            "isrc",
        ]
        .into_iter()
        .filter_map(|key| {
            file.tags
                .get(key)
                .map(|values| (key.into(), values.clone()))
        })
        .collect();
        Self {
            path: file.path.clone(),
            size: file.size,
            codec: file.properties.codec.clone(),
            duration_ms: file.properties.duration_ms,
            sample_rate: file.properties.sample_rate,
            bit_depth: file.properties.bit_depth,
            channels: file.properties.channels,
            metadata,
            fingerprint: file.fingerprint.as_ref().map(|fp| fp.data.clone()),
        }
    }

    fn same_metadata(&self, current: &Self) -> bool {
        self.size == current.size
            && self.codec == current.codec
            && self.duration_ms == current.duration_ms
            && self.sample_rate == current.sample_rate
            && self.bit_depth == current.bit_depth
            && self.channels == current.channels
            && self.metadata == current.metadata
    }

    fn retain_fingerprint(&mut self, previous: &Self) {
        if self.fingerprint.is_none() && self.same_metadata(previous) {
            self.fingerprint.clone_from(&previous.fingerprint);
        }
    }

    fn matches(&self, file: &AudioFile) -> bool {
        let current = Self::of(file);
        self.same_metadata(&current)
            && self
                .fingerprint
                .as_ref()
                .is_none_or(|fp| current.fingerprint.as_ref() == Some(fp))
    }

    pub(super) fn to_json(&self) -> Json {
        let mut row = Json::obj();
        row.set("path", self.path.as_str().into());
        row.set("size", self.size.into());
        row.set("codec", self.codec.as_str().into());
        if let Some(value) = self.duration_ms {
            row.set("duration_ms", value.into());
        }
        if let Some(value) = self.sample_rate {
            row.set("sample_rate", value.into());
        }
        if let Some(value) = self.bit_depth {
            row.set("bit_depth", u32::from(value).into());
        }
        if let Some(value) = self.channels {
            row.set("channels", u32::from(value).into());
        }
        if let Some(value) = &self.fingerprint {
            row.set("fingerprint", value.as_str().into());
        }
        let mut metadata = Json::obj();
        for (key, values) in &self.metadata {
            metadata.set(
                key,
                Json::Arr(values.iter().map(|value| value.as_str().into()).collect()),
            );
        }
        row.set("metadata", metadata);
        row
    }

    pub(super) fn from_json(row: &Json) -> Result<Self, StoreError> {
        const INVALID: &str = "invalid track relocation evidence";
        let invalid = || StoreError::Invalid(INVALID);
        // A damaged optional value must not weaken a future match by becoming absent.
        stored_fields(
            row,
            &["duration_ms"],
            |value| value.as_u64().is_some(),
            INVALID,
        )?;
        stored_fields(
            row,
            &["sample_rate"],
            |value| value.as_u32().is_some(),
            INVALID,
        )?;
        stored_fields(
            row,
            &["bit_depth", "channels"],
            |value| {
                value
                    .as_u32()
                    .is_some_and(|number| u16::try_from(number).is_ok())
            },
            INVALID,
        )?;
        stored_fields(
            row,
            &["fingerprint"],
            |value| value.as_str().is_some(),
            INVALID,
        )?;
        let Some(Json::Obj(fields)) = row.get("metadata") else {
            return Err(invalid());
        };
        let metadata = fields
            .iter()
            .map(|(key, values)| {
                Some((
                    key.clone(),
                    values
                        .as_arr()?
                        .iter()
                        .map(Json::as_string)
                        .collect::<Option<Vec<_>>>()?,
                ))
            })
            .collect::<Option<BTreeMap<_, _>>>()
            .ok_or_else(invalid)?;
        Ok(Self {
            path: row
                .field_str("path")
                .filter(|path| crate::store::valid_file_path(path))
                .ok_or_else(invalid)?,
            size: row.field_u64("size").ok_or_else(invalid)?,
            codec: row.field_str("codec").ok_or_else(invalid)?,
            duration_ms: row.field_u64("duration_ms"),
            sample_rate: row.field_u32("sample_rate"),
            bit_depth: row.field_u32("bit_depth").and_then(|n| n.try_into().ok()),
            channels: row.field_u32("channels").and_then(|n| n.try_into().ok()),
            metadata,
            fingerprint: row.field_str("fingerprint"),
        })
    }
}

pub(super) fn read(value: &Json) -> Result<Vec<TrackIdentity>, StoreError> {
    let mut identities = Vec::new();
    let mut by_path = BTreeMap::new();
    for row in value
        .get("track_identities")
        .and_then(Json::as_arr)
        .unwrap_or(&[])
    {
        let identity = TrackIdentity::from_json(row)?;
        if let Some(&index) = by_path.get(&identity.path) {
            if identities[index] != identity {
                return Err(StoreError::Invalid("conflicting track relocation evidence"));
            }
        } else {
            by_path.insert(identity.path.clone(), identities.len());
            identities.push(identity);
        }
    }
    Ok(identities)
}

impl UserData {
    /// Retain relocation evidence for a confirmed ordinary file without reattaching other records.
    pub fn remember_played_file(&mut self, file: &AudioFile) {
        self.remember_played_source(file, None);
    }

    /// Keep the fingerprint observed when preparing the same version of a played file.
    /// Callers must confirm the file identity before supplying that evidence.
    pub fn remember_played_source(&mut self, file: &AudioFile, observed_fingerprint: Option<&str>) {
        if file.sacd.is_some() || file.data_image.is_some() {
            return;
        }
        let mut current = TrackIdentity::of(file);
        if current.fingerprint.is_none() {
            current.fingerprint = observed_fingerprint.map(str::to_owned);
        }
        if let Some(previous) = self
            .track_identities
            .iter_mut()
            .find(|previous| previous.path == current.path)
        {
            current.retain_fingerprint(previous);
            *previous = current;
        } else {
            self.track_identities.push(current);
        }
    }
}

pub(crate) fn personal_targets(data: &UserData) -> impl Iterator<Item = (&str, &EntityRef)> {
    data.annotations
        .iter()
        .map(|a| (a.owner.as_str(), &a.target))
        .chain(data.plays.iter().map(|p| (p.owner.as_str(), &p.track)))
        .chain(data.counts.iter().map(|c| (c.owner.as_str(), &c.track)))
        .chain(data.scrobbles.iter().map(|p| (p.owner.as_str(), &p.track)))
        .chain(
            data.playlists
                .iter()
                .flat_map(|p| p.tracks.iter().map(|track| (p.owner.as_str(), track))),
        )
        .chain(data.client_queues.iter().flat_map(|queue| {
            queue
                .tracks
                .iter()
                .chain(queue.current.iter())
                .map(|track| (queue.owner.as_str(), track))
        }))
        .chain(data.relation_annotations.iter().flat_map(|a| {
            [
                (a.owner.as_str(), &a.relation.source),
                (a.owner.as_str(), &a.relation.target),
            ]
        }))
}

fn track_paths(data: &UserData) -> BTreeSet<&str> {
    personal_targets(data)
        .map(|(_, target)| target)
        .filter(|target| target.kind == EntityKind::Track)
        .map(|target| target.key.as_str())
        .collect()
}

fn relinked_track_paths(data: &UserData) -> impl Iterator<Item = &str> {
    data.relinks
        .iter()
        .filter(|event| event.from.kind == EntityKind::Track)
        .flat_map(|event| [event.from.key.as_str(), event.to.key.as_str()])
}

pub(super) fn prune_track_identities(data: &mut UserData) {
    let mut identities = std::mem::take(&mut data.track_identities);
    let mut paths = track_paths(data);
    paths.extend(relinked_track_paths(data));
    identities.retain(|identity| paths.contains(identity.path.as_str()));
    data.track_identities = identities;
}

fn unique_file<'a>(
    identity: &TrackIdentity,
    candidates: impl Iterator<Item = &'a AudioFile>,
) -> Option<&'a AudioFile> {
    let mut matching = candidates
        .filter(|file| file.sacd.is_none() && file.data_image.is_none() && identity.matches(file));
    let candidate = matching.next()?;
    matching.next().is_none().then_some(candidate)
}

fn discard_conflicting_moves(moves: &mut BTreeMap<(String, EntityRef), EntityRef>) {
    // Two missing references converging on one file are ambiguous as well.
    let mut destinations = BTreeMap::new();
    for ((owner, _), to) in &*moves {
        *destinations
            .entry((owner.clone(), to.clone()))
            .or_insert(0usize) += 1;
    }
    moves.retain(|(owner, _), to| destinations.get(&(owner.clone(), to.clone())) == Some(&1));
}

fn apply_moves(
    data: &mut UserData,
    moves: &BTreeMap<(String, EntityRef), EntityRef>,
    mut visit: impl FnMut(&EntityRef, bool),
) {
    for (owner, target) in data
        .annotations
        .iter_mut()
        .map(|a| (&a.owner, &mut a.target))
        .chain(data.plays.iter_mut().map(|p| (&p.owner, &mut p.track)))
        .chain(data.counts.iter_mut().map(|c| (&c.owner, &mut c.track)))
        .chain(data.scrobbles.iter_mut().map(|p| (&p.owner, &mut p.track)))
        .chain(
            data.playlists
                .iter_mut()
                .flat_map(|p| p.tracks.iter_mut().map(|track| (&p.owner, track))),
        )
        .chain(data.client_queues.iter_mut().flat_map(|queue| {
            let owner = &queue.owner;
            queue
                .tracks
                .iter_mut()
                .chain(queue.current.iter_mut())
                .map(move |track| (owner, track))
        }))
    {
        let moved = if let Some(next) = moves.get(&(owner.clone(), target.clone())) {
            *target = next.clone();
            true
        } else {
            false
        };
        visit(target, moved);
    }
    for annotation in &mut data.relation_annotations {
        for endpoint in [
            &mut annotation.relation.source,
            &mut annotation.relation.target,
        ] {
            if let Some(next) = moves.get(&(annotation.owner.clone(), endpoint.clone())) {
                *endpoint = next.clone();
            }
        }
    }
}

/// Only identities able to collide with a newly recorded track need a catalogue lookup.
pub(crate) fn playback_relocation_candidates<'a>(
    data: &'a UserData,
    owner: &str,
    played: &[&AudioFile],
) -> (Vec<&'a TrackIdentity>, BTreeSet<String>) {
    let known: BTreeSet<_> = personal_targets(data)
        .filter(|(held, target)| *held == owner && target.kind == EntityKind::Track)
        .map(|(_, target)| target)
        .collect();
    let destinations: BTreeMap<_, _> = played
        .iter()
        .filter(|file| file.sacd.is_none() && file.data_image.is_none())
        .filter(|file| !known.contains(&EntityRef::new(EntityKind::Track, &file.path)))
        .map(|file| (file.path.clone(), TrackIdentity::of(file)))
        .collect();
    if destinations.is_empty() {
        return (vec![], BTreeSet::new());
    }
    let undone: BTreeSet<_> = data
        .relinks
        .iter()
        .filter(|event| {
            event.owner == owner
                && event.undone_at.is_some()
                && event.from.kind == EntityKind::Track
        })
        .map(|event| event.from.key.as_str())
        .collect();
    let identities: BTreeMap<_, _> = data
        .track_identities
        .iter()
        .filter(|identity| !undone.contains(identity.path.as_str()))
        .map(|identity| (identity.path.as_str(), identity))
        .collect();
    let candidates = known
        .into_iter()
        .filter_map(|target| identities.get(target.key.as_str()).copied())
        .filter(|old| {
            destinations.values().any(|new| {
                text::file_name(&old.path) == text::file_name(&new.path) && old.same_metadata(new)
            })
        })
        .collect();
    (candidates, destinations.into_keys().collect())
}

pub(crate) fn reconcile_played_tracks(
    data: &mut UserData,
    owner: &str,
    unresolved: Vec<TrackIdentity>,
    files: &[AudioFile],
    destinations: &BTreeSet<String>,
) -> bool {
    let mut moves = BTreeMap::new();
    for identity in unresolved {
        let basename = text::file_name(&identity.path);
        let candidates = files.iter().filter(|file| file.file_name() == basename);
        if let Some(file) = unique_file(&identity, candidates)
            && destinations.contains(&file.path)
        {
            moves.insert(
                (
                    owner.to_owned(),
                    EntityRef::new(EntityKind::Track, identity.path),
                ),
                EntityRef::new(EntityKind::Track, &file.path),
            );
        }
    }
    discard_conflicting_moves(&mut moves);
    if moves.is_empty() {
        return false;
    }
    apply_moves(data, &moves, |_, _| {});
    for to in moves.values() {
        if let Some(file) = files.iter().find(|file| file.path == to.key) {
            data.remember_played_file(file);
        }
    }
    true
}

/// Counts personal records attached, waiting, or relocated during reconciliation.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Attachment {
    /// Records whose target is in the catalog.
    pub attached: usize,
    /// Records whose target is absent and retained unchanged.
    pub waiting: usize,
    /// Records whose reference was migrated or whose file moved.
    pub moved: usize,
}

pub(super) fn resolve_release(reference: &EntityRef, catalog: &Catalog) -> Option<Id> {
    if let Some(release) = catalog.releases.iter().find(|release| {
        EntityRef::of(catalog, EntityKind::Release, release.id).as_ref() == Some(reference)
    }) {
        return Some(release.id);
    }
    let (prefix, folder) = split_release_key(&reference.key)?;
    let legacy_parent = text::disc_folder(text::file_name(folder)).map(|_| text::folder(folder));
    let mut matches = catalog.releases.iter().filter(|release| {
        EntityRef::of(catalog, EntityKind::Release, release.id).is_some_and(|current| {
            let Some((current_prefix, current_folder)) = split_release_key(&current.key) else {
                return false;
            };
            current_prefix == prefix
                && (current_folder == folder || legacy_parent == Some(current_folder))
        })
    });
    let found = matches.next()?;
    matches.next().is_none().then_some(found.id)
}

/// Resolution for a reconciliation pass, including artist MBIDs and legacy recording aliases.
/// Building once keeps a referenced library from being walked for every record.
pub(crate) struct ReferenceIndex {
    current: BTreeMap<EntityRef, (Id, usize)>,
    artist_mbids: BTreeMap<String, (Id, usize)>,
}

impl ReferenceIndex {
    pub(crate) fn new(catalog: &Catalog, kinds: BTreeSet<EntityKind>) -> Self {
        let mut current: BTreeMap<EntityRef, (Id, usize)> = BTreeMap::new();
        let mut artist_mbids: BTreeMap<String, (Id, usize)> = BTreeMap::new();
        for kind in kinds {
            let ids: Vec<_> = match kind {
                EntityKind::Track => catalog.tracks.iter().map(|row| row.id).collect(),
                EntityKind::Release => catalog.releases.iter().map(|row| row.id).collect(),
                EntityKind::Artist => catalog.artists.iter().map(|row| row.id).collect(),
                EntityKind::Recording => {
                    for recording in &catalog.recordings {
                        let identifier = recording.nonblank_mbid().map(crate::musicbrainz::id_key);
                        let placements = recording.track_ids.iter().filter_map(|&id| {
                            let track = catalog.track(id)?;
                            let file = catalog.file(track.file_id)?;
                            Some(format!("local:{}", track.source_key(&file.path)))
                        });
                        for key in identifier
                            .into_iter()
                            .map(std::borrow::Cow::into_owned)
                            .chain(placements)
                        {
                            current
                                .entry(EntityRef::new(kind, key))
                                .and_modify(|(owner, count)| {
                                    if *owner != recording.id {
                                        *count += 1;
                                    }
                                })
                                .or_insert((recording.id, 1));
                        }
                    }
                    continue;
                }
                EntityKind::Work => catalog.works.iter().map(|row| row.id).collect(),
                EntityKind::ReleaseGroup => {
                    catalog.release_groups.iter().map(|row| row.id).collect()
                }
                EntityKind::Label => catalog.labels.iter().map(|row| row.id).collect(),
                EntityKind::Genre => catalog.genres.iter().map(|row| row.id).collect(),
            };
            for id in ids {
                if let Some(reference) = EntityRef::of(catalog, kind, id) {
                    current
                        .entry(reference)
                        .and_modify(|value| value.1 += 1)
                        .or_insert((id, 1));
                }
            }
            if kind == EntityKind::Artist {
                for artist in &catalog.artists {
                    if let Some(mbid) = artist.mbid.as_deref() {
                        artist_mbids
                            .entry(crate::musicbrainz::id_key(mbid).into_owned())
                            .and_modify(|row| row.1 += 1)
                            .or_insert((artist.id, 1));
                    }
                }
            }
        }
        Self {
            current,
            artist_mbids,
        }
    }

    pub(crate) fn resolve(&self, target: &EntityRef) -> Option<Id> {
        if target.kind == EntityKind::Recording {
            let key = crate::musicbrainz::id_key(&target.key);
            return self
                .current
                .get(&EntityRef::new(target.kind, key.into_owned()))
                .and_then(|(id, count)| (*count == 1).then_some(*id));
        }
        if let Some((id, _)) = self.current.get(target) {
            return Some(*id);
        }
        if target.kind == EntityKind::Artist {
            // Exact local keys keep their priority over the UUID-normalized
            // fallback, which must still identify precisely one artist.
            let mbid = target.key.strip_prefix("mbid:")?;
            return self
                .artist_mbids
                .get(crate::musicbrainz::id_key(mbid).as_ref())
                .and_then(|(id, count)| (*count == 1).then_some(*id));
        }
        if target.kind != EntityKind::Release {
            return None;
        }
        let parent = EntityRef::new(EntityKind::Release, legacy_release_parent_key(&target.key)?);
        self.current
            .get(&parent)
            .and_then(|(id, count)| (*count == 1).then_some(*id))
    }
}

pub(crate) fn legacy_release_parent_key(key: &str) -> Option<String> {
    let (prefix, folder) = split_release_key(key)?;
    text::disc_folder(text::file_name(folder))?;
    Some(format!(
        "{prefix}{RELEASE_KEY_SEPARATOR}{}",
        text::folder(folder)
    ))
}

/// Reconciles personal references without guessing from a filename alone.
///
/// Existing references capture optional file evidence. Missing tracks move only
/// to one matching basename, size, metadata and stream identity, with no personal
/// data already at the destination for that owner. Legacy references lacking
/// evidence remain waiting. Album references using a former disc folder migrate
/// to the release's canonical folder only when their resolution is unambiguous.
/// Artist MBID aliases follow the same unique-identity rule as direct lookup;
/// canonical keys and conflicting personal records retain their precedence.
/// No annotation, play or counter is deleted.
pub fn reconcile(data: &mut UserData, catalog: &Catalog) -> Attachment {
    reconcile_with_undos(data, catalog, &[])
}

/// Resolve incoming references before merging, retaining local undo vetoes.
///
/// Confirmed identities then share the ordinary merge rules. Local audit
/// events only veto inference; they are neither copied nor replayed.
pub fn reconcile_import(
    incoming: &mut UserData,
    current: &UserData,
    catalog: &Catalog,
) -> Attachment {
    reconcile_with_undos(incoming, catalog, &current.relinks)
}

fn reconcile_with_undos(data: &mut UserData, catalog: &Catalog, undos: &[Relink]) -> Attachment {
    let mut report = Attachment::default();
    let mut files_by_name: BTreeMap<&str, Vec<&AudioFile>> = BTreeMap::new();
    for file in &catalog.files {
        files_by_name
            .entry(file.file_name())
            .or_default()
            .push(file);
    }
    let identities: BTreeMap<_, _> = data
        .track_identities
        .iter()
        .map(|identity| (identity.path.as_str(), identity))
        .collect();
    let existing: BTreeSet<_> = personal_targets(data)
        .map(|(owner, target)| (owner.to_owned(), target.clone()))
        .collect();
    let references = ReferenceIndex::new(
        catalog,
        existing.iter().map(|(_, target)| target.kind).collect(),
    );
    let undone: BTreeSet<_> = data
        .relinks
        .iter()
        .chain(undos)
        .filter(|event| event.undone_at.is_some())
        .map(|event| (&event.owner, &event.from))
        .collect();
    let mut moves = BTreeMap::new();
    for (owner, target) in &existing {
        let next = if let Some(id) = references.resolve(target) {
            if target.kind == EntityKind::Recording {
                EntityRef::recording_with(catalog, id, |reference| references.resolve(reference))
            } else {
                EntityRef::of(catalog, target.kind, id)
            }
        } else if target.kind == EntityKind::Track {
            if undone.contains(&(owner, target)) {
                continue;
            }
            identities.get(target.key.as_str()).and_then(|identity| {
                let candidates = files_by_name.get(text::file_name(&target.key))?;
                unique_file(identity, candidates.iter().copied())
                    .map(|candidate| EntityRef::new(EntityKind::Track, &candidate.path))
            })
        } else {
            None
        };
        if let Some(next) = next
            && next != *target
            && !existing.contains(&(owner.clone(), next.clone()))
        {
            moves.insert((owner.clone(), target.clone()), next);
        }
    }
    discard_conflicting_moves(&mut moves);
    apply_moves(data, &moves, |target, moved| {
        report.moved += usize::from(moved);
        if references.resolve(target).is_some() {
            report.attached += 1;
        } else {
            report.waiting += 1;
        }
    });
    let mut identities: BTreeMap<_, _> = std::mem::take(&mut data.track_identities)
        .into_iter()
        .map(|identity| (identity.path.clone(), identity))
        .collect();
    let mut paths = track_paths(data);
    for file in catalog
        .files
        .iter()
        .filter(|file| paths.contains(file.path.as_str()))
    {
        let mut current = TrackIdentity::of(file);
        if let Some(previous) = identities.get(&file.path) {
            current.retain_fingerprint(previous);
        }
        identities.insert(file.path.clone(), current);
    }
    paths.extend(relinked_track_paths(data));
    data.track_identities = identities
        .into_values()
        .filter(|identity| paths.contains(identity.path.as_str()))
        .collect();
    report
}

#[cfg(test)]
#[path = "user_identity_tests.rs"]
mod tests;
