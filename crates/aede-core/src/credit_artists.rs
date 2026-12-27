//! Resolve sourced credits to existing catalogue artists without creating or merging identities.
use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Catalog, Credit, EntityKind, Id};
use crate::musicbrainz::{id_key, same_id, valid_id};
use crate::sources::{CreditLink, Facts, MUSICBRAINZ, ReviewDecision, Sources};
use crate::text::normalize;

/// Derived exact artist destinations and conservative display-only credit links.
pub struct CreditArtists<'a> {
    catalog: &'a Catalog,
    by_mbid: BTreeMap<String, BTreeSet<Id>>,
    identified: BTreeSet<Id>,
    rejected: BTreeMap<Id, BTreeSet<String>>,
}

impl<'a> CreditArtists<'a> {
    /// Index local identities and trusted, verified MusicBrainz continuations once.
    pub fn new(catalog: &'a Catalog, sources: &Sources) -> Self {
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
        // A retained refusal also constrains weak links before its receipt exists.
        let mut decisions = BTreeSet::new();
        for review in &sources.reviews {
            if review.source != MUSICBRAINZ || review.entity.kind != EntityKind::Artist {
                continue;
            }
            let Some(mbid) = review.source_id.as_deref().filter(|id| valid_id(id)) else {
                continue;
            };
            if !decisions.insert((review.entity.clone(), id_key(mbid).into_owned()))
                || review.decision != ReviewDecision::Rejected
            {
                continue;
            }
            if let Some(artist) = review.entity.resolve(catalog) {
                index
                    .rejected
                    .entry(artist)
                    .or_default()
                    .insert(id_key(mbid).into_owned());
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
            if artist.mbid.as_deref().is_none_or(|held| {
                same_id(held, mbid)
                    || claim
                        .musicbrainz_lookup_alias()
                        .is_some_and(|alias| same_id(alias, held))
            }) && crate::places::artist_claim_is_trusted(catalog, sources, artist, claim)
            {
                index.insert(artist.id, mbid);
                if let Some(alias) = claim.musicbrainz_lookup_alias() {
                    index.insert(artist.id, alias);
                }
            }
        }
        index
    }

    fn insert(&mut self, artist: Id, mbid: &str) {
        self.by_mbid
            .entry(id_key(mbid).into_owned())
            .or_default()
            .insert(artist);
        self.identified.insert(artist);
    }

    /// Resolve a MusicBrainz identity only when exactly one local artist claims it.
    pub fn exact(&self, mbid: &str) -> Option<Id> {
        let artists = self.by_mbid.get(id_key(mbid).as_ref())?;
        if artists.len() == 1 {
            artists.first().copied()
        } else {
            None
        }
    }

    /// Resolve a member by exact identity, with literal lookup for legacy IDs.
    pub fn member(&self, mbid: &str) -> Option<Id> {
        if mbid.trim().is_empty() {
            return None;
        }
        if valid_id(mbid) {
            return self.exact(mbid);
        }
        let mut matches = self
            .catalog
            .artists
            .iter()
            .filter(|artist| artist.mbid.as_deref() == Some(mbid));
        let first = matches.next()?.id;
        matches.next().is_none().then_some(first)
    }

    /// Resolve an exact credited identity or the graph's explicit named manual endpoint.
    pub fn credit(&self, credit: &CreditLink) -> Option<Id> {
        if !valid_id(&credit.artist_mbid) {
            crate::graph::credit_artist_reference(self.catalog, credit).resolve(self.catalog)
        } else {
            self.exact(&credit.artist_mbid)
        }
    }

    /// An otherwise unbound name may match an existing credit in this exact
    /// placement/edition, using the same role and a unique name or initial.
    /// This is a display link only: it is never stored as a catalogue alias.
    pub fn contextual<'b>(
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
            let rejected = self.rejected.get(&artist.id);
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
                .filter_map(|sourced| {
                    let mbid = id_key(&sourced.artist_mbid);
                    rejected
                        .is_none_or(|ids| !ids.contains(mbid.as_ref()))
                        .then(|| mbid.into_owned())
                })
                .collect();
            if matching.len() > 1 {
                ambiguous.extend(matching);
            } else if let Some(mbid) = matching.first()
                && !self.by_mbid.contains_key(mbid)
            {
                proposals.entry(mbid.clone()).or_default().insert(artist.id);
            }
        }
        let mut identities_by_artist = BTreeMap::<Id, BTreeSet<&str>>::new();
        for (mbid, artists) in &proposals {
            for artist in artists {
                identities_by_artist
                    .entry(*artist)
                    .or_default()
                    .insert(mbid);
            }
        }
        for identities in identities_by_artist
            .into_values()
            .filter(|ids| ids.len() > 1)
        {
            ambiguous.extend(identities.into_iter().map(str::to_owned));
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

#[cfg(test)]
#[path = "credit_artists_tests.rs"]
mod tests;
