//! Publication types for owned editions; never inferred from a title, duration or track count.
use crate::model::{Catalog, EntityKind, Id, Release};
use crate::musicbrainz::id_key;
use crate::sources::{Facts, MUSICBRAINZ, Sources};
use std::collections::{BTreeMap, BTreeSet};

/// A derived browsing category, distinct from the original retained type tags and claims.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ReleaseCategory {
    /// A studio album.
    Album,
    /// An extended play.
    Ep,
    /// A single.
    Single,
    /// A live album.
    Live,
    /// A compilation.
    Compilation,
    /// A soundtrack.
    Soundtrack,
    /// A remix publication.
    Remix,
    /// A demo publication.
    Demo,
    /// A broadcast.
    Broadcast,
    /// An explicitly stated other publication type.
    Other,
    /// No supported type, or conflicting primary types.
    Unknown,
}
impl ReleaseCategory {
    /// Parse the public catalogue value without accepting local tag aliases.
    pub fn parse(name: &str) -> Option<Self> {
        use ReleaseCategory::*;
        [
            Album,
            Ep,
            Single,
            Live,
            Compilation,
            Soundtrack,
            Remix,
            Demo,
            Broadcast,
            Other,
            Unknown,
        ]
        .into_iter()
        .find(|category| category.as_str() == name)
    }

    /// Stable public projection value, independent of the interface language.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Album => "album",
            Self::Ep => "ep",
            Self::Single => "single",
            Self::Live => "live",
            Self::Compilation => "compilation",
            Self::Soundtrack => "soundtrack",
            Self::Remix => "remix",
            Self::Demo => "demo",
            Self::Broadcast => "broadcast",
            Self::Other => "other",
            Self::Unknown => "unknown",
        }
    }
}
pub(crate) fn type_tokens(value: &str) -> impl Iterator<Item = &str> {
    value
        .split([';', '/', '\\', ','])
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

fn classify<'a>(
    values: impl IntoIterator<Item = &'a str>,
    compilation: bool,
) -> Option<ReleaseCategory> {
    use ReleaseCategory::*;
    let tokens: BTreeSet<_> = values
        .into_iter()
        .flat_map(type_tokens)
        .map(str::to_ascii_lowercase)
        .collect();
    if tokens.is_empty() && !compilation {
        return None;
    }
    let primary: Vec<_> = ["album", "ep", "single", "broadcast", "other"]
        .into_iter()
        .filter(|value| tokens.contains(*value))
        .collect();
    if primary.len() > 1 {
        return Some(Unknown);
    }
    for (name, category) in [("ep", Ep), ("single", Single)] {
        if tokens.contains(name) {
            return Some(category);
        }
    }
    if compilation || tokens.contains("compilation") {
        return Some(Compilation);
    }
    for (name, category) in [
        ("live", Live),
        ("soundtrack", Soundtrack),
        ("remix", Remix),
        ("demo", Demo),
        ("broadcast", Broadcast),
        ("other", Other),
    ] {
        if tokens.contains(name) {
            return Some(category);
        }
    }
    // An unsupported qualifier cannot establish that an album is a studio album.
    Some(if tokens.len() == 1 && tokens.contains("album") {
        Album
    } else {
        Unknown
    })
}

pub(crate) fn local_type_tags<'a>(
    catalog: &'a Catalog,
    release: &'a Release,
) -> impl Iterator<Item = (&'a str, &'a str)> {
    release
        .track_ids
        .iter()
        .filter_map(|&id| catalog.track(id))
        .filter_map(|track| {
            let file = catalog.file(track.file_id)?;
            // Timed tracks partition one physical programme from the same edition.
            let tags = match catalog.image_entry(track) {
                Some(entry) if !entry.is_timed() => &entry.tags.fields,
                _ => &file.tags,
            };
            Some((tags, file.path.as_str()))
        })
        .flat_map(|(tags, path)| {
            [
                "releasetype",
                "albumtype",
                "musicbrainz_albumtype",
                "musicbrainz_releasetype",
                "release_type",
                "release type",
                "album type",
                "musicbrainz album type",
                "musicbrainz release type",
                "musicbrainzalbumtype",
                "musicbrainzreleasetype",
                "musicbrainz_release_type",
            ]
            .into_iter()
            .filter_map(|key| tags.get(key))
            .flatten()
            .map(move |value| (value.as_str(), path))
        })
        .filter(|(value, _)| type_tokens(value).next().is_some())
}

type Claims<K = Id> = BTreeMap<K, (u64, BTreeSet<ReleaseCategory>)>;
fn claim<K: Ord>(claims: &mut Claims<K>, key: K, fetched: u64, category: Option<ReleaseCategory>) {
    let entry = claims
        .entry(key)
        .or_insert_with(|| (fetched, BTreeSet::new()));
    if fetched > entry.0 {
        *entry = (fetched, BTreeSet::new());
    }
    if fetched == entry.0 {
        entry.1.extend(category);
    }
}

fn latest_typed_claims(sources: Claims<(Id, &str)>) -> Claims {
    let mut latest = Claims::new();
    for ((id, _), (fetched, categories)) in sources {
        // A typeless update supersedes earlier claims from its own source only.
        for category in categories {
            claim(&mut latest, id, fetched, Some(category));
        }
    }
    latest
}

/// Index selected owned edition categories once, using local tags before trusted cached source evidence.
/// Exact release-group matches may supply a cached artist-discography type. Missing publications,
/// rejected identities and title-only guesses never become owned catalogue rows.
pub fn categories_for_releases(
    catalog: &Catalog,
    sources: &Sources,
    ids: &[Id],
) -> BTreeMap<Id, ReleaseCategory> {
    let releases: Vec<_> = ids.iter().filter_map(|id| catalog.release(*id)).collect();
    let selected: BTreeSet<_> = releases.iter().map(|release| release.id).collect();
    let artists: BTreeSet<_> = releases
        .iter()
        .filter_map(|release| release.album_artist_id)
        .collect();
    let mut direct = Claims::new();
    let mut groups = Claims::new();
    let mut editions = BTreeMap::<_, Vec<_>>::new();
    for release in &releases {
        if let Some(group) = catalog.local_release_group_mbid(release) {
            editions.entry(id_key(group)).or_default().push(release);
        }
    }
    let discographies = if editions.is_empty() {
        BTreeMap::new()
    } else {
        crate::missing::discographies(catalog, sources, |id| artists.contains(&id))
    };
    for (id, record) in sources.edition_sources(catalog).iter() {
        let Facts::Release(facts) = &record.facts else {
            continue;
        };
        if !selected.contains(&id) || !sources.is_trusted(catalog, record) {
            continue;
        }
        if let Some(category) = classify(
            facts
                .primary_type
                .iter()
                .map(String::as_str)
                .chain(facts.secondary_types.iter().map(String::as_str)),
            false,
        ) {
            claim(&mut direct, id, record.fetched_at, Some(category));
        }
    }
    for record in &sources.records {
        let Facts::Artist(facts) = &record.facts else {
            continue;
        };
        let entity = record.entity();
        if editions.is_empty() || entity.kind != EntityKind::Artist {
            continue;
        }
        let Some(artist) = entity.resolve(catalog).filter(|id| artists.contains(id)) else {
            continue;
        };
        let trusted = if record.source == MUSICBRAINZ {
            discographies
                .get(&artist)
                .is_some_and(|selected| std::ptr::eq(*selected, record))
        } else {
            sources.is_trusted(catalog, record)
        };
        if !trusted {
            continue;
        }
        let fetched_at = facts.discography_fetched_at.unwrap_or(record.fetched_at);
        for known in &facts.discography {
            let group = id_key(&known.mbid);
            for release in editions.get(group.as_ref()).into_iter().flatten() {
                if release.album_artist_id == Some(artist) {
                    claim(
                        &mut groups,
                        (release.id, record.source.as_str()),
                        fetched_at,
                        classify(
                            known
                                .primary_type
                                .iter()
                                .map(String::as_str)
                                .chain(known.secondary_types.iter().map(String::as_str)),
                            false,
                        ),
                    );
                }
            }
        }
    }
    let groups = latest_typed_claims(groups);
    releases
        .into_iter()
        .map(|release| {
            let mut local = local_type_tags(catalog, release)
                .map(|(value, _)| value)
                .peekable();
            let category = if local.peek().is_some() || release.is_compilation {
                classify(local, release.is_compilation).unwrap_or(ReleaseCategory::Unknown)
            } else {
                direct
                    .get(&release.id)
                    .or_else(|| groups.get(&release.id))
                    .filter(|(_, categories)| categories.len() == 1)
                    .and_then(|(_, categories)| categories.first().copied())
                    .unwrap_or(ReleaseCategory::Unknown)
            };
            (release.id, category)
        })
        .collect()
}

#[cfg(test)]
#[path = "release_types_tests.rs"]
mod tests;
