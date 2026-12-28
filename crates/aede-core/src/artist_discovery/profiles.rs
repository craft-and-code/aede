//! Assemble evidence only from admitted principal editions, never from a preview page.
use super::*;
use crate::credit_artists::CreditArtists;
use crate::model::{CreditAttribute, is_performing_role};
use crate::musicbrainz::{id_key, valid_id};
use crate::sources::{CreditLink, Facts, MUSICBRAINZ, Side};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Person {
    Local(Id),
    External(String),
}

impl Person {
    fn credit(index: &CreditArtists<'_>, source: &str, credit: &CreditLink) -> Option<Self> {
        if source == "manual" && credit.artist_mbid.is_empty() {
            return index.credit(credit).map(Self::Local);
        }
        Self::resolve(index, &credit.artist_mbid)
    }

    fn resolve(index: &CreditArtists<'_>, mbid: &str) -> Option<Self> {
        valid_id(mbid).then(|| {
            index
                .exact(mbid)
                .map_or_else(|| Self::External(id_key(mbid).into_owned()), Self::Local)
        })
    }
}

#[derive(Default)]
pub(super) struct Profile {
    pub albums: BTreeMap<Id, Vec<Id>>,
    pub members: BTreeMap<Person, String>,
    pub credits: BTreeMap<(Person, &'static str), (String, BTreeSet<Id>)>,
    pub genres: BTreeMap<String, String>,
    pub instruments: BTreeSet<String>,
    pub country: Option<String>,
    pub years: BTreeSet<u32>,
    pub labels: BTreeSet<Id>,
}

pub(super) fn usable_name(name: &str) -> bool {
    !name.trim().is_empty()
        && !matches!(
            text::normalize(name).as_str(),
            "not applicable"
                | "unknown"
                | "unknown artist"
                | "various artists"
                | "anonymous"
                | "traditional"
                | "no artist"
                | "uncredited"
                | "none"
                | "artiste inconnu"
                | "artistes divers"
        )
}

impl Profile {
    fn genre(&mut self, value: &str) {
        let key = text::normalize(value);
        if !matches!(
            key.as_str(),
            "" | "unknown" | "other" | "various" | "unclassified"
        ) {
            self.genres
                .entry(key)
                .or_insert_with(|| value.trim().to_owned());
        }
    }

    fn credit(
        &mut self,
        release: Id,
        person: Person,
        name: &str,
        role: &str,
        attributes: &[CreditAttribute],
    ) {
        let role = match role {
            "producer" => "producer",
            "composer" => "composer",
            role if is_performing_role(role) => {
                if matches!(role, "instrument" | "performer") {
                    for attr in attributes {
                        let key = text::normalize(&attr.name);
                        if !matches!(
                            key.as_str(),
                            "" | "original" | "additional" | "guest" | "solo" | "live"
                        ) {
                            self.instruments.insert(key);
                        }
                    }
                }
                "performer"
            }
            _ => return,
        };

        self.credits
            .entry((person, role))
            .or_insert_with(|| (name.to_owned(), BTreeSet::new()))
            .1
            .insert(release);
    }
}

pub(super) fn collect(
    catalog: &Catalog,
    sources: &Sources,
    selection: &AlbumSelection,
) -> BTreeMap<Id, Profile> {
    let mut profiles = BTreeMap::<Id, Profile>::new();
    let mut editions = BTreeMap::new();
    let mut partial = BTreeSet::new();
    let mut placements = BTreeMap::new();
    let mut recordings = BTreeMap::<Id, BTreeSet<Id>>::new();
    for release in &catalog.releases {
        let Some(artist) = release.album_artist_id else {
            continue;
        };
        if release.is_compilation || release.title.trim().is_empty() {
            continue;
        }
        let mut tracks = release.track_ids.clone();
        selection.retain_tracks(catalog, &mut tracks);
        tracks.retain(|&id| {
            catalog.track(id).is_some_and(|t| {
                t.release_id == Some(release.id) && catalog.file(t.file_id).is_some()
            })
        });
        if tracks.is_empty() {
            continue;
        }
        if tracks.len() != release.track_ids.len() {
            partial.insert(release.id);
        }
        for &id in &tracks {
            if let Some(track) = catalog.track(id) {
                placements.insert(id, release.id);
                recordings
                    .entry(track.recording_id)
                    .or_default()
                    .insert(release.id);
            }
        }
        editions.insert(release.id, artist);
        let profile = profiles.entry(artist).or_default();
        profile.albums.insert(release.id, tracks);
        profile.years.extend(release.known_year());
        profile.labels.extend(&release.label_ids);
    }
    for link in &catalog.genre_links {
        let release = match link.entity_kind {
            // The scanner also copies each track genre to its release.
            EntityKind::Release if !partial.contains(&link.entity_id) => link.entity_id,
            EntityKind::Track => match placements.get(&link.entity_id) {
                Some(id) => *id,
                None => continue,
            },
            _ => continue,
        };
        if let Some(p) = editions.get(&release).and_then(|id| profiles.get_mut(id))
            && let Some(g) = catalog.genre(link.genre_id)
        {
            p.genre(&g.name)
        }
    }
    for (id, claim) in crate::places::musicbrainz_artist_claims(catalog, sources) {
        if let Some(p) = profiles.get_mut(&id)
            && let Some(artist) = catalog.artist(id)
            && crate::places::artist_claim_is_trusted(catalog, sources, artist, claim)
            && let Facts::Artist(facts) = &claim.facts
        {
            p.country = facts.country_code.clone().filter(|v| !v.is_empty());
            for genre in &facts.genres {
                p.genre(genre)
            }
        }
    }
    let index = CreditArtists::new(catalog, sources);
    for link in sources.membership_links(catalog) {
        if !link.trusted || link.source != MUSICBRAINZ {
            continue;
        }
        let m = link.membership;
        let (group, person, name) = match m.side {
            Side::Player => {
                let Some(person) = Person::resolve(&index, &m.mbid) else {
                    continue;
                };
                (link.artist_id, person, m.name)
            }
            Side::Group => {
                let Some(group) = link.related_artist_id else {
                    continue;
                };
                let Some(player) = catalog.artist(link.artist_id) else {
                    continue;
                };
                (group, Person::Local(player.id), player.name.clone())
            }
        };
        if matches!(
            m.kind.as_str(),
            "member of band" | "instrumental supporting musician"
        ) && usable_name(&name)
        {
            profiles
                .entry(group)
                .or_default()
                .members
                .insert(person, name);
        }
    }
    let mut add =
        |release: Id, person: Person, name: &str, role: &str, attributes: &[CreditAttribute]| {
            if let Some(&artist) = editions.get(&release)
                && (person != Person::Local(artist) || !matches!(role, "main" | "album"))
                && usable_name(name)
                && let Some(p) = profiles.get_mut(&artist)
            {
                p.credit(release, person, name, role, attributes);
            }
        };
    for credit in &catalog.credits {
        let Some(artist) = catalog.artist(credit.artist_id) else {
            continue;
        };
        let mut apply = |id| {
            add(
                id,
                Person::Local(artist.id),
                &artist.name,
                &credit.role,
                &credit.attributes,
            )
        };
        match credit.entity_kind {
            EntityKind::Track => {
                if let Some(&release) = placements.get(&credit.entity_id) {
                    apply(release)
                }
            }
            EntityKind::Release => apply(credit.entity_id),
            EntityKind::Recording => {
                if let Some(ids) = recordings.get(&credit.entity_id) {
                    for &id in ids {
                        apply(id)
                    }
                }
            }
            _ => {}
        }
    }
    for link in sources.edition_credit_links(catalog) {
        let c = &link.credit;
        if link.trusted
            && !link.excluded
            && let Some(person) = Person::credit(&index, &link.source, c)
        {
            add(
                link.release_id,
                person,
                &c.artist_name,
                &c.role,
                &c.attributes,
            );
        }
    }
    for link in sources.credit_links(catalog) {
        let c = &link.credit;
        if link.trusted
            && !link.excluded
            && let Some(person) = Person::credit(&index, &link.source, c)
        {
            for id in link.applicable_recording_ids.iter() {
                if let Some(ids) = recordings.get(id) {
                    for &release in ids {
                        add(
                            release,
                            person.clone(),
                            &c.artist_name,
                            &c.role,
                            &c.attributes,
                        );
                    }
                }
            }
        }
    }
    profiles
}
