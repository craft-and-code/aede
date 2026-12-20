//! Source-backed artist identities for contributors absent from local tags.
//!
//! These are read-only views over trusted credit assertions, not new catalog
//! artists. Grouping by MusicBrainz ID prevents two namesakes from becoming
//! one person and prevents a reissue from inventing another identity.

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Catalog, Id};
use crate::sources::Sources;
use crate::text;

/// An artist credited on local recordings but not identified in local tags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcedContributor {
    /// MusicBrainz artist identity from the credited relationship.
    pub mbid: String,
    /// Canonical name reported by the most recent trusted credit.
    pub name: String,
    /// Other canonical or credited-as spellings carried by those credits.
    pub names: Vec<String>,
    /// Local recordings on which this person has a trusted credit.
    pub recording_ids: Vec<Id>,
    /// Local editions on which the artist has a direct edition credit.
    pub release_ids: Vec<Id>,
    /// Explicit work identities on which this person has a trusted credit.
    pub work_mbids: Vec<String>,
}

struct Builder {
    mbid: String,
    name: String,
    fetched_at: u64,
    names: BTreeSet<String>,
    recording_ids: BTreeSet<Id>,
    release_ids: BTreeSet<Id>,
    work_mbids: BTreeMap<String, String>,
}

/// Group active trusted source credits into stable, non-local artist identities.
pub fn sourced(catalog: &Catalog, sources: &Sources) -> Vec<SourcedContributor> {
    let artists = crate::credit_artists::CreditArtists::new(catalog, sources);
    let local_mbids: BTreeSet<_> = catalog
        .artists
        .iter()
        .filter_map(|artist| artist.mbid.as_deref())
        .map(crate::musicbrainz::id_key)
        .collect();
    collect(catalog, sources, |mbid| {
        !local_mbids.contains(&crate::musicbrainz::id_key(mbid)) && artists.exact(mbid).is_none()
    })
}

/// Read the trusted credits of one external identity independently of local
/// artists, which may carry conflicting claims to the same MBID.
pub fn sourced_by_mbid(
    catalog: &Catalog,
    sources: &Sources,
    mbid: &str,
) -> Option<SourcedContributor> {
    collect(catalog, sources, |id| crate::musicbrainz::same_id(id, mbid)).pop()
}

fn collect(
    catalog: &Catalog,
    sources: &Sources,
    include: impl Fn(&str) -> bool,
) -> Vec<SourcedContributor> {
    let mut grouped: BTreeMap<String, Builder> = BTreeMap::new();
    for link in sources
        .credit_links(catalog)
        .into_iter()
        .filter(|link| link.trusted && !link.excluded)
    {
        let mbid = link.credit.artist_mbid.trim();
        if mbid.is_empty() || !include(mbid) {
            continue;
        }
        let name = link.credit.artist_name.trim();
        let builder = grouped
            .entry(crate::musicbrainz::id_key(mbid).into_owned())
            .or_insert_with(|| Builder {
                mbid: mbid.to_string(),
                name: name.to_string(),
                fetched_at: link.fetched_at,
                names: BTreeSet::new(),
                recording_ids: BTreeSet::new(),
                release_ids: BTreeSet::new(),
                work_mbids: BTreeMap::new(),
            });
        if mbid < builder.mbid.as_str() {
            builder.mbid = mbid.to_string();
        }
        if !name.is_empty() {
            builder.names.insert(name.to_string());
            if builder.name.is_empty()
                || link.fetched_at > builder.fetched_at
                || (link.fetched_at == builder.fetched_at && name < builder.name.as_str())
            {
                builder.name = name.to_string();
                builder.fetched_at = link.fetched_at;
            }
        }
        if let Some(credited_as) = link.credit.credited_as.as_deref()
            && !credited_as.trim().is_empty()
        {
            builder.names.insert(credited_as.trim().to_string());
        }
        builder
            .recording_ids
            .extend(link.applicable_recording_ids.iter().copied());
        if let Some(work) = &link.work {
            builder
                .work_mbids
                .entry(crate::musicbrainz::id_key(&work.mbid).into_owned())
                .and_modify(|held| {
                    if work.mbid.as_str() < held.as_str() {
                        held.clone_from(&work.mbid);
                    }
                })
                .or_insert_with(|| work.mbid.clone());
        }
    }
    for link in sources
        .edition_credit_links(catalog)
        .into_iter()
        .filter(|link| link.trusted && !link.excluded)
    {
        let mbid = link.credit.artist_mbid.trim();
        if mbid.is_empty() || !include(mbid) {
            continue;
        }
        let name = link.credit.artist_name.trim();
        let builder = grouped
            .entry(crate::musicbrainz::id_key(mbid).into_owned())
            .or_insert_with(|| Builder {
                mbid: mbid.to_string(),
                name: name.to_string(),
                fetched_at: link.fetched_at,
                names: BTreeSet::new(),
                recording_ids: BTreeSet::new(),
                release_ids: BTreeSet::new(),
                work_mbids: BTreeMap::new(),
            });
        if mbid < builder.mbid.as_str() {
            builder.mbid = mbid.to_string();
        }
        if !name.is_empty() {
            builder.names.insert(name.to_string());
            if builder.name.is_empty()
                || link.fetched_at > builder.fetched_at
                || (link.fetched_at == builder.fetched_at && name < builder.name.as_str())
            {
                builder.name = name.to_string();
                builder.fetched_at = link.fetched_at;
            }
        }
        if let Some(credited_as) = link.credit.credited_as.as_deref()
            && !credited_as.trim().is_empty()
        {
            builder.names.insert(credited_as.trim().to_string());
        }
        builder.release_ids.insert(link.release_id);
    }
    grouped
        .into_values()
        .map(|builder| SourcedContributor {
            name: if builder.name.is_empty() {
                builder.mbid.clone()
            } else {
                builder.name
            },
            mbid: builder.mbid,
            names: builder.names.into_iter().collect(),
            recording_ids: builder.recording_ids.into_iter().collect(),
            release_ids: builder.release_ids.into_iter().collect(),
            work_mbids: builder.work_mbids.into_values().collect(),
        })
        .collect()
}

/// Match a sourced contributor by canonical or credited-as spelling.
/// Callers that select by MusicBrainz identity compare [`SourcedContributor::mbid`] directly.
pub fn matches_name(contributor: &SourcedContributor, query: &str, exact: bool) -> bool {
    let Some(wanted) = text::SearchText::new(query) else {
        return false;
    };
    contributor.names.iter().any(|name| {
        if exact {
            wanted.matches_exactly(name)
        } else {
            wanted.occurs_in(name)
        }
    })
}

#[cfg(test)]
#[path = "contributors_tests.rs"]
mod tests;
