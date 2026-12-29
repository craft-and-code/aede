//! Explainable, account-scoped artist suggestions. Never fetch or decode during a read.
use crate::model::{Catalog, EntityKind, Id};
use crate::sources::Sources;
use crate::text;
use crate::user::{AlbumSelection, EntityRef};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
mod profiles;
mod sound;
use profiles::{Person, Profile};

/// Machine-readable reason with a display value (never a translated sentence).
#[derive(Serialize, Debug)]
pub struct Reason {
    /// Relationship or similarity criterion.
    pub kind: &'static str,
    /// Contributor name, style, instrument or other evidence.
    pub detail: String,
}

/// One principal artist and a representative visible edition.
#[derive(Serialize, Debug)]
pub struct Suggestion {
    /// Internal adapter lookup, never a public identifier.
    #[serde(skip)]
    pub id: Id,
    /// Stable artist token.
    pub reference: String,
    /// Local display name.
    pub name: String,
    /// Edition index for the artwork adapter.
    #[serde(skip)]
    pub release_id: Id,
    /// Album token.
    pub release: String,
    /// Local album title.
    pub title: String,
    /// Tagged year if known.
    pub year: Option<u32>,
    /// Principal editions with at least one admitted track.
    pub album_count: usize,
    /// Ordered, distinct supporting evidence.
    pub reasons: Vec<Reason>,
}

/// Two disjoint suggestions lists for a local artist.
#[derive(Serialize, Debug, Default)]
pub struct Discovery {
    /// Shared musicians or credits.
    pub linked: Vec<Suggestion>,
    /// Musical proximity, not a relationship assertion.
    pub similar: Vec<Suggestion>,
}
impl Discovery {
    /// Same response envelope for command-line clients as for account HTTP.
    pub fn json(&self, reference: &str) -> String {
        serde_json::json!({"reference":reference,"linked":self.linked,"similar":self.similar})
            .to_string()
    }
}

#[derive(Default)]
struct Rank {
    score: f64,
    reasons: Vec<Reason>,
    editions: BTreeMap<Id, u32>,
}
impl Rank {
    fn reason(&mut self, kind: &'static str, detail: &str, points: f64) {
        if self
            .reasons
            .iter()
            .any(|r| r.kind == kind && r.detail.eq_ignore_ascii_case(detail))
        {
            return;
        }
        self.score += points;
        if self.reasons.len() < 3 {
            self.reasons.push(Reason {
                kind,
                detail: detail.into(),
            })
        }
    }
    fn prefer(&mut self, editions: &BTreeSet<Id>) {
        for &id in editions {
            *self.editions.entry(id).or_default() += 1;
        }
    }
}

fn links(seed: Id, a: &Profile, other: Id, b: &Profile, collaborators: &BTreeSet<Id>) -> Rank {
    let mut rank = Rank::default();
    let mut seen = BTreeSet::new();
    if collaborators.contains(&other) {
        rank.reason("collaboration", "", 5.);
    }
    for (person, name) in &a.members {
        if b.members.contains_key(person) || person == &Person::Local(other) {
            rank.reason("musician", name, 6.);
            seen.insert(person);
        }
    }
    if let Some(name) = b.members.get(&Person::Local(seed)) {
        rank.reason("musician", name, 6.);
    }
    for ((person, role), (name, albums)) in &b.credits {
        let performer = *role == "performer";
        if a.credits.contains_key(&(person.clone(), *role))
            || (performer && (a.members.contains_key(person) || person == &Person::Local(seed)))
        {
            rank.prefer(albums);
            if seen.insert(person) {
                rank.reason(role, name, if performer { 4. } else { 1. });
            }
        }
    }
    for ((person, role), (name, _)) in &a.credits {
        if *role == "performer"
            && (b.members.contains_key(person) || person == &Person::Local(other))
            && seen.insert(person)
        {
            rank.reason("performer", name, 4.);
        }
    }
    rank
}

fn similarity(a: &Profile, b: &Profile, weights: &BTreeMap<&str, f64>) -> Rank {
    let mut rank = Rank::default();
    let norm = |p: &Profile| {
        p.genres
            .keys()
            .map(|g| weights[g.as_str()])
            .sum::<f64>()
            .sqrt()
    };
    let mut common: Vec<_> = a
        .genres
        .keys()
        .filter(|g| b.genres.contains_key(*g))
        .collect();
    common.sort_by(|x, y| weights[y.as_str()].total_cmp(&weights[x.as_str()]));
    if let Some(first) = common.first() {
        let dot = common.iter().map(|g| weights[g.as_str()]).sum::<f64>();
        let specificity = weights[first.as_str()].sqrt().min(2.);
        rank.reason(
            "genre",
            &a.genres[*first],
            dot / (norm(a) * norm(b)) * 4. * specificity,
        );
    }
    if let Some(instrument) = a.instruments.intersection(&b.instruments).next() {
        rank.reason("instrument", instrument, 1.);
    }
    if rank.score == 0. {
        return rank;
    }
    if a.years.iter().any(|year| {
        b.years
            .range(year.saturating_sub(5)..=year.saturating_add(5))
            .next()
            .is_some()
    }) {
        rank.reason("period", "", 0.5);
    }
    if let Some(country) = &a.country
        && b.country.as_ref() == Some(country)
    {
        rank.reason("country", country, 0.4);
    }
    if !a.labels.is_disjoint(&b.labels) {
        rank.reason("label", "", 0.2);
    }
    rank
}

/// Rank against the visible catalogue only. A shared role is never inferred from a name.
/// Optional acoustic evidence reranks a bounded shortlist of metadata neighbours.
pub fn discover(
    catalog: &Catalog,
    sources: &Sources,
    selection: &AlbumSelection,
    seed: Id,
    root: &Path,
    limit: usize,
) -> Discovery {
    if limit == 0 || catalog.artist(seed).is_none() {
        return Discovery::default();
    }
    let profiles = profiles::collect(catalog, sources, selection);
    let empty = Profile::default();
    let origin = profiles.get(&seed).unwrap_or(&empty);
    let neighbours = catalog.neighbours_of_artist(seed);
    let collaborators = catalog
        .shared_track_previews(seed, neighbours.iter().map(|(a, _, _)| a.id), usize::MAX)
        .into_iter()
        .filter_map(|(id, mut tracks)| {
            selection.retain_tracks(catalog, &mut tracks);
            (!tracks.is_empty()).then_some(id)
        })
        .collect();
    let mut weights = BTreeMap::new();
    for p in profiles.values() {
        for g in p.genres.keys() {
            *weights.entry(g.as_str()).or_insert(0.) += 1.;
        }
    }
    for (genre, count) in &mut weights {
        *count = (1. + ((profiles.len() as f64 + 1.) / (*count + 1.)).ln()).powi(2);
        if matches!(
            *genre,
            "metal" | "rock" | "pop" | "electronic" | "classical" | "jazz"
        ) {
            *count *= 0.2
        }
    }
    let mut linked = Vec::new();
    let mut similar = Vec::new();
    for (&id, p) in &profiles {
        if id == seed || p.albums.is_empty() {
            continue;
        }
        let Some(artist) = catalog.artist(id) else {
            continue;
        };
        if !profiles::usable_name(&artist.name) {
            continue;
        }
        let link = links(seed, origin, id, p, &collaborators);
        if link.score > 0. {
            linked.push((artist, link));
        } else {
            let rank = similarity(origin, p, &weights);
            if rank.score > 0. {
                similar.push((artist, rank));
            }
        }
    }
    type Candidate<'a> = (&'a crate::model::Artist, Rank);
    let order = |(a, x): &Candidate<'_>, (b, y): &Candidate<'_>| {
        y.score
            .total_cmp(&x.score)
            .then_with(|| a.key.cmp(&b.key))
            .then(a.id.cmp(&b.id))
    };
    linked.sort_by(order);
    similar.sort_by(order);
    if !similar.is_empty()
        && let Some(base) = sound::sample(catalog, origin, root)
    {
        for (artist, rank) in similar.iter_mut().take(32) {
            if let Some(sample) = sound::sample(catalog, &profiles[&artist.id], root)
                && base.near(&sample)
            {
                rank.score += 3.;
                rank.reasons.insert(
                    1,
                    Reason {
                        kind: "sound",
                        detail: String::new(),
                    },
                );
                rank.reasons.truncate(3);
            }
        }
        similar.sort_by(order);
    }
    let candidates: Vec<_> = linked
        .iter()
        .take(limit)
        .chain(similar.iter().take(limit))
        .flat_map(|(artist, _)| profiles[&artist.id].albums.keys().copied())
        .collect();
    let categories = crate::release_types::categories_for_releases(catalog, sources, &candidates);
    let cards = |rows: Vec<Candidate<'_>>| {
        rows.into_iter()
            .take(limit)
            .filter_map(|(artist, rank)| {
                let albums = &profiles[&artist.id].albums;
                let release = albums
                    .keys()
                    .filter_map(|&id| catalog.release(id))
                    .max_by_key(|r| {
                        (
                            rank.editions.get(&r.id).copied().unwrap_or_default(),
                            categories.get(&r.id)
                                == Some(&crate::release_types::ReleaseCategory::Album),
                            categories.get(&r.id)
                                != Some(&crate::release_types::ReleaseCategory::Single),
                            r.cover_path.is_some() || catalog.embedded_cover_track(r).is_some(),
                            r.known_year(),
                            std::cmp::Reverse(&r.key),
                            std::cmp::Reverse(r.id),
                        )
                    })?;
                Some(Suggestion {
                    id: artist.id,
                    release_id: release.id,
                    reference: EntityRef::of(catalog, EntityKind::Artist, artist.id)?.to_token(),
                    name: artist.name.clone(),
                    release: EntityRef::of(catalog, EntityKind::Release, release.id)?.to_token(),
                    title: release.title.clone(),
                    year: release.known_year(),
                    album_count: albums.len(),
                    reasons: rank.reasons,
                })
            })
            .collect()
    };
    Discovery {
        linked: cards(linked),
        similar: cards(similar),
    }
}

#[cfg(test)]
#[path = "artist_discovery_tests.rs"]
mod tests;
