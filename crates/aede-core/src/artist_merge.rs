//! Explicit artist filing statements shared by the CLI and administrative clients.
use std::collections::{HashMap, HashSet};

use crate::{
    model::{Artist, Catalog},
    text,
    user::{self, SameArtist, UserData},
};
/// The statement is applied by the next scan, never by rewriting audio tags.
pub struct Change {
    /// Normalized spelling that gives way.
    pub from: String,
    /// Normalized destination.
    pub to: String,
    /// Previous destination, if a statement existed.
    pub previous: Option<String>,
    /// Whether the store needs publication.
    pub changed: bool,
    /// Names not yet present in the catalogue.
    pub missing: Vec<String>,
}

pub(crate) fn filing_key(spelling: &str) -> Option<String> {
    text::SearchText::new(spelling).map(text::SearchText::into_key)
}

fn canonical_key<'a>(spelling: &'a str, artist: Option<&'a Artist>) -> &'a str {
    artist.map_or(spelling, |artist| artist.key.as_str())
}

/// Exact canonical names take precedence over unambiguous aliases. Conflicting MBIDs are refused.
pub fn set(
    catalog: &Catalog,
    data: &mut UserData,
    spelling: &str,
    filed_as: &str,
) -> Result<Change, String> {
    let (Some(from), Some(to)) = (filing_key(spelling), filing_key(filed_as)) else {
        return Err("an empty spelling names nobody".into());
    };
    if from == to {
        return Err(format!(
            "\"{spelling}\" and \"{filed_as}\" are already one name here — \
             the shelf matches on {from}"
        ));
    }

    // Both sides are looked up, and neither has to exist. A spelling the shelf
    // has never held is not a mistake: it is what a merge stated *before* the
    // folder holding it is scanned looks like, and refusing it would make the
    // order of two commands matter for no reason. What is worth saying is which
    // of the two the shelf does not know, so a typo is visible at once.
    let known = |key: &str| {
        if let Some(artist) = catalog.artists.iter().find(|a| a.key == key) {
            return Ok(Some(artist));
        }
        let mut matched = catalog
            .artists
            .iter()
            .filter(|artist| artist.aliases.iter().any(|alias| alias == key));
        let found = matched.next();
        if matched.next().is_some() {
            return Err(format!(
                "artist spelling \"{key}\" is ambiguous; name its exact canonical spelling"
            ));
        }
        Ok(found)
    };
    let (left, right) = (known(&from)?, known(&to)?);

    // Include rules waiting for a scan. An unknown spelling can otherwise
    // bridge two identified artists across consecutive edits.
    let mut links = HashMap::<_, Vec<_>>::new();
    for rule in data
        .same_artist
        .iter()
        .filter(|rule| rule.owner == user::LOCAL_USER && rule.spelling != from)
    {
        let a = canonical_key(&rule.spelling, known(&rule.spelling).ok().flatten());
        let b = canonical_key(&rule.filed_as, known(&rule.filed_as).ok().flatten());
        links.entry(a).or_default().push(b);
        links.entry(b).or_default().push(a);
    }
    let mut pending = vec![canonical_key(&to, right), canonical_key(&from, left)];
    let mut visited = HashSet::new();
    let mut identified = None;
    while let Some(key) = pending.pop() {
        if !visited.insert(key) {
            continue;
        }
        if let Some(artist) = known(key)?
            && let Some(id) = artist.mbid.as_deref()
        {
            if let Some((previous, previous_id)) = identified
                && !crate::musicbrainz::same_id(previous_id, id)
            {
                return Err(format!(
                    "MusicBrainz says these are two people, so they were not merged:\n\
                     \t{previous} · musicbrainz {previous_id}\n\
                     \t{} · musicbrainz {id}\n\
                     If that is wrong, it is wrong at the source — correcting it there \
                     fixes it for everybody, and a later fetch brings the correction back.",
                    artist.name
                ));
            }
            identified = Some((artist.name.as_str(), id));
        }
        if let Some(neighbors) = links.get(key) {
            pending.extend(neighbors.iter().copied());
        }
    }

    let missing = [(&from, left), (&to, right)]
        .into_iter()
        .filter(|(_, artist)| artist.is_none())
        .map(|(name, _)| name.clone())
        .collect();
    let previous = data
        .same_artist
        .iter()
        .find(|row| row.owner == user::LOCAL_USER && row.spelling == from)
        .map(|row| row.filed_as.clone());
    let changed = previous.as_ref() != Some(&to);
    if changed {
        data.same_artist
            .retain(|row| row.owner != user::LOCAL_USER || row.spelling != from);
        data.same_artist.push(SameArtist {
            owner: user::LOCAL_USER.into(),
            spelling: from.clone(),
            filed_as: to.clone(),
            created_at: crate::clock::now_seconds(),
        });
    }
    Ok(Change {
        from,
        to,
        previous,
        changed,
        missing,
    })
}

/// Local rules the current catalogue has yet to reflect. A destination chain
/// must reach the current canonical spelling. A cycle has no preferred end.
pub fn pending_scan<'a>(catalog: &Catalog, data: &'a UserData) -> HashSet<&'a str> {
    let mut names = HashMap::new();
    for artist in &catalog.artists {
        for alias in &artist.aliases {
            names
                .entry(alias.as_str())
                .and_modify(|id| {
                    if *id != Some(artist.id) {
                        *id = None;
                    }
                })
                .or_insert(Some(artist.id));
        }
    }
    // As with editing, a canonical key takes precedence over an alias.
    names.extend(catalog.artists.iter().map(|a| (a.key.as_str(), Some(a.id))));
    let local: HashMap<_, _> = data
        .same_artist
        .iter()
        .filter(|rule| rule.owner == user::LOCAL_USER)
        .map(|rule| (rule.spelling.as_str(), rule.filed_as.as_str()))
        .collect();
    let reflected = |spelling: &str, mut destination: &'a str| {
        let Some(artist) = names
            .get(spelling)
            .copied()
            .flatten()
            .and_then(|id| catalog.artist(id))
        else {
            return false;
        };
        let mut visited = HashSet::new();
        loop {
            if names.get(destination).copied().flatten() != Some(artist.id) {
                return false;
            }
            if !visited.insert(destination) {
                return true;
            }
            let Some(&next) = local.get(destination) else {
                return destination == artist.key.as_str();
            };
            destination = next;
        }
    };
    local
        .iter()
        .filter_map(|(&from, &to)| (!reflected(from, to)).then_some(from))
        .collect()
}

/// Remove one exact legacy installation statement; another owner's choices remain untouched.
pub fn remove(data: &mut UserData, spelling: &str) -> bool {
    let Some(wanted) = filing_key(spelling) else {
        return false;
    };
    let before = data.same_artist.len();
    data.same_artist
        .retain(|row| row.owner != user::LOCAL_USER || row.spelling != wanted);
    data.same_artist.len() != before
}

#[cfg(test)]
#[path = "artist_merge_tests.rs"]
mod tests;
