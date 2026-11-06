//! Resolve sourced credits to existing catalogue artists without creating or merging identities.
use std::collections::{BTreeMap, BTreeSet};

use aede_core::model::{Catalog, Credit, Id};
use aede_core::musicbrainz::valid_id;
use aede_core::sources::{CreditLink, Facts, MUSICBRAINZ, ReviewDecision, Sources};
use aede_core::text::normalize;

pub(super) struct CreditArtists<'a> {
    catalog: &'a Catalog,
    by_mbid: BTreeMap<String, BTreeSet<Id>>,
    identified: BTreeSet<Id>,
    rejected: BTreeMap<Id, BTreeSet<String>>,
}

impl<'a> CreditArtists<'a> {
    pub(super) fn new(catalog: &'a Catalog, sources: &Sources) -> Self {
        let mut index = Self {
            catalog,
            by_mbid: BTreeMap::new(),
            identified: BTreeSet::new(),
            rejected: BTreeMap::new(),
        };
        for artist in &catalog.artists {
            if let Some(mbid) = artist.mbid.as_deref().filter(|mbid| valid_id(mbid)) {
                index.insert(artist.id, mbid);
            }
        }
        for claim in &sources.records {
            if claim.source != MUSICBRAINZ || !matches!(claim.facts, Facts::Artist(_)) {
                continue;
            }
            let Some(mbid) = claim.source_id.as_deref().filter(|mbid| valid_id(mbid)) else {
                continue;
            };
            let Some(artist) = claim
                .entity()
                .resolve(catalog)
                .and_then(|id| catalog.artist(id))
            else {
                continue;
            };
            if sources
                .review_for(claim)
                .is_some_and(|review| review.decision == ReviewDecision::Rejected)
            {
                index
                    .rejected
                    .entry(artist.id)
                    .or_default()
                    .insert(mbid.into());
            }
            if artist
                .mbid
                .as_deref()
                .is_none_or(|held| held == mbid || claim.musicbrainz_lookup_alias() == Some(held))
                && sources.is_trusted(catalog, claim)
            {
                index.insert(artist.id, mbid);
            }
        }
        index
    }

    fn insert(&mut self, artist: Id, mbid: &str) {
        self.by_mbid.entry(mbid.into()).or_default().insert(artist);
        self.identified.insert(artist);
    }

    pub(super) fn exact(&self, mbid: &str) -> Option<Id> {
        let artists = self.by_mbid.get(mbid)?;
        if artists.len() == 1 {
            artists.first().copied()
        } else {
            None
        }
    }

    pub(super) fn known(&self, mbid: &str) -> bool {
        self.by_mbid.contains_key(mbid)
    }

    /// An otherwise unbound name may match an existing credit in this exact
    /// placement/edition, using the same role and a unique name or initial.
    /// This is a display link only: it is never stored as a catalogue alias.
    pub(super) fn contextual<'b>(
        &self,
        local: impl Iterator<Item = &'b Credit>,
        external: impl Iterator<Item = &'b CreditLink> + Clone,
    ) -> BTreeMap<String, Id> {
        let mut proposals = BTreeMap::<String, BTreeSet<Id>>::new();
        let mut ambiguous = BTreeSet::new();
        for credit in local {
            let Some(artist) = self.catalog.artist(credit.artist_id) else {
                continue;
            };
            if self.identified.contains(&artist.id) || artist.mbid.is_some() {
                continue;
            }
            let local_names = [
                artist.name.as_str(),
                credit.credited_as.as_deref().unwrap_or(""),
            ];
            let matching: BTreeSet<_> = external
                .clone()
                .filter(|sourced| {
                    same_role(&credit.role, &sourced.role)
                        && valid_id(&sourced.artist_mbid)
                        && local_names.iter().any(|name| {
                            same_name(name, &sourced.artist_name)
                                || sourced
                                    .credited_as
                                    .as_deref()
                                    .is_some_and(|alias| same_name(name, alias))
                        })
                })
                .map(|sourced| sourced.artist_mbid.as_str())
                .collect();
            if matching.len() > 1 {
                ambiguous.extend(matching);
            } else if let Some(&mbid) = matching.first()
                && !self.by_mbid.contains_key(mbid)
                && !self
                    .rejected
                    .get(&artist.id)
                    .is_some_and(|ids| ids.contains(mbid))
            {
                proposals.entry(mbid.into()).or_default().insert(artist.id);
            }
        }
        proposals
            .into_iter()
            .filter_map(|(mbid, artists)| {
                if artists.len() != 1 || ambiguous.contains(mbid.as_str()) {
                    return None;
                }
                Some((mbid, *artists.first()?))
            })
            .collect()
    }
}

fn same_role(local: &str, sourced: &str) -> bool {
    local == sourced
        || (sourced == "writer" && matches!(local, "composer" | "lyricist"))
        || (local == "writer" && matches!(sourced, "composer" | "lyricist"))
}

fn same_name(local: &str, sourced: &str) -> bool {
    let (local, sourced) = (normalize(local), normalize(sourced));
    if local.is_empty() {
        return false;
    }
    if local == sourced {
        return true;
    }
    local
        .split_once(' ')
        .zip(sourced.split_once(' '))
        .is_some_and(|((initial, local_rest), (first, sourced_rest))| {
            initial.chars().count() == 1 && first.starts_with(initial) && local_rest == sourced_rest
        })
}
