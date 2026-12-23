//! Missing studio albums are derived from trusted discographies, never catalog entities.
use crate::model::{Artist, Catalog, EntityKind, Id};
use crate::musicbrainz::{id_key, same_id};
use crate::sources::{self, Facts, KnownRelease, SourceRecord};
use crate::text;
use crate::user::EntityRef;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

/// One record credited to an artist that this catalog does not hold.
pub struct Absent<'a> {
    /// The artist, as the catalog spells them.
    pub artist: String,
    /// Why this row is not normally on the report, and `None` when it is.
    ///
    /// Two quite different reasons, in one field because they answer one
    /// question — *why am I not being shown this* — and because a record can
    /// be both: a live album the reader also set aside. The words for the
    /// first are MusicBrainz's own; see [`KnownRelease::stated_type`].
    pub held_back: Option<String>,
    /// `true` when the reader set this one aside and asked to see it anyway.
    pub set_aside: bool,
    /// Which artist, for a caller asking about one rather than about all.
    pub artist_id: crate::model::Id,
    /// The record MusicBrainz credits to them.
    pub known: &'a KnownRelease,
}

/// The selected complete MusicBrainz snapshot for each eligible artist.
pub(crate) fn discographies<'a>(
    catalog: &Catalog,
    held: &'a sources::Sources,
    in_scope: impl Fn(Id) -> bool,
) -> BTreeMap<Id, &'a SourceRecord> {
    let mut current_claims = BTreeMap::new();
    let mut complete = Vec::new();
    for record in &held.records {
        let Facts::Artist(facts) = &record.facts else {
            continue;
        };
        if record.source != sources::MUSICBRAINZ {
            continue;
        }
        let Some(artist) = record
            .entity()
            .resolve(catalog)
            .and_then(|id| catalog.artist(id))
        else {
            continue;
        };
        if !in_scope(artist.id) || !discography_claim_is_trusted(catalog, held, artist, record) {
            continue;
        }
        let current_key = record.key == artist.key;
        if current_key
            && record
                .source_id
                .as_deref()
                .is_some_and(|id| !id.trim().is_empty())
        {
            current_claims.insert(artist.id, record);
        }
        if facts.discography_is_cached() {
            let priority = (
                !current_key,
                Reverse(facts.discography_fetched_at.unwrap_or(record.fetched_at)),
                record.key.as_str(),
            );
            complete.push((artist.id, priority, record));
        }
    }

    let mut selected = BTreeMap::new();
    for (artist, priority, record) in complete {
        // A newly accepted artist can be awaiting its first discography browse.
        // Older keys may fill that gap only for the same provider identity.
        if current_claims.get(&artist).is_some_and(|current| {
            current.key != record.key && !same_artist_identity(current, record)
        }) {
            continue;
        }
        if selected
            .get(&artist)
            .is_none_or(|(current, _)| priority < *current)
        {
            selected.insert(artist, (priority, record));
        }
    }
    selected
        .into_iter()
        .map(|(id, (_, record))| (id, record))
        .collect()
}

fn same_artist_identity(current: &SourceRecord, cached: &SourceRecord) -> bool {
    let (Some(current_id), Some(cached_id)) =
        (current.source_id.as_deref(), cached.source_id.as_deref())
    else {
        return false;
    };
    same_id(current_id, cached_id)
        || current
            .musicbrainz_lookup_alias()
            .is_some_and(|alias| same_id(alias, cached_id))
        || cached
            .musicbrainz_lookup_alias()
            .is_some_and(|alias| same_id(alias, current_id))
}

/// A MusicBrainz artist claim can supply a discography unless that identity
/// was rejected at the artist's current catalogue key.
pub fn discography_claim_is_trusted(
    catalog: &Catalog,
    held: &sources::Sources,
    artist: &Artist,
    record: &SourceRecord,
) -> bool {
    if record.source != sources::MUSICBRAINZ || !held.is_trusted(catalog, record) {
        return false;
    }
    if record.key == artist.key {
        return true;
    }
    let current = EntityRef::new(EntityKind::Artist, &artist.key);
    let rejected =
        |review: &sources::SourceReview| review.decision == sources::ReviewDecision::Rejected;
    let exact_rejection = [
        record.source_id.as_deref(),
        record.musicbrainz_lookup_alias(),
    ]
    .into_iter()
    .flatten()
    .any(|id| {
        held.review_for_identity(&current, sources::MUSICBRAINZ, Some(id))
            .is_some_and(rejected)
    });
    !exact_rejection
        && !held
            .get(&current, sources::MUSICBRAINZ)
            .is_some_and(|claim| {
                same_artist_identity(claim, record) && held.review_for(claim).is_some_and(rejected)
            })
}

/// Whether any principal album artist has a usable complete discography.
pub fn has_browsed_discography(catalog: &Catalog, held: &sources::Sources) -> bool {
    let principal: BTreeSet<_> = catalog
        .releases
        .iter()
        .filter_map(|release| release.album_artist_id)
        .collect();
    !discographies(catalog, held, |id| principal.contains(&id)).is_empty()
}

/// What is credited to your artists and not on your shelf.
///
/// **Derived, never stored.** The comparison happens here, at the moment of
/// reading, so the day an album is added to the library it stops being listed —
/// with nothing to update and nothing to go stale.
///
/// Records already owned are recognised in this order:
///
/// 1. the **release-group identifier** in the tags or the catalog graph,
///    including a trusted exact lookup's verified alias;
/// 2. a **trusted group identification** attached to an existing local release
///    with no tagged group, including its verified aliases. Edition identifiers
///    never establish groups, and conflicting claims cannot choose one;
/// 3. the **title**, when the local group's identity is unknown and the artist's
///    discography names only one group with that title. Symbolic titles retain
///    their literal spellings.
///
/// Two things are held back, and `everything` lifts both.
///
/// Only studio albums are reported — see [`KnownRelease::is_studio_album`] for
/// why a complete discography would be a true and useless answer — and only
/// records the reader has not set aside. Those are the report's two filters,
/// and `--all` is one word for "hold nothing back", so it lifts both and every
/// row that came back this way carries the reason it would not normally be
/// here. **A filter is only honest when the reader can turn it off**: saying
/// what is left out and offering no way to see it is a locked door with a
/// label on it.
pub fn absent<'a>(
    catalog: &Catalog,
    held: &'a sources::Sources,
    aside: &[crate::user::SetAside],
    everything: bool,
) -> Vec<Absent<'a>> {
    let mut out: Vec<Absent<'a>> = Vec::new();
    let key = |id: &str| id_key(id).into_owned();
    let mut ids: BTreeSet<String> = catalog
        .releases
        .iter()
        .filter_map(|release| catalog.local_release_group_mbid(release))
        .map(key)
        .collect();
    let mut identified_groups = BTreeMap::<crate::model::Id, Option<String>>::new();
    let mut verified_aliases = BTreeMap::<crate::model::Id, BTreeSet<String>>::new();
    // A trusted group identity can complete an untagged local album. Tagged
    // groups stay authoritative, with verified redirects on either side of a retag.
    for record in &held.records {
        let Some(sources::MusicBrainzReleaseIdentity::ReleaseGroup(canonical)) =
            record.musicbrainz_release_identity()
        else {
            continue;
        };
        let Some(release) = record
            .entity()
            .resolve(catalog)
            .and_then(|id| catalog.release(id))
        else {
            continue;
        };
        if canonical.trim().is_empty() || !held.is_trusted(catalog, record) {
            continue;
        }
        let local = catalog.local_release_group_mbid(release);
        if local.is_none() {
            let group = key(canonical);
            identified_groups
                .entry(release.id)
                .and_modify(|existing| {
                    // Legacy references can resolve to the same album. Conflicting
                    // identities cannot choose which missing album to suppress.
                    if existing.as_ref() != Some(&group) {
                        *existing = None;
                    }
                })
                .or_insert(Some(group));
            if let Some(alias) = record.musicbrainz_lookup_alias() {
                verified_aliases
                    .entry(release.id)
                    .or_default()
                    .insert(key(alias));
            }
            continue;
        }
        let Some(alias) = record.musicbrainz_lookup_alias() else {
            continue;
        };
        if local.is_some_and(|local| same_id(local, canonical) || same_id(local, alias)) {
            ids.insert(key(canonical));
            ids.insert(key(alias));
        }
    }
    ids.extend(identified_groups.values().flatten().cloned());
    for (release, aliases) in verified_aliases {
        if identified_groups.get(&release).is_some_and(Option::is_some) {
            ids.extend(aliases);
        }
    }
    // A guest or a writer with no principal album has no shelf to compare.
    let mut shelves = BTreeMap::<Id, BTreeSet<String>>::new();
    for release in &catalog.releases {
        let Some(artist_id) = release.album_artist_id else {
            continue;
        };
        let titles = shelves.entry(artist_id).or_default();
        if catalog.local_release_group_mbid(release).is_none()
            && identified_groups
                .get(&release.id)
                .is_none_or(Option::is_none)
            && let Some(title) = text::SearchText::new(&release.title)
        {
            titles.insert(title.into_key());
        }
    }
    let decisions: BTreeSet<_> = aside.iter().map(|row| id_key(&row.release_group)).collect();
    for (artist_id, record) in discographies(catalog, held, |id| shelves.contains_key(&id)) {
        let Facts::Artist(facts) = &record.facts else {
            continue;
        };
        let Some(artist) = catalog.artist(artist_id) else {
            continue;
        };
        let Some(owned_titles) = shelves.get(&artist_id) else {
            continue;
        };
        let mut seen = BTreeSet::new();
        let releases: Vec<_> = facts
            .discography
            .iter()
            .filter_map(|known| {
                let group = id_key(&known.mbid);
                (group.trim().is_empty() || seen.insert(group.clone()))
                    .then(|| (group, known, text::SearchText::new(&known.title)))
            })
            .collect();
        let mut groups_by_title = BTreeMap::<&str, usize>::new();
        for (_, _, title) in &releases {
            if let Some(title) = title {
                *groups_by_title.entry(title.needle()).or_default() += 1;
            }
        }

        for (group, known, title) in &releases {
            // Set aside by hand. Filtered here rather than by dropping it from
            // the layer, because the two are different claims and this program
            // keeps them apart everywhere else: MusicBrainz still says this is
            // an album, and the user still says it is not one they want listed.
            // Deleting the record would lose the first to record the second.
            let put_aside = decisions.contains(group.as_ref());

            // Both reasons, in the order a reader meets them: what it is, then
            // what they decided about it. A record can be both, and naming only
            // one would answer half the question.
            let mut why: Vec<String> = Vec::new();
            if !known.is_studio_album() {
                why.push(known.stated_type());
            }
            if put_aside {
                why.push("set aside".to_string());
            }
            let held_back = (!why.is_empty()).then(|| why.join(", "));
            if held_back.is_some() && !everything {
                continue;
            }

            let have = ids.contains(group.as_ref())
                || title.as_ref().is_some_and(|title| {
                    let key = title.needle();
                    owned_titles.contains(key) && groups_by_title.get(key) == Some(&1)
                });
            if !have {
                out.push(Absent {
                    artist: artist.name.clone(),
                    held_back,
                    set_aside: put_aside,
                    artist_id,
                    known,
                });
            }
        }
    }
    // Oldest first within an artist, so a discography reads as one.
    out.sort_by(|a, b| {
        a.artist
            .cmp(&b.artist)
            .then_with(|| a.known.first_released.cmp(&b.known.first_released))
    });
    out
}

/// How many records one artist has that this shelf does not.
///
/// For a page to say so at the moment somebody is looking at that artist —
/// which is the moment they wonder. `aede missing` was in the help, in the
/// README and in the manual, and still could not be found, because it was
/// named nowhere near the question it answers. The same fault `aede extract`
/// had, and the same fix.
///
/// Derived like everything else here: nothing is stored, so the number falls
/// the day an album is added.
pub fn absent_for(
    catalog: &Catalog,
    held: &sources::Sources,
    aside: &[crate::user::SetAside],
    artist_id: crate::model::Id,
) -> usize {
    absent(catalog, held, aside, false)
        .iter()
        .filter(|record| record.artist_id == artist_id)
        .count()
}

#[cfg(test)]
#[path = "missing_tests.rs"]
mod tests;
