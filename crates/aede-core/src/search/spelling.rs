use super::{CollectionScope, Context, Id, Matches};
use aede_query::{Spelling, SpellingScore};
use std::collections::BinaryHeap;

/// Suggest at most 50 visible catalogue names of each requested kind. This
/// never expands artists to discographies or searches personal annotations.
pub fn spelling_matches(context: &Context<'_>, value: &str, scope: CollectionScope) -> Matches {
    let mut result = Matches::default();
    let Some(query) = Spelling::new(value) else {
        return result;
    };
    let catalog = context.catalog;
    if matches!(scope, CollectionScope::All | CollectionScope::Artists) {
        result.artists = ranked(catalog.artists.iter().map(|artist| {
            let display = context.artist_display.get(&artist.id);
            let names = std::iter::once(&artist.name)
                .chain((artist.sort_name != artist.name).then_some(&artist.sort_name))
                .chain(&artist.aliases)
                .chain(
                    display
                        .into_iter()
                        .flat_map(|(sort, aliases)| std::iter::once(sort).chain(aliases)),
                );
            let score = names.filter_map(|name| query.score(name)).min();
            (score, artist.name.as_str(), artist.id)
        }));
    }
    if matches!(scope, CollectionScope::All | CollectionScope::Albums) {
        result.albums = ranked(
            catalog
                .releases
                .iter()
                .map(|album| (query.score(&album.title), album.title.as_str(), album.id)),
        );
    }
    if matches!(scope, CollectionScope::All | CollectionScope::Tracks) {
        result.tracks = ranked(
            catalog
                .tracks
                .iter()
                .map(|track| (query.score(&track.title), track.title.as_str(), track.id)),
        );
    }
    result
}

fn ranked<'a>(names: impl Iterator<Item = (Option<SpellingScore>, &'a str, Id)>) -> Vec<Id> {
    let mut best = BinaryHeap::new();
    for (score, name, id) in names {
        if let Some(score) = score {
            best.push((score, name, id));
            if best.len() > 50 {
                best.pop();
            }
        }
    }
    best.into_sorted_vec()
        .into_iter()
        .map(|(_, _, id)| id)
        .collect()
}
