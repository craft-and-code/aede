//! Catalogue list policies shared by Aède and Zénodote.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

/// Cache potentially expensive row measurements. Descending order reverses
/// only the requested column. The secondary key remains ascending on ties.
pub fn sort_rows<T, M: Ord, K: Ord>(
    rows: &mut [T],
    descending: bool,
    key: impl FnMut(&T) -> (M, K),
) {
    if descending {
        let mut key = key;
        rows.sort_by_cached_key(|row| {
            let (metric, name) = key(row);
            (std::cmp::Reverse(metric), name)
        });
    } else {
        rows.sort_by_cached_key(key);
    }
}

/// Local links for a group page or for one edition in that group.
#[derive(Debug)]
pub struct EditionNavigation<Id> {
    /// Distinct members supplied by the catalogue, including the focus if present.
    pub total: usize,
    /// Distinct destinations in ID order, excluding the focus.
    pub ids: Vec<Id>,
}

/// Hosts resolve group membership and visibility before building links.
/// A group page supplies no focus. An absent focus never adds to the count.
pub fn edition_navigation<Id: Ord>(
    members: impl IntoIterator<Item = Id>,
    focus: Option<Id>,
) -> EditionNavigation<Id> {
    let mut ids: Vec<_> = members.into_iter().collect();
    ids.sort_unstable();
    ids.dedup();
    let total = ids.len();
    if let Some(id) = focus {
        ids.retain(|other| other != &id);
    }
    EditionNavigation { total, ids }
}

/// Rarity of each genre among visible people. Each person supplies distinct
/// keys with their original display names, independently of edition counts.
pub struct GenreWeights<'a>(BTreeMap<&'a str, f64>);

impl<'a> GenreWeights<'a> {
    /// Broad categories are domain-specific and contribute less evidence.
    pub fn new(
        profiles: impl IntoIterator<Item = &'a BTreeMap<String, String>>,
        broad: &[&str],
    ) -> Self {
        let mut weights = BTreeMap::new();
        let mut size = 0usize;
        for genres in profiles {
            size += 1;
            for g in genres.keys() {
                *weights.entry(g.as_str()).or_insert(0.) += 1.;
            }
        }
        for (genre, count) in &mut weights {
            *count = (1. + ((size as f64 + 1.) / (*count + 1.)).ln()).powi(2);
            if broad.contains(genre) {
                *count *= 0.2;
            }
        }
        Self(weights)
    }

    /// Strongest shared genre and weighted cosine similarity, with a bounded
    /// specificity bonus. Unknown keys cannot establish a relationship.
    pub fn compare<'b>(
        &self,
        a: &'b BTreeMap<String, String>,
        b: &BTreeMap<String, String>,
    ) -> Option<(&'b str, f64)> {
        let norm = |p: &BTreeMap<String, String>| {
            p.keys()
                .filter_map(|g| self.0.get(g.as_str()))
                .sum::<f64>()
                .sqrt()
        };
        let mut common: Vec<_> = a
            .iter()
            .filter(|(g, _)| b.contains_key(*g))
            .filter_map(|(g, name)| Some((name.as_str(), *self.0.get(g.as_str())?)))
            .collect();
        common.sort_by(|x, y| y.1.total_cmp(&x.1));
        let &(name, weight) = common.first()?;
        let dot = common.iter().map(|(_, w)| w).sum::<f64>();
        Some((name, dot / (norm(a) * norm(b)) * 4. * weight.sqrt().min(2.)))
    }
}

/// At least one release from each profile lies within five years of the other.
pub fn nearby_years(a: &BTreeSet<u32>, b: &BTreeSet<u32>) -> bool {
    a.iter().any(|year| {
        b.range(year.saturating_sub(5)..=year.saturating_add(5))
            .next()
            .is_some()
    })
}

/// A reported area with its original spelling and source associations.
#[derive(Debug)]
pub struct Area<T> {
    /// First name in input order for this group.
    pub name: String,
    /// Search key, with a literal fallback for symbols.
    pub key: String,
    /// Lowercase authority code when one was supplied.
    pub code: Option<String>,
    /// Unambiguous derived short form, distinct from any supplied code or name.
    pub initials: Option<String>,
    /// Input associations in their original order, including repetitions.
    pub members: Vec<T>,
}

/// Group supplied (member, name, optional code) evidence. Hosts decide what
/// sources are trusted. A missing code joins only an unambiguous named group.
pub fn areas<T>(claims: impl IntoIterator<Item = (T, String, Option<String>)>) -> Vec<Area<T>> {
    let mut by_folded_name: BTreeMap<String, Vec<_>> = BTreeMap::new();
    for (id, name, code) in claims {
        // Canonicalise before deciding whether uncoded evidence has a
        // unique destination. The input casing is provider-specific.
        let code = code.map(|code| code.to_ascii_lowercase());
        by_folded_name
            .entry(name.to_lowercase())
            .or_default()
            .push((id, name, code));
    }
    let mut out = Vec::new();
    for members in by_folded_name.into_values() {
        let mut codes = members.iter().filter_map(|(_, _, code)| code.as_ref());
        // A legacy name-only claim can join a coded area if that name has
        // exactly one observed code. It stays separate for homonymous areas.
        let sole_code = codes
            .next()
            .filter(|first| codes.all(|code| code == *first))
            .cloned();
        let mut by_code = BTreeMap::<_, (String, Vec<T>)>::new();
        for (member, name, code) in members {
            by_code
                .entry(code.or_else(|| sole_code.clone()))
                .or_insert_with(|| (name, Vec::new()))
                .1
                .push(member);
        }
        out.extend(by_code.into_iter().filter_map(|(code, (name, members))| {
            let key = aede_query::SearchText::new(&name)?.into_key();
            Some(Area {
                key,
                name,
                code,
                initials: None,
                members,
            })
        }));
    }
    keep_usable_initials(&mut out);
    out
}

/// The initials of a multi-word name: "United Kingdom" → `uk`.
///
/// `None` for a one-word name, where the initial would be a single letter
/// matching half the world.
fn derive_initials(key: &str) -> Option<String> {
    let letters: String = key
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .filter(|letter| letter.is_alphanumeric())
        .collect();
    // Readers enter the uppercase abbreviation shown in the list. Its
    // search key can differ from the concatenated initials (Greek sigma).
    (letters.chars().count() > 1).then(|| aede_query::normalize(&letters.to_uppercase()))
}

// Reserve all codes and full names before deriving any shortcuts. A region
// such as County Antrim must not claim CA if another row has that code.
fn keep_usable_initials<T>(places: &mut [Area<T>]) {
    let codes: BTreeSet<_> = places.iter().filter_map(|p| p.code.clone()).collect();
    let names: BTreeSet<_> = places.iter().map(|p| p.key.clone()).collect();
    let mut derived: BTreeMap<String, usize> = BTreeMap::new();
    for place in places.iter() {
        if let Some(letters) = derive_initials(&place.key) {
            *derived.entry(letters).or_insert(0) += 1;
        }
    }
    for place in places.iter_mut() {
        let Some(letters) = derive_initials(&place.key) else {
            continue;
        };
        let shared = derived.get(&letters).is_some_and(|&n| n > 1);
        if !shared && !codes.contains(&letters) && !names.contains(&letters) {
            place.initials = Some(letters);
        }
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
