//! Where the artists on the shelf are from.
//!
//! # Why this is not a field of the catalog
//!
//! There is no widely used tag for an artist's country. `RELEASECOUNTRY`
//! exists, but it answers a different question — the country a *release* came
//! out in — and answers this one wrongly: an American pressing of a French
//! band is not an American band. So the fact comes from MusicBrainz, which
//! means it lives in the attributed layer and not in the graph.
//!
//! That makes this the first thing in the program a listing can be filtered by
//! that **the catalog does not know**. The consequence is worth stating plainly
//! rather than discovering: a library that has never run `aede fetch` has no
//! countries at all, and every command here says so instead of answering with
//! an empty table that looks like a library of stateless musicians.
//!
//! # The vocabulary is read from the data
//!
//! No table of countries is written down here. What `aede countries` lists is
//! what MusicBrainz actually said about *these* artists, the way
//! `Catalog::roles_in_use` reads the roles from the credits rather than from a
//! fixed list. A country nobody on the shelf is from is not a country this
//! program has an opinion about.
//!
//! The price of that, stated rather than discovered: MusicBrainz answers the
//! **most specific area** it holds for an artist, which is usually a country
//! and is sometimes a county or a city. A reader's shelf produced a row for
//! *County Antrim*. These are the places the source named, and the listing says
//! so; the ISO code is the only thing in the table that an authority assigned,
//! which is why it has a column to itself.
//!
//! # Short forms, and where they are allowed to come from
//!
//! Nobody wants to type "United Kingdom". The temptation is a table of
//! synonyms — UK, GB, Great Britain, Royaume-Uni — and it is a slope with no
//! bottom: whose vernacular, in which language, and who maintains it. So a
//! country is resolved using forms **derived from the
//! source or from the name itself**, never from a list this program invented:
//!
//! 1. the exact **name** or **ISO code**: `united kingdom`, `gb`, `fr`, `us`.
//!    A code reaches all places with that code, including rows named after it;
//! 2. the **initials** of a multi-word name: `uk`, `nz` — computed from the
//!    name, so no country needs to be known about in advance, and offered only
//!    where they name one place on this shelf — see `keep_usable_initials`;
//! 3. any **substring** of the name: `kingdom`, `united`, which may reach
//!    several and says so.
//!
//! `USA` and `Royaume-Uni` are therefore refused, and that is the intended
//! answer rather than a gap: neither is the source's name nor its code, and
//! this program speaks English throughout. The error names `aede countries`,
//! which lists every form that works — because what a screen displays must be
//! what the parser accepts.
//!
//! An unmatched value is an error naming the listing — the same contract
//! `--genre`, `--label` and `--role` already have.

use std::collections::{BTreeMap, BTreeSet};

use std::cmp::Reverse;

use crate::model::{Artist, Catalog, EntityKind, Id, TitleMatch};
use crate::musicbrainz::same_id;
use crate::sources::{self, ArtistFacts, Facts, MUSICBRAINZ, SourceRecord, Sources};
use crate::text;
use crate::user::{EntityRef, ReferenceIndex};

/// The country an artist is from, as the layer holds it.
///
/// `None` covers three quite different things — never fetched, fetched and
/// MusicBrainz has no area, or matched to nobody — and callers that need to
/// tell them apart read the record itself. What they share is that this
/// program cannot say where the artist is from, which is what a filter needs.
pub fn country_of(catalog: &Catalog, held: &Sources, artist: Id) -> Option<String> {
    let entity = EntityRef::of(catalog, EntityKind::Artist, artist)?;
    let record = musicbrainz_artist_claim(catalog, held, &entity)?;
    said_about(catalog, held, artist, record).0
}

/// Normalize a country facet key or a previously saved selection.
/// Two-letter codes use uppercase; area names retain their spelling.
pub fn normalize_browse_key(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || !browse_key_is_readable(value) {
        return None;
    }
    if is_country_code(value) {
        return Some(value.to_ascii_uppercase());
    }
    Some(value.to_owned())
}

/// Shape shared by emitted origin keys and country filter inputs.
pub fn browse_key_is_readable(value: &str) -> bool {
    value.len() <= 256 && !value.chars().any(char::is_control)
}

pub(crate) fn is_country_code(value: &str) -> bool {
    value.len() == 2 && value.bytes().all(|byte| byte.is_ascii_alphabetic())
}

/// Read the area and code from an artist claim. The caller establishes trust.
pub fn artist_origin(facts: &ArtistFacts) -> (Option<&str>, Option<String>) {
    let area = facts
        .area
        .as_deref()
        .map(str::trim)
        .filter(|area| !area.is_empty() && browse_key_is_readable(area));
    let code = facts
        .country_code
        .as_deref()
        .map(str::trim)
        .filter(|code| is_country_code(code))
        .map(str::to_ascii_uppercase);
    (area, code)
}

pub(crate) fn browse_key(facts: &ArtistFacts) -> Option<String> {
    let (area, code) = artist_origin(facts);
    code.or_else(|| area.and_then(normalize_browse_key))
}

fn is_musicbrainz_artist(record: &SourceRecord) -> bool {
    record.source == MUSICBRAINZ && matches!(&record.facts, Facts::Artist(_))
}

fn compatible_legacy_claim(artist: &Artist, record: &SourceRecord) -> bool {
    let Some(mbid) = artist.mbid.as_deref() else {
        return false;
    };
    record
        .key
        .strip_prefix("mbid:")
        .is_some_and(|alias| same_id(mbid, alias))
        && (record.matches_source_id(mbid)
            || record
                .musicbrainz_lookup_alias()
                .is_some_and(|alias| same_id(mbid, alias)))
}

/// Pick the current MusicBrainz artist claim, using a proven legacy
/// reference only if no current claim exists. Callers still establish trust.
/// The catalogue must contain all artists that may share a legacy identity.
pub fn musicbrainz_artist_claim<'a>(
    catalog: &Catalog,
    held: &'a Sources,
    requested: &EntityRef,
) -> Option<&'a SourceRecord> {
    if requested.kind != EntityKind::Artist {
        return None;
    }
    let id = requested.resolve(catalog)?;
    let current = EntityRef::of(catalog, EntityKind::Artist, id)?;
    if let Some(record) = held.get(&current, MUSICBRAINZ) {
        return Some(record);
    }
    let artist = catalog.artist(id)?;
    artist.mbid.as_ref()?;
    held.records
        .iter()
        .filter(|record| {
            is_musicbrainz_artist(record)
                && compatible_legacy_claim(artist, record)
                && record.entity().resolve(catalog) == Some(id)
        })
        .min_by_key(|record| (Reverse(record.fetched_at), record.key.as_str()))
}

/// Index the same chosen claims when a caller needs more than one artist.
pub fn musicbrainz_artist_claims<'a>(
    catalog: &Catalog,
    held: &'a Sources,
) -> BTreeMap<Id, &'a SourceRecord> {
    let index = ReferenceIndex::new(catalog, BTreeSet::from([EntityKind::Artist]));
    musicbrainz_artist_claims_with(catalog, held, |key| {
        index.resolve(&EntityRef::new(EntityKind::Artist, key))
    })
}

pub(crate) fn musicbrainz_artist_claims_with<'a>(
    catalog: &Catalog,
    held: &'a Sources,
    resolve_legacy: impl Fn(&str) -> Option<Id>,
) -> BTreeMap<Id, &'a SourceRecord> {
    let keys: BTreeMap<_, _> = catalog
        .artists
        .iter()
        .map(|artist| (artist.key.as_str(), artist.id))
        .collect();
    let mut claims = BTreeMap::new();
    for record in held
        .records
        .iter()
        .filter(|record| is_musicbrainz_artist(record))
    {
        let current = keys.get(record.key.as_str()).copied();
        let id = current.or_else(|| {
            record.key.strip_prefix("mbid:")?;
            let id = resolve_legacy(&record.key)?;
            let artist = catalog.artist(id)?;
            compatible_legacy_claim(artist, record).then_some(id)
        });
        if let Some(id) = id {
            let priority = (
                current.is_none(),
                Reverse(record.fetched_at),
                record.key.as_str(),
            );
            if claims
                .get(&id)
                .is_none_or(|(previous, _)| priority < *previous)
            {
                claims.insert(id, (priority, record));
            }
        }
    }
    claims
        .into_iter()
        .map(|(id, (_, record))| (id, record))
        .collect()
}

/// Whether retained artist claims share an identifier or a verified redirect.
pub fn same_artist_identity(current: &SourceRecord, cached: &SourceRecord) -> bool {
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

/// Check a MusicBrainz artist claim against its own review and any rejection
/// for the same identity at the artist's current catalogue key.
pub fn artist_claim_is_trusted(
    catalog: &Catalog,
    held: &Sources,
    artist: &Artist,
    record: &SourceRecord,
) -> bool {
    record.source == MUSICBRAINZ
        && held.is_trusted(catalog, record)
        && current_artist_rejection(held, artist, record).is_none()
}

/// A refusal at the current artist key also applies to the same former identity.
pub(crate) fn current_artist_rejection<'a>(
    held: &'a Sources,
    artist: &Artist,
    record: &SourceRecord,
) -> Option<&'a sources::SourceReview> {
    if record.source != MUSICBRAINZ || record.key == artist.key {
        return None;
    }
    let current = EntityRef::new(EntityKind::Artist, &artist.key);
    let rejected =
        |review: &sources::SourceReview| review.decision == sources::ReviewDecision::Rejected;
    [
        record.source_id.as_deref(),
        record.musicbrainz_lookup_alias(),
    ]
    .into_iter()
    .flatten()
    .find_map(|id| {
        held.review_for_identity(&current, MUSICBRAINZ, Some(id))
            .filter(|review| rejected(review))
    })
    .or_else(|| {
        let claim = held.get(&current, MUSICBRAINZ)?;
        if same_artist_identity(claim, record) {
            held.review_for(claim).filter(|review| rejected(review))
        } else {
            None
        }
    })
}

/// The country and its code, as the layer holds them for one artist.
fn said_about(
    catalog: &Catalog,
    held: &Sources,
    artist: Id,
    record: &SourceRecord,
) -> (Option<String>, Option<String>) {
    if !catalog
        .artist(artist)
        .is_some_and(|artist| artist_claim_is_trusted(catalog, held, artist, record))
    {
        return (None, None);
    }
    match &record.facts {
        Facts::Artist(facts) => {
            let (area, code) = artist_origin(facts);
            let name = area.map(str::to_owned).or_else(|| code.clone());
            (name, code)
        }
        _ => (None, None),
    }
}

/// One country, and who on the shelf is from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// As the source spells it: "France", "United Kingdom".
    pub name: String,
    /// Normalised for matching, or literal when the name has only symbols.
    pub key: String,
    /// The ISO code, lowercased, when any record carries one.
    ///
    /// Absent for a place whose artists were all fetched before the code was
    /// kept, and absent for a place MusicBrainz gave no code for. **This is
    /// the only thing here that an authority assigned**, which is why it has a
    /// column of its own: [`Place::initials`] beside it in one column made
    /// `US` — the initials of "United States" — read as an ISO code, and made
    /// a country with no code look like a country with no short form.
    pub code: Option<String>,
    /// The initials of a multi-word name, when they name this place alone.
    ///
    /// Computed by [`countries`] over the whole set rather than from the name
    /// on its own, because whether a short form is *usable* is a property of
    /// the set: `keep_usable_initials` says what disqualifies one.
    pub initials: Option<String>,
    /// The artists from there, in catalog order.
    pub artists: Vec<Id>,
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
    (letters.chars().count() > 1).then_some(letters)
}

impl Place {
    /// Every short form a reader may type for this place. Empty when the name
    /// is the only way in.
    ///
    /// The code first: it is the one an authority assigns. There is no guard
    /// here against the two being the same word — `US` is both the code and the
    /// initials of "United States" — because `keep_usable_initials` has
    /// already dropped initials that repeat their own place's code. Deduplicating
    /// at the point of display would have meant deduplicating at every point of
    /// display, and one of them was going to be forgotten: the table, which
    /// shows the two in separate columns, duly printed `US` twice.
    pub fn short_forms(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(code) = &self.code {
            out.push(code.to_uppercase());
        }
        if let Some(letters) = &self.initials {
            out.push(letters.to_uppercase());
        }
        out
    }
}

/// Every country the layer knows about, most artists first.
///
/// Ties broken by name so that two runs over the same library answer in the
/// same order — a listing that shuffles itself between runs cannot be diffed,
/// and this one is meant to be read twice.
pub fn countries(catalog: &Catalog, held: &Sources) -> Vec<Place> {
    let mut by_folded_name: BTreeMap<String, Vec<_>> = BTreeMap::new();
    for (id, record) in musicbrainz_artist_claims(catalog, held) {
        let (Some(name), code) = said_about(catalog, held, id, record) else {
            continue;
        };
        by_folded_name
            .entry(name.to_lowercase())
            .or_default()
            .push((id, name, code));
    }

    let mut out = Vec::new();
    for artists in by_folded_name.into_values() {
        let mut codes = artists.iter().filter_map(|(_, _, code)| code.as_ref());
        // A legacy name-only claim can join a coded area if that name has
        // exactly one observed code. It stays separate for homonymous areas.
        let sole_code = codes
            .next()
            .filter(|first| codes.all(|code| code == *first))
            .cloned();
        let mut by_code = BTreeMap::<_, (String, Vec<Id>)>::new();
        for (artist, name, code) in artists {
            by_code
                .entry(code.or_else(|| sole_code.clone()))
                .or_insert_with(|| (name, Vec::new()))
                .1
                .push(artist);
        }
        out.extend(by_code.into_iter().filter_map(|(code, (name, artists))| {
            let key = text::SearchText::new(&name)?.into_key();
            Some(Place {
                key,
                name,
                code: code.map(|code| code.to_ascii_lowercase()),
                initials: None,
                artists,
            })
        }));
    }
    keep_usable_initials(&mut out);
    out.sort_by(|a, b| {
        b.artists
            .len()
            .cmp(&a.artists.len())
            .then(a.name.cmp(&b.name))
            .then(a.code.cmp(&b.code))
    });
    out
}

/// Gives each place its initials, but only where they name that place alone.
///
/// **Derived is not the same as usable.** The initials of a name are derived
/// from it and invented by nobody, which is what the rule about short forms
/// asks for — and it is not enough. MusicBrainz answers the most specific area
/// it holds for an artist, so this list is not all countries: a reader's shelf
/// produced a row for *County Antrim*, whose initials are `CA`, in a library
/// that also holds Canadian artists. `--country CA` then meant two things, and
/// the listing showed the collision as though it were a helpful abbreviation.
///
/// So initials are dropped when they would answer for anything else:
///
/// - when **two places** derive the same ones — neither may claim them;
/// - when they match a **full place name**, already an exact selector;
/// - when they are **some other place's ISO code** — the code was assigned by
///   an authority and the initials by this function, and a tie between the two
///   is not a tie;
/// - when they are **this place's own code**, which is not a collision but a
///   repetition: `US` is both, and a reader shown it in a `Code` column and an
///   `Also` column reads two facts where there is one. Dropped here rather than
///   where it is printed, because it was printed in three places and the third
///   forgot.
///
/// A place that loses them keeps its name and its own code; nothing becomes
/// unreachable, only unambiguous. And the collision is a property of *this*
/// library: a shelf with no Canadian artist keeps `CA` for County Antrim,
/// which is correct there and would be wrong to forbid on the strength of a
/// world atlas this program does not hold.
fn keep_usable_initials(places: &mut [Place]) {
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

/// How many of these places carry no ISO code.
///
/// The number behind the one message this listing owes a reader whose codes are
/// all missing: the field is newer than their fetch, and nothing on screen says
/// so — the column is simply empty, which reads as "this program has no codes"
/// rather than "this catalog has not been asked since".
pub fn without_code(places: &[Place]) -> usize {
    places.iter().filter(|p| p.code.is_none()).count()
}

/// Every country a typed value reaches, and how it reached them.
///
/// A full name, code or initials produces [`TitleMatch::Exact`]. An ISO code
/// can match multiple places, since a country and some of its regions can
/// carry the same code. A substring produces [`TitleMatch::Partial`].
pub fn find(places: &[Place], name: &str) -> (Vec<Place>, TitleMatch) {
    let Some(query) = text::SearchText::new(name) else {
        return (Vec::new(), TitleMatch::Exact);
    };
    let key = query.needle();
    let exact: Vec<_> = places
        .iter()
        .filter(|p| {
            p.key == key || p.code.as_deref() == Some(key) || p.initials.as_deref() == Some(key)
        })
        .cloned()
        .collect();
    if !exact.is_empty() || matches!(query, text::SearchText::Literal(_)) {
        return (exact, TitleMatch::Exact);
    }
    (
        places
            .iter()
            .filter(|p| p.key.contains(key))
            .cloned()
            .collect(),
        TitleMatch::Partial,
    )
}

/// How many artists on the shelf have been asked about at all.
///
/// The denominator behind every message here. "No country matches" means one
/// thing in a library that has been fetched and quite another in one that has
/// not, and a reader shown the same sentence for both learns nothing —
/// the same distinction the cover pass had to be taught four times over.
pub fn asked_about(catalog: &Catalog, held: &Sources) -> usize {
    musicbrainz_artist_claims(catalog, held).len()
}

#[cfg(test)]
#[path = "places_tests.rs"]
mod tests;
