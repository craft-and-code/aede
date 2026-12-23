//! Deriving the typed links between entities.
//!
//! Relations are **inferred**, never read from a file: they follow from the
//! credits and from the track lists. That is what [`RELATION_RULES`] versions,
//! and what lets a stored catalog rebuild them on load without touching the
//! disk — the reason the raw tags are kept per file in the first place.
//!
//! Structural links are derived alongside the two original inferred families:
//! placements, recordings, works, editions, release groups, labels and album
//! artists can all be traversed in either direction. Artist participation is
//! derived from credits without copying credit details into the relation row.
//! Collaborations and duplicate/other-edition links remain weighted summaries.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::text;

use super::{Catalog, EntityKind, Id, Relation, Release, Track, is_performing_role};

/// Version of the rules that derive the `relation` table.
///
/// The relations are **inferred**, not read: they follow from the credits and
/// from the track lists. Changing how they are inferred makes a stored catalog
/// out of date without making it invalid, which is why this is not
/// `store::FORMAT_VERSION` — refusing to load would be out of proportion, and
/// would throw away integrity verdicts that cost hours to obtain. Bump this
/// instead, and every catalog rebuilds its relations on the next load.
pub const RELATION_RULES: u32 = 15;

/// Recomputes every inferred relation from the entities already in place.
///
/// Needs no disk access: the credits and the tracks hold everything. That is
/// exactly what keeping the raw tags per file was for.
pub fn rebuild_relations(catalog: &mut Catalog) {
    catalog.relations.clear();
    build_entity_graph(catalog);
    build_collaboration_graph(catalog);
    build_release_relations(catalog);
}

/// Names of the two relations that tie one album to another copy of itself.
pub const DUPLICATE: &str = "duplicate";
/// Same album, encoded differently: a deliberate second copy.
pub const OTHER_EDITION: &str = "other_edition";
/// A local track placement points to the abstract recording it carries.
pub const PLACEMENT_OF: &str = "placement_of";
/// Reverse of [`PLACEMENT_OF`].
pub const PLACED_AS: &str = "placed_as";
/// A local track belongs to one edition.
pub const PART_OF_RELEASE: &str = "part_of_release";
/// Reverse of [`PART_OF_RELEASE`].
pub const HAS_TRACK: &str = "has_track";
/// A recording realizes a musical work.
pub const PERFORMANCE_OF: &str = "performance_of";
/// Reverse of [`PERFORMANCE_OF`].
pub const HAS_RECORDING: &str = "has_recording";
/// A release is one edition of a release group.
pub const EDITION_OF: &str = "edition_of";
/// Reverse of [`EDITION_OF`].
pub const HAS_EDITION: &str = "has_edition";
/// A release was issued by a label.
pub const RELEASED_BY: &str = "released_by";
/// Reverse of [`RELEASED_BY`].
pub const RELEASED: &str = "released";
/// A release is primarily credited to an album artist.
pub const ALBUM_BY: &str = "album_by";
/// Reverse of [`ALBUM_BY`].
pub const DISCOGRAPHY: &str = "discography";
/// A guest performer appears on another artist's release.
pub const APPEARS_ON: &str = "appears_on";
/// A performer appears on a compilation.
pub const COMPILATION_APPEARANCE: &str = "compilation_appearance";
/// A non-performing credit contributes to a release.
pub const CONTRIBUTED_TO: &str = "contributed_to";

/// Adds the structural and credit-derived edges of the local graph.
fn build_entity_graph(catalog: &mut Catalog) {
    let mut links: Vec<(EntityKind, Id, EntityKind, Id, String, u32)> = Vec::new();
    let mut pair = |a_kind, a, forward: &str, b_kind, b, backward: &str| {
        links.push((a_kind, a, b_kind, b, forward.to_string(), 1));
        links.push((b_kind, b, a_kind, a, backward.to_string(), 1));
    };

    for track in &catalog.tracks {
        pair(
            EntityKind::Track,
            track.id,
            PLACEMENT_OF,
            EntityKind::Recording,
            track.recording_id,
            PLACED_AS,
        );
        if let Some(release_id) = track.release_id {
            pair(
                EntityKind::Track,
                track.id,
                PART_OF_RELEASE,
                EntityKind::Release,
                release_id,
                HAS_TRACK,
            );
        }
    }
    for recording in &catalog.recordings {
        let mut linked = BTreeSet::new();
        for &work_id in recording.work_ids.iter().filter(|&&id| linked.insert(id)) {
            pair(
                EntityKind::Recording,
                recording.id,
                PERFORMANCE_OF,
                EntityKind::Work,
                work_id,
                HAS_RECORDING,
            );
        }
    }
    for release in &catalog.releases {
        if let Some(group_id) = release.release_group_id {
            pair(
                EntityKind::Release,
                release.id,
                EDITION_OF,
                EntityKind::ReleaseGroup,
                group_id,
                HAS_EDITION,
            );
        }
        let mut linked = BTreeSet::new();
        for &label_id in release.label_ids.iter().filter(|&&id| linked.insert(id)) {
            pair(
                EntityKind::Release,
                release.id,
                RELEASED_BY,
                EntityKind::Label,
                label_id,
                RELEASED,
            );
        }
        if let Some(artist_id) = release.album_artist_id {
            pair(
                EntityKind::Release,
                release.id,
                ALBUM_BY,
                EntityKind::Artist,
                artist_id,
                DISCOGRAPHY,
            );
        }
    }

    let mut recording_credits: BTreeMap<(Id, Id, String), u32> = BTreeMap::new();
    let mut release_participations: BTreeMap<(Id, Id, &'static str), BTreeSet<Id>> =
        BTreeMap::new();
    for credit in &catalog.credits {
        if credit.entity_kind != EntityKind::Track {
            continue;
        }
        let Some(track) = catalog.track(credit.entity_id) else {
            continue;
        };
        *recording_credits
            .entry((credit.artist_id, track.recording_id, credit.role.clone()))
            .or_insert(0) += 1;
        let Some(release_id) = track.release_id else {
            continue;
        };
        let Some(release) = catalog.release(release_id) else {
            continue;
        };
        let kind = if is_performing_role(&credit.role) {
            if release.album_artist_id == Some(credit.artist_id) {
                continue;
            }
            if release.is_compilation {
                COMPILATION_APPEARANCE
            } else {
                APPEARS_ON
            }
        } else {
            CONTRIBUTED_TO
        };
        release_participations
            .entry((credit.artist_id, release_id, kind))
            .or_default()
            .insert(track.id);
    }
    for ((artist_id, recording_id, role), weight) in recording_credits {
        let kind = format!("credit:{role}");
        links.push((
            EntityKind::Artist,
            artist_id,
            EntityKind::Recording,
            recording_id,
            kind.clone(),
            weight,
        ));
        links.push((
            EntityKind::Recording,
            recording_id,
            EntityKind::Artist,
            artist_id,
            kind,
            weight,
        ));
    }
    for ((artist_id, release_id, kind), tracks) in release_participations {
        let weight = tracks.len() as u32;
        links.push((
            EntityKind::Artist,
            artist_id,
            EntityKind::Release,
            release_id,
            kind.to_string(),
            weight,
        ));
        links.push((
            EntityKind::Release,
            release_id,
            EntityKind::Artist,
            artist_id,
            kind.to_string(),
            weight,
        ));
    }

    catalog.relations.extend(links.into_iter().map(
        |(source_kind, source_id, target_kind, target_id, kind, weight)| Relation {
            source_kind,
            source_id,
            target_kind,
            target_id,
            kind,
            weight,
            source: "tags".into(),
        },
    ));
}

/// Links the releases that are the same album twice.
///
/// The same album legitimately appears twice in a library — a hi-res copy
/// beside the CD rip, a FLAC beside the MP3 for the car — and illegitimately
/// too, when a folder was copied and forgotten. The model keeps them as two
/// releases either way, because they *are* two sets of files in two folders and
/// that is what one needs to act on. What was missing is the link between them,
/// and the reason for it.
///
/// The two are told apart by their audio, not by their folder: same album
/// artist, same title, same track list, and then
///
/// - the same quality for each corresponding track — nothing distinguishes the
///   copies, and one of them is wasted space;
/// - a different quality — the second copy is there on purpose.
///
/// Disc positions, track positions, titles and compilation status must agree.
/// Distinct explicit MusicBrainz groups or conflicting track evidence rule out a link.
fn build_release_relations(catalog: &mut Catalog) {
    let mut groups: BTreeMap<(Option<Id>, &str, bool), Vec<&Release>> = BTreeMap::new();
    for release in &catalog.releases {
        let title = edition_title(release);
        if title.is_empty() {
            continue;
        }
        groups
            .entry((release.album_artist_id, title, release.is_compilation))
            .or_default()
            .push(release);
    }

    if groups.values().all(|releases| releases.len() < 2) {
        return;
    }
    let mut performers: HashMap<Id, Vec<Id>> = HashMap::new();
    for credit in &catalog.credits {
        if credit.entity_kind == EntityKind::Track && credit.role == "main" {
            performers
                .entry(credit.entity_id)
                .or_default()
                .push(credit.artist_id);
        }
    }
    let mut links: Vec<(Id, Id, &'static str)> = Vec::new();
    for releases in groups.values().filter(|releases| releases.len() > 1) {
        for (i, &left) in releases.iter().enumerate() {
            for &right in &releases[i + 1..] {
                // A shared name and track list cannot override explicit groups.
                if conflicting_release_groups(catalog, left, right)
                    || !same_track_list(catalog, left.id, right.id, &performers)
                {
                    continue;
                }
                let left_quality = quality_fingerprint(catalog, left.id);
                let right_quality = quality_fingerprint(catalog, right.id);
                let kind = if left_quality == right_quality {
                    DUPLICATE
                } else {
                    OTHER_EDITION
                };
                links.push((left.id, right.id, kind));
            }
        }
    }

    for (left, right, kind) in links {
        // Symmetric, like the collaboration graph: navigation works from
        // either side.
        for (source, target) in [(left, right), (right, left)] {
            catalog.relations.push(Relation {
                source_kind: EntityKind::Release,
                source_id: source,
                target_kind: EntityKind::Release,
                target_id: target,
                kind: kind.to_string(),
                weight: 1,
                source: "tags".into(),
            });
        }
    }
}

fn conflicting_release_groups(catalog: &Catalog, left: &Release, right: &Release) -> bool {
    matches!(
        (catalog.valid_release_group_mbid(left), catalog.valid_release_group_mbid(right)),
        (Some(left), Some(right)) if !left.eq_ignore_ascii_case(right)
    )
}

fn edition_title(release: &Release) -> &str {
    if release.key.is_empty() {
        release.title.trim()
    } else {
        &release.key
    }
}

/// `true` when two releases hold the same tracks.
///
/// Disc and track positions and title keys have to match exactly.
/// Positive, known durations only have to be **close**. Two rips of one disc differ by a few
/// hundred milliseconds, and a transcode to a lossy format shifts the end of a
/// track further still — but a
/// live rendition of the same song differs by minutes. Three seconds is the
/// tolerance the duplicate-track check uses, for the same reason.
fn same_track_list(
    catalog: &Catalog,
    left: Id,
    right: Id,
    performers: &HashMap<Id, Vec<Id>>,
) -> bool {
    let (left, right) = (track_list(catalog, left), track_list(catalog, right));
    !left.is_empty() && left.len() == right.len() && left.iter().zip(&right).all(|(a, b)| {
        a.0 == b.0
            && a.1 == b.1
            && !a.2.is_empty()
            && a.2 == b.2
            && matches!((a.3, b.3), (Some(a), Some(b)) if a > 0 && b > 0 && a.abs_diff(b) <= 3_000)
            && match (a.4, b.4) {
                (Some(left), Some(right)) => left.eq_ignore_ascii_case(right),
                _ => !matches!(
                    (performers.get(&a.5), performers.get(&b.5)),
                    (Some(left), Some(right)) if left.iter().all(|artist| !right.contains(artist))
                ),
            }
    })
}

type TrackPositionAndTitle = (u32, Option<u32>, String);

fn track_position_and_title(track: &Track) -> TrackPositionAndTitle {
    (
        track.disc_no.unwrap_or(1).max(1),
        track.track_no,
        text::SearchText::new(&track.title)
            .map(text::SearchText::into_key)
            .unwrap_or_default(),
    )
}

type TrackListEntry<'a> = (u32, Option<u32>, String, Option<u64>, Option<&'a str>, Id);

/// Disc and track positions, titles, durations and recording identities in comparable order.
fn track_list(catalog: &Catalog, release_id: Id) -> Vec<TrackListEntry<'_>> {
    let Some(release) = catalog.release(release_id) else {
        return Vec::new();
    };
    let mut out: Vec<_> = release
        .track_ids
        .iter()
        .filter_map(|&id| catalog.track(id))
        .map(|track| {
            let (disc, number, title) = track_position_and_title(track);
            (
                disc,
                number,
                title,
                track.duration_ms,
                catalog.recording_uuid(track.recording_id),
                track.id,
            )
        })
        .collect();
    out.sort();
    out
}

impl Catalog {
    /// Match an untagged CUE edition to a single known local release group.
    /// Compare ordered positions and durations against a tagged edition. Allow
    /// one title spelling difference and one trailing bonus track, whose
    /// INDEX 01 may place the preceding silence in a different track.
    pub fn cue_edition_group(&self, cue: &super::Release) -> Option<Id> {
        if cue.release_group_id.is_some()
            || cue.mbid.is_some()
            || cue.album_artist_id.is_none()
            || cue.year.is_none()
            || !cue
                .track_ids
                .first()
                .and_then(|id| self.track(*id))
                .and_then(|track| self.image_entry(track))
                .is_some_and(crate::data_image::Entry::is_cue)
        {
            return None;
        }
        let title = edition_title(cue);
        if title.is_empty() {
            return None;
        }
        let cue_tracks = track_list(self, cue.id);
        let mut groups = BTreeSet::new();
        for edition in &self.releases {
            let Some(group) = edition.release_group_id else {
                continue;
            };
            if edition.album_artist_id != cue.album_artist_id
                || edition.year != cue.year
                || edition_title(edition) != title
                || edition.is_compilation != cue.is_compilation
            {
                continue;
            }
            let tracks = track_list(self, edition.id);
            if tracks.len() != cue_tracks.len()
                && tracks.len().checked_add(1) != Some(cue_tracks.len())
            {
                continue;
            }
            let mut same_titles = 0;
            let aligned = tracks.iter().zip(&cue_tracks).enumerate().all(|(index, (a, b))| {
                let same_title = a.2 == b.2;
                same_titles += usize::from(same_title);
                let tolerance = if same_title && index + 1 == tracks.len()
                    && tracks.len() < cue_tracks.len() { 30_000 } else { 3_000 };
                a.0 == b.0 && a.1.is_some_and(|number| number > 0) && a.1 == b.1
                    && matches!((a.3, b.3), (Some(a), Some(b)) if a > 0 && b > 0 && a.abs_diff(b) <= tolerance)
            });
            let enough_titles = same_titles == tracks.len()
                || (tracks.len() >= 10 && same_titles + 1 == tracks.len());
            if !tracks.is_empty() && aligned && enough_titles {
                groups.insert(group);
            }
        }
        (groups.len() == 1)
            .then(|| groups.first().copied())
            .flatten()
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct TrackEncoding {
    codec: String,
    sample_rate: Option<u32>,
    bit_depth: Option<u16>,
    channels: Option<u16>,
    lossless: bool,
    bitrate_kbps: Option<u32>,
}

/// How each corresponding track is encoded, which is what separates a wasted
/// copy from a second one kept on purpose. Keeping positions and multiplicity
/// avoids equating two releases merely because they contain the same set of
/// encodings, attached to different tracks.
fn quality_fingerprint(
    catalog: &Catalog,
    release_id: Id,
) -> Vec<(TrackPositionAndTitle, TrackEncoding)> {
    let Some(release) = catalog.release(release_id) else {
        return Vec::new();
    };
    let mut qualities: Vec<_> = release
        .track_ids
        .iter()
        .filter_map(|&id| catalog.track(id))
        .filter_map(|track| catalog.track_properties(track).map(|props| (track, props)))
        .map(|(track, props)| {
            let sample_rate = props.sample_rate.filter(|&rate| rate > 0);
            let bit_depth = props.bit_depth.filter(|&bits| bits > 0);
            // Compression ratios do not distinguish known lossless encodings.
            let bitrate_kbps = if props.lossless && bit_depth.is_some() && sample_rate.is_some() {
                None
            } else {
                props.bitrate_kbps.filter(|&bitrate| bitrate > 0)
            };
            (
                track_position_and_title(track),
                TrackEncoding {
                    codec: props.codec.trim().to_ascii_lowercase(),
                    sample_rate,
                    bit_depth,
                    channels: props.channels.filter(|&channels| channels > 0),
                    lossless: props.lossless,
                    bitrate_kbps,
                },
            )
        })
        .collect();
    qualities.sort();
    qualities
}

/// Two artists credited on the same track are considered to have
/// collaborated. The weight counts the shared tracks: that is what allows
/// ranking by "played the most with".
fn build_collaboration_graph(catalog: &mut Catalog) {
    let mut per_track: HashMap<Id, BTreeSet<Id>> = HashMap::new();
    for credit in &catalog.credits {
        // Only performers: sharing a composer does not mean two artists ever
        // met, let alone played together.
        if credit.entity_kind == EntityKind::Track && is_performing_role(&credit.role) {
            per_track
                .entry(credit.entity_id)
                .or_default()
                .insert(credit.artist_id);
        }
    }

    let mut weights: BTreeMap<(Id, Id), u32> = BTreeMap::new();
    for artists in per_track.values() {
        let list: Vec<Id> = artists.iter().copied().collect();
        for (i, &a) in list.iter().enumerate() {
            for &b in &list[i + 1..] {
                *weights.entry((a, b)).or_insert(0) += 1;
            }
        }
    }

    for ((a, b), weight) in weights {
        // The relation is symmetric: it is stored in both directions so that
        // navigation is direct from either side.
        catalog.relations.push(Relation {
            source_kind: EntityKind::Artist,
            source_id: a,
            target_kind: EntityKind::Artist,
            target_id: b,
            kind: "collaborated".into(),
            weight,
            source: "tags".into(),
        });
        catalog.relations.push(Relation {
            source_kind: EntityKind::Artist,
            source_id: b,
            target_kind: EntityKind::Artist,
            target_id: a,
            kind: "collaborated".into(),
            weight,
            source: "tags".into(),
        });
    }
}

#[cfg(test)]
#[path = "relations_tests.rs"]
mod tests;
