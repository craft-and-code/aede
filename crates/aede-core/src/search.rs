//! Literal, owner-scoped cross-kind search over the canonical catalogue/query evaluator.
use crate::{
    model::{EntityKind, Id},
    query::{self, Context, Field, Query, Scope, Term, Test},
    text,
    user::UserData,
};
use std::collections::BTreeSet;

mod music;
mod related;
pub use music::{MusicalMatch, musical};
pub use related::{Related, related};

/// Stable catalogue identities; paging and transport remain adapter responsibilities.
#[derive(Default)]
pub struct Matches {
    /// Artists matching their canonical name, sort name or aliases.
    pub artists: Vec<Id>,
    /// Editions matching their title or at least one matching track.
    pub albums: Vec<Id>,
    /// Tracks matched by the shared graph/query rules.
    pub tracks: Vec<Id>,
    /// Matching private collection indexes belonging only to the requested owner.
    pub collections: Vec<usize>,
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;

/// Which musical results should contribute tracks to a collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CollectionScope {
    /// Include all matching tracks, complete matching albums and artists' albums.
    All,
    /// Include All plus local tracks linked to matching canonical musical entities.
    Music,
    /// Include the complete local albums of each matching principal artist.
    Artists,
    /// Include every track in each matching album.
    Albums,
    /// Include only matching tracks.
    Tracks,
    /// Include local tracks of identified matching compositions and their movements.
    Works,
    /// Include local occurrences of matching recorded performances.
    Recordings,
    /// Include all local editions of matching release groups.
    #[serde(rename = "release_groups")]
    ReleaseGroups,
}

/// Retain the result set as a dynamic rule, using the same catalogue matcher.
pub fn collection_expression(value: &str, scope: CollectionScope) -> Option<String> {
    (!value.trim().is_empty()).then(|| {
        format!(
            "browse-v1:{}",
            serde_json::json!({
                "view":"search", "result":scope, "mode":"none", "years":[0,9999],
                "alphabet":[0,26], "includeUnknownYear":true, "query":value
            })
        )
    })
}

pub(crate) fn collection_tracks(
    context: &Context<'_>,
    value: &str,
    scope: CollectionScope,
) -> Vec<Id> {
    if scope == CollectionScope::Music {
        let mut seen = BTreeSet::new();
        return [
            CollectionScope::All,
            CollectionScope::Works,
            CollectionScope::Recordings,
            CollectionScope::ReleaseGroups,
        ]
        .into_iter()
        .flat_map(|scope| collection_tracks(context, value, scope))
        .filter(|id| seen.insert(*id))
        .collect();
    }
    if matches!(
        scope,
        CollectionScope::Works | CollectionScope::Recordings | CollectionScope::ReleaseGroups
    ) {
        return musical(context, value, scope)
            .into_iter()
            .flat_map(|row| row.track_ids)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
    }
    let matches = catalogue(context, value);
    if scope == CollectionScope::Tracks {
        return matches.tracks;
    }
    let mut editions = BTreeSet::new();
    if matches!(scope, CollectionScope::All | CollectionScope::Albums) {
        editions.extend(matches.albums);
    }
    if matches!(scope, CollectionScope::All | CollectionScope::Artists) {
        let artists: BTreeSet<_> = matches.artists.into_iter().collect();
        editions.extend(
            context
                .catalog
                .releases
                .iter()
                .filter(|release| {
                    release
                        .album_artist_id
                        .is_some_and(|id| artists.contains(&id))
                })
                .map(|release| release.id),
        );
    }
    let mut seen = BTreeSet::new();
    editions
        .into_iter()
        .filter_map(|id| context.catalog.release(id))
        .flat_map(|release| release.track_ids.iter().copied())
        .chain(
            matches
                .tracks
                .into_iter()
                .filter(|_| scope == CollectionScope::All),
        )
        .filter(|id| seen.insert(*id))
        .collect()
}

/// Search text is literal, including query-language punctuation; this never parses a rule or fetches data.
pub fn catalogue(context: &Context<'_>, value: &str) -> Matches {
    let Some(search) = text::SearchText::new(value) else {
        return Matches::default();
    };
    let needle = search.needle();
    let fields = [
        Field::Anything,
        Field::Genre,
        Field::Label,
        Field::Work,
        Field::Comment,
        Field::Tag(Scope::Track),
        Field::Tag(Scope::Album),
        Field::Tag(Scope::Artist),
        Field::Note(Scope::Track),
        Field::Note(Scope::Album),
        Field::Note(Scope::Artist),
    ];

    let query = Query::Or(
        fields
            .into_iter()
            .map(|field| {
                Query::Term(Term {
                    field,
                    test: Test::Contains(value.to_owned()),
                })
            })
            .collect(),
    );
    let mut tracks = query::run(&query, context);
    let catalog = context.catalog;
    let has = |name: &str| search.name_key(name).contains(needle);
    let mut artists: Vec<_> = catalog
        .artists
        .iter()
        .filter(|a| {
            has(&a.name)
                || has(&a.sort_name)
                || a.aliases.iter().any(|alias| has(alias))
                || context
                    .artist_display
                    .get(&a.id)
                    .is_some_and(|(sort, aliases)| {
                        has(sort) || aliases.iter().any(|alias| has(alias))
                    })
        })
        .map(|a| a.id)
        .collect();
    let releases: BTreeSet<_> = tracks
        .iter()
        .filter_map(|id| catalog.track(*id)?.release_id)
        .collect();
    let mut albums: Vec<_> = catalog
        .releases
        .iter()
        .filter(|r| has(&r.title) || releases.contains(&r.id))
        .map(|r| r.id)
        .collect();
    let key = |kind: EntityKind, id: Id| -> (Rank, String, Id) {
        let title = match kind {
            EntityKind::Artist => catalog.artist(id).map(|a| a.name.as_str()),
            EntityKind::Release => catalog.release(id).map(|a| a.title.as_str()),
            _ => catalog.track(id).map(|a| a.title.as_str()),
        }
        .unwrap_or("");
        let name = search.name_key(title);
        (rank(&name, needle), name.into_owned(), id)
    };
    artists.sort_by_cached_key(|id| key(EntityKind::Artist, *id));
    albums.sort_by_cached_key(|id| key(EntityKind::Release, *id));
    tracks.sort_by_cached_key(|id| key(EntityKind::Track, *id));
    Matches {
        artists,
        albums,
        tracks,
        collections: matching_collections(context.data, context.owner, &search),
    }
}

/// How well a displayed name answers the search. An album found only through one of its
/// tracks must not precede an album that carries the searched words in its own title.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Exact,
    Start,
    Word,
    Inside,
    Elsewhere,
}

fn rank(name: &str, needle: &str) -> Rank {
    if name == needle {
        Rank::Exact
    } else if name.starts_with(needle) {
        Rank::Start
    } else if name.contains(&format!(" {needle}")) {
        Rank::Word
    } else if name.contains(needle) {
        Rank::Inside
    } else {
        Rank::Elsewhere
    }
}

/// Rank an owner's saved collection names without inspecting music or sources.
pub fn collections(data: &UserData, owner: &str, value: &str) -> Vec<usize> {
    text::SearchText::new(value).map_or_else(Vec::new, |search| {
        matching_collections(data, owner, &search)
    })
}

fn matching_collections(data: &UserData, owner: &str, search: &text::SearchText<'_>) -> Vec<usize> {
    let needle = search.needle();
    let mut collections: Vec<_> = data
        .collections
        .iter()
        .enumerate()
        .filter(|(_, row)| row.owner == owner && search.name_key(&row.name).contains(needle))
        .map(|(index, _)| index)
        .collect();
    collections.sort_by_cached_key(|index| {
        let row = &data.collections[*index];
        let name = search.name_key(&row.name);
        (name != needle, name.into_owned(), row.id.clone())
    });
    collections
}
