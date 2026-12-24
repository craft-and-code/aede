//! Read-only coverage of MusicBrainz recording, work and edition credits.
//!
//! A completed relationship lookup with no credits is an answer, not a gap.
//! Count canonical recordings rather than file placements so reissues do not
//! inflate the recording figures. Each local edition has its own lookup;
//! manual edition corrections are counted without pretending it was queried.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Catalog, EntityKind, Id, Recording, Release};
use crate::sources::{
    Facts, MUSICBRAINZ, ReviewDecision, Sources, source_id_key, trusted_with_identity,
};
use crate::user::EntityRef;

/// Exact local scopes for explicit MusicBrainz credit requests.
pub struct CreditTargets {
    /// Track placements with a usable recording identifier.
    pub tracks: Vec<Id>,
    /// The selected edition, if it has its own usable identifier.
    pub edition: Option<Id>,
}

/// Resolve one track or edition without falling back to a name or a directory.
pub fn targeted_credits(catalog: &Catalog, reference: &EntityRef) -> Option<CreditTargets> {
    let id = reference.resolve(catalog)?;
    let (tracks, edition) = match reference.kind {
        EntityKind::Track => (std::slice::from_ref(&id), None),
        EntityKind::Release => {
            let release = catalog.release(id)?;
            (
                release.track_ids.as_slice(),
                release
                    .mbid
                    .as_deref()
                    .filter(|mbid| crate::musicbrainz::valid_id(mbid))
                    .map(|_| id),
            )
        }
        _ => return None,
    };
    let tracks: Vec<_> = tracks
        .iter()
        .copied()
        .filter(|&track| {
            catalog
                .track(track)
                .and_then(|row| catalog.recording(row.recording_id))
                .and_then(|recording| recording.mbid.as_deref())
                .is_some_and(crate::musicbrainz::valid_id)
        })
        .collect();
    (!tracks.is_empty() || edition.is_some()).then_some(CreditTargets { tracks, edition })
}

/// What is known about a recording or edition's external credits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditStatus {
    /// No usable local MusicBrainz identifier to ask about.
    Unidentified,
    /// No completed MusicBrainz relationship lookup is attached.
    Waiting,
    /// A completed answer exists, but its source identity is not trusted.
    Untrusted,
    /// A trusted lookup completed and returned no credits in its scope.
    Empty,
    /// A trusted lookup returned at least one credit in its scope.
    Credited,
}

impl CreditStatus {
    /// Stable machine-readable spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unidentified => "unidentified",
            Self::Waiting => "waiting",
            Self::Untrusted => "untrusted",
            Self::Empty => "empty",
            Self::Credited => "credited",
        }
    }
}

/// Counts by retained credit lookup state, independent of file placements.
#[derive(Debug, Default, serde::Serialize)]
pub struct CreditCounts {
    /// Number of classified identities.
    pub total: usize,
    /// Trusted completed lookups with credits.
    pub credited: usize,
    /// Trusted completed lookups without credits.
    pub empty: usize,
    /// Known identities still waiting for a completed answer.
    pub waiting: usize,
    /// Completed answers with unresolved trust.
    pub untrusted: usize,
    /// Identities without a usable identifier.
    pub unidentified: usize,
}

impl CreditCounts {
    /// Count one classified recording or edition.
    pub fn add(&mut self, status: CreditStatus) {
        self.total += 1;
        match status {
            CreditStatus::Credited => self.credited += 1,
            CreditStatus::Empty => self.empty += 1,
            CreditStatus::Waiting => self.waiting += 1,
            CreditStatus::Untrusted => self.untrusted += 1,
            CreditStatus::Unidentified => self.unidentified += 1,
        }
    }
}

/// One canonical recording's coverage and the scope of its sourced credits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordingCreditCoverage {
    /// Canonical recording in this catalog.
    pub recording_id: Id,
    /// Current external-credit state.
    pub status: CreditStatus,
    /// Direct recording relationships in the trusted answer.
    pub recording_credits: usize,
    /// Work-level relationships in the trusted answer.
    pub work_credits: usize,
}

/// One local edition's external lookup and separately supplied corrections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditionCreditCoverage {
    /// Local release edition in this catalog.
    pub release_id: Id,
    /// MusicBrainz lookup state; manual corrections do not complete a lookup.
    pub status: CreditStatus,
    /// Edition relationships in the trusted completed MusicBrainz answer.
    pub edition_credits: usize,
    /// Trusted manual edition corrections, independent of lookup completion.
    pub manual_credits: usize,
}

/// Classify local editions separately from their canonical recordings.
///
/// Only an exact, completed and trusted MusicBrainz answer supplies the lookup
/// status. A manual correction uses its explicit local scope, never completes
/// an external lookup, and cannot supply recording or work coverage. Counts
/// describe the retained answers; excluding an individual relationship does
/// not erase the evidence that an external lookup was completed.
pub fn editions(catalog: &Catalog, sources: &Sources) -> Vec<EditionCreditCoverage> {
    edition_rows(catalog, sources, &catalog.releases)
}

/// Coverage for one edition, without building rows for the rest of the library.
pub fn edition(catalog: &Catalog, sources: &Sources, id: Id) -> Option<EditionCreditCoverage> {
    edition_rows(catalog, sources, std::slice::from_ref(catalog.release(id)?))
        .into_iter()
        .next()
}

fn edition_rows(
    catalog: &Catalog,
    sources: &Sources,
    releases: &[Release],
) -> Vec<EditionCreditCoverage> {
    let records = match releases {
        [release] => sources.edition_sources_for(catalog, release.id),
        _ => sources.edition_sources(catalog),
    };
    let reviews = reviews_by_claim(sources, EntityKind::Release);
    releases
        .iter()
        .map(|release| {
            let local_id = usable_id(release.mbid.as_deref());
            let mut coverage = EditionCreditCoverage {
                release_id: release.id,
                status: if local_id.is_some() {
                    CreditStatus::Waiting
                } else {
                    CreditStatus::Unidentified
                },
                edition_credits: 0,
                manual_credits: 0,
            };
            for source in [MUSICBRAINZ, "manual"] {
                let Some(record) = records.get(release.id, source) else {
                    continue;
                };
                let Facts::Release(facts) = &record.facts else {
                    continue;
                };
                // Manual corrections keep their declared local scope even
                // when its tag cannot be queried as a MusicBrainz UUID.
                let exact_edition = release
                    .mbid
                    .as_deref()
                    .filter(|id| !id.trim().is_empty())
                    .is_some_and(|id| record.matches_edition(id));
                let review = reviews
                    .get(&(
                        record.key.as_str(),
                        record.source.as_str(),
                        source_id_key(&record.source, record.source_id.as_deref()),
                    ))
                    .copied();
                let local_identity = record
                    .musicbrainz_release_identity()
                    .and_then(|identity| identity.local_id(catalog, release));
                let trusted = trusted_with_identity(record, local_identity, review);
                if source == "manual" {
                    if trusted && (facts.edition_mbid.is_none() || exact_edition) {
                        coverage.manual_credits = facts.credits.len();
                    }
                } else if local_id.is_some() && exact_edition && facts.relationships_complete {
                    if !trusted {
                        coverage.status = CreditStatus::Untrusted;
                    } else {
                        coverage.edition_credits = facts.credits.len();
                        coverage.status = if facts.credits.is_empty() {
                            CreditStatus::Empty
                        } else {
                            CreditStatus::Credited
                        };
                    }
                }
            }
            coverage
        })
        .collect()
}

fn usable_id(id: Option<&str>) -> Option<&str> {
    id.filter(|id| crate::musicbrainz::valid_id(id))
}

fn reviews_by_claim(
    sources: &Sources,
    kind: EntityKind,
) -> BTreeMap<(&str, &str, Option<Cow<'_, str>>), ReviewDecision> {
    let mut result = BTreeMap::new();
    for review in sources
        .reviews
        .iter()
        .filter(|review| review.entity.kind == kind)
    {
        // Keep the first matching decision, exactly as Sources::review_for.
        result
            .entry((
                review.entity.key.as_str(),
                review.source.as_str(),
                source_id_key(&review.source, review.source_id.as_deref()),
            ))
            .or_insert(review.decision);
    }
    result
}

/// Classify every canonical recording, including those without an MBID.
pub fn recordings(catalog: &Catalog, sources: &Sources) -> Vec<RecordingCreditCoverage> {
    recording_rows(catalog, sources, &catalog.recordings)
}

/// Reuse a catalog-wide classification to select distinct recordings of one edition.
pub fn recordings_on_release<'a>(
    catalog: &'a Catalog,
    release: &'a crate::model::Release,
    coverage: &'a [RecordingCreditCoverage],
) -> impl Iterator<Item = &'a RecordingCreditCoverage> + 'a {
    let mut seen = BTreeSet::new();
    release
        .track_ids
        .iter()
        .filter_map(move |&id| catalog.track(id))
        .filter(move |track| seen.insert(track.recording_id))
        .filter_map(move |track| coverage.get(track.recording_id as usize))
}

/// Coverage of distinct canonical recordings on one visible edition.
pub fn release_recordings(catalog: &Catalog, sources: &Sources, id: Id) -> Option<CreditCounts> {
    let mut seen = BTreeSet::new();
    let recordings = catalog
        .release(id)?
        .track_ids
        .iter()
        .filter_map(|&id| catalog.track(id))
        .filter(|track| seen.insert(track.recording_id))
        .filter_map(|track| catalog.recording(track.recording_id));
    let mut counts = CreditCounts::default();
    for row in recording_rows(catalog, sources, recordings) {
        counts.add(row.status);
    }
    Some(counts)
}

/// Classify one recording with the same receipt and trust policy as the catalogue audit.
pub fn recording(catalog: &Catalog, sources: &Sources, id: Id) -> Option<RecordingCreditCoverage> {
    recording_rows(
        catalog,
        sources,
        std::slice::from_ref(catalog.recording(id)?),
    )
    .into_iter()
    .next()
}

fn recording_rows<'a>(
    catalog: &Catalog,
    sources: &Sources,
    recordings: impl IntoIterator<Item = &'a Recording>,
) -> Vec<RecordingCreditCoverage> {
    let records_by_path: BTreeMap<&str, &crate::sources::SourceRecord> = sources
        .records
        .iter()
        .filter(|record| record.source == MUSICBRAINZ && matches!(&record.facts, Facts::Track(_)))
        .map(|record| (record.key.as_str(), record))
        .collect();
    let reviews = reviews_by_claim(sources, EntityKind::Track);
    recordings
        .into_iter()
        .map(|recording| {
            let local_id = usable_id(recording.mbid.as_deref());
            let mut coverage = RecordingCreditCoverage {
                recording_id: recording.id,
                status: if local_id.is_some() {
                    CreditStatus::Waiting
                } else {
                    CreditStatus::Unidentified
                },
                recording_credits: 0,
                work_credits: 0,
            };
            let Some(local_id) = local_id else {
                return coverage;
            };
            for &track_id in &recording.track_ids {
                let Some(entity) = EntityRef::of(catalog, EntityKind::Track, track_id) else {
                    continue;
                };
                let Some(record) = records_by_path.get(entity.key.as_str()) else {
                    continue;
                };
                let Facts::Track(facts) = &record.facts else {
                    continue;
                };
                let Some(answered_id) = record
                    .musicbrainz_recording_identity()
                    .filter(|_| facts.relationships_complete)
                else {
                    continue;
                };
                let review = reviews
                    .get(&(
                        record.key.as_str(),
                        record.source.as_str(),
                        source_id_key(&record.source, record.review_source_id()),
                    ))
                    .copied();
                if !trusted_with_identity(record, Some(local_id), review) {
                    if coverage.status == CreditStatus::Waiting {
                        coverage.status = CreditStatus::Untrusted;
                    }
                    continue;
                }
                // Accepting an attachment does not turn it into a completed
                // lookup of a different local ID. Fetch reuses only these IDs.
                if !crate::musicbrainz::same_id(answered_id, local_id)
                    && !record
                        .musicbrainz_lookup_alias()
                        .is_some_and(|alias| crate::musicbrainz::same_id(alias, local_id))
                {
                    continue;
                }
                let work_credits = facts.works.iter().map(|work| work.credits.len()).sum();
                let direct_credits = facts.credits.len();
                // Several local placements can carry the same recording. A
                // source answer is a snapshot, not an additive list of rows.
                // Prefer the most informative trusted completed snapshot.
                if coverage.status != CreditStatus::Credited
                    || direct_credits + work_credits
                        > coverage.recording_credits + coverage.work_credits
                {
                    coverage.recording_credits = direct_credits;
                    coverage.work_credits = work_credits;
                    coverage.status = if direct_credits + work_credits == 0 {
                        CreditStatus::Empty
                    } else {
                        CreditStatus::Credited
                    };
                }
            }
            coverage
        })
        .collect()
}

#[cfg(test)]
#[path = "credit_coverage_tests.rs"]
mod tests;
