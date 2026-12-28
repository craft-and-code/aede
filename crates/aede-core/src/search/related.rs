//! Results a literal search misses: the same words elsewhere, or a small spelling mistake.
use super::{Context, Id, Matches};
use crate::{query, text};
use std::collections::{BTreeSet, HashMap};

/// Entities to show below the literal results, always labelled as related.
#[derive(Default)]
pub struct Related {
    /// Artists, closest first.
    pub artists: Vec<Id>,
    /// Editions, closest first.
    pub albums: Vec<Id>,
    /// Tracks, closest first.
    pub tracks: Vec<Id>,
}

impl Related {
    fn is_empty(&self) -> bool {
        self.artists.is_empty() && self.albums.is_empty() && self.tracks.is_empty()
    }
}

/// Find entities whose names together hold every word of `value`, in any order.
///
/// Spelling mistakes are tolerated only when neither `literal` nor the words themselves
/// find anything, so a correct search is never diluted by near misses. These results are
/// deliberately kept out of [`Matches`]: saved search collections stay literal.
pub fn related(context: &Context<'_>, value: &str, literal: &Matches) -> Related {
    let key = text::normalize(value);
    let words: Vec<&str> = key.split(' ').filter(|word| !word.is_empty()).collect();
    if words.is_empty() || words.len() > MAX_WORDS {
        return Related::default();
    }
    if words.len() > 1 {
        let found = collect(context, &mut Words::new(&words, false), literal);
        if !found.is_empty() {
            return found;
        }
    }
    let nothing_literal =
        literal.artists.is_empty() && literal.albums.is_empty() && literal.tracks.is_empty();
    if nothing_literal {
        return collect(context, &mut Words::new(&words, true), literal);
    }
    Related::default()
}

/// More words than any title needs; the bound keeps a pasted text from costing a full scan each.
const MAX_WORDS: usize = 12;

struct Words<'a> {
    wanted: &'a [&'a str],
    tolerant: bool,
    /// Distances from one catalogue word to every wanted word: words repeat across a library.
    known: HashMap<String, Vec<Option<usize>>>,
}

impl<'a> Words<'a> {
    fn new(wanted: &'a [&'a str], tolerant: bool) -> Self {
        Self {
            wanted,
            tolerant,
            known: HashMap::new(),
        }
    }

    fn improve(&mut self, best: &mut [Option<usize>], name: &str) {
        for word in text::normalize(name).split(' ') {
            if !self.known.contains_key(word) {
                let row = self
                    .wanted
                    .iter()
                    .map(|wanted| closeness(wanted, word, self.tolerant))
                    .collect();
                self.known.insert(word.to_owned(), row);
            }
            for (best, found) in best.iter_mut().zip(&self.known[word]) {
                if let Some(found) = found {
                    *best = Some(best.map_or(*found, |best| best.min(*found)));
                }
            }
        }
    }

    /// Mistakes needed to find every word, with at least one word in the entity's own names.
    fn score<'n>(
        &mut self,
        own: impl IntoIterator<Item = &'n str>,
        around: impl IntoIterator<Item = &'n str>,
    ) -> Option<usize> {
        let mut best = vec![None; self.wanted.len()];
        for name in own {
            self.improve(&mut best, name);
        }
        if best.iter().all(Option::is_none) {
            return None;
        }
        for name in around {
            self.improve(&mut best, name);
        }
        best.into_iter().sum()
    }
}

fn collect(context: &Context<'_>, words: &mut Words<'_>, literal: &Matches) -> Related {
    let catalog = context.catalog;
    let artist_name = |id: Option<Id>| {
        id.and_then(|id| catalog.artist(id))
            .map(|artist| artist.name.as_str())
    };
    let seen: BTreeSet<_> = literal.artists.iter().copied().collect();
    let artists = catalog.artists.iter().filter(|row| !seen.contains(&row.id));
    let artists = artists.filter_map(|row| {
        let display = context.artist_display.get(&row.id);
        let own = [row.name.as_str(), row.sort_name.as_str()]
            .into_iter()
            .chain(row.aliases.iter().map(String::as_str))
            .chain(display.into_iter().flat_map(|(sort, aliases)| {
                std::iter::once(sort.as_str()).chain(aliases.iter().map(|alias| alias.as_ref()))
            }));
        Some((words.score(own, [])?, row.name.as_str(), row.id))
    });
    let artists = ordered(artists.collect());

    let seen: BTreeSet<_> = literal.albums.iter().copied().collect();
    let albums = catalog
        .releases
        .iter()
        .filter(|row| !seen.contains(&row.id));
    let albums = albums.filter_map(|row| {
        let score = words.score([row.title.as_str()], artist_name(row.album_artist_id))?;
        Some((score, row.title.as_str(), row.id))
    });
    let albums = ordered(albums.collect());

    let seen: BTreeSet<_> = literal.tracks.iter().copied().collect();
    let tracks = catalog.tracks.iter().filter(|row| !seen.contains(&row.id));
    let tracks = tracks.filter_map(|row| {
        let release = row.release_id.and_then(|id| catalog.release(id));
        // Credits are read only for a track whose own title already holds a wanted word.
        words
            .score([row.title.as_str()], [])
            .or_else(|| {
                let credits = query::track_artists(context, row.id);
                let around = credits
                    .iter()
                    .map(String::as_str)
                    .chain(release.map(|release| release.title.as_str()))
                    .chain(release.and_then(|release| artist_name(release.album_artist_id)));
                words.score([row.title.as_str()], around)
            })
            .map(|score| (score, row.title.as_str(), row.id))
    });
    Related {
        artists,
        albums,
        tracks: ordered(tracks.collect()),
    }
}

fn ordered(mut rows: Vec<(usize, &str, Id)>) -> Vec<Id> {
    rows.sort_by_cached_key(|(score, name, id)| (*score, text::normalize(name), *id));
    rows.into_iter().map(|(_, _, id)| id).collect()
}

/// Mistakes between a wanted word and a catalogue word; `None` when they are unrelated.
fn closeness(wanted: &str, word: &str, tolerant: bool) -> Option<usize> {
    if word.starts_with(wanted) {
        return Some(0);
    }
    if !tolerant {
        return None;
    }
    // Short words differ by one letter all the time: “live” and “love” are not a mistake.
    let allowed = match wanted.chars().count() {
        0..=4 => 0,
        5..=7 => 1,
        _ => 2,
    };
    let mistakes = distance(wanted, word, allowed)?;
    (mistakes <= allowed).then_some(mistakes)
}

/// Inserted, missing, wrong and swapped neighbouring letters each count once.
fn distance(a: &str, b: &str, allowed: usize) -> Option<usize> {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > allowed {
        return None;
    }
    let mut before: Vec<usize> = Vec::new();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut current = vec![i];
        for j in 1..=b.len() {
            let mut cost = (previous[j - 1] + usize::from(a[i - 1] != b[j - 1]))
                .min(previous[j] + 1)
                .min(current[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                cost = cost.min(before[j - 2] + 1);
            }
            current.push(cost);
        }
        before = std::mem::replace(&mut previous, current);
    }
    previous.last().copied()
}

#[cfg(test)]
#[path = "related_tests.rs"]
mod tests;
