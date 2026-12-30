//! Tests for [`super`], split out of `places.rs`.
//!
//! Built on a real catalog and a real layer rather than on hand-made structs:
//! the whole point of this module is that it reaches across the two, and a
//! test that skipped one of them would prove nothing about the crossing.

use super::*;
use crate::model::builder::{ScannedFile, build};
use crate::sources::{ArtistFacts, Confidence, SourceRecord, Sources};
use crate::tags::RawTags;

/// A catalog of one track per artist named.
fn library(artists: &[&str]) -> Catalog {
    let files = artists
        .iter()
        .enumerate()
        .map(|(n, name)| {
            let mut tags = RawTags::default();
            tags.insert("artist", *name);
            tags.insert("albumartist", *name);
            tags.insert("album", "An album");
            tags.insert("title", "A track");
            ScannedFile {
                path: format!("/music/{name}/01.flac"),
                size: n as u64 + 1,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    build(files, vec!["/music".to_string()], 1, &[])
}

/// Files a country against an artist, the way a fetch would.
fn says(held: &mut Sources, catalog: &Catalog, name: &str, area: Option<&str>) {
    says_with_code(held, catalog, name, area, None)
}

/// The same, with the ISO code the source states beside the name.
fn says_with_code(
    held: &mut Sources,
    catalog: &Catalog,
    name: &str,
    area: Option<&str>,
    code: Option<&str>,
) {
    let artist = catalog
        .artists
        .iter()
        .find(|a| a.name == name)
        .expect("an artist by that name");
    let entity = EntityRef::of(catalog, EntityKind::Artist, artist.id).expect("a reference");
    held.set(SourceRecord {
        key: entity.key,
        source: crate::sources::MUSICBRAINZ.to_string(),
        source_id: None,
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            area: area.map(str::to_string),
            country_code: code.map(str::to_string),
            ..Default::default()
        }),
    });
}

#[test]
fn a_country_is_read_out_of_the_layer_and_not_out_of_the_catalog() {
    let catalog = library(&["Air", "Miles Davis"]);
    let mut held = Sources::default();
    says(&mut held, &catalog, "Air", Some("France"));

    let air = catalog
        .artists
        .iter()
        .find(|a| a.name == "Air")
        .expect("Air");
    let miles = catalog
        .artists
        .iter()
        .find(|a| a.name == "Miles Davis")
        .expect("Miles");
    assert_eq!(
        country_of(&catalog, &held, air.id),
        Some("France".to_string())
    );
    assert_eq!(
        country_of(&catalog, &held, miles.id),
        None,
        "nobody asked about him, and that is not the same as being from nowhere"
    );
}

#[test]
fn an_empty_area_is_a_silence_and_not_a_country() {
    // MusicBrainz answers with the field present and blank often enough that
    // a library would otherwise grow a country whose name is nothing at all,
    // sitting in the listing under an empty row.
    let catalog = library(&["Air"]);
    let mut held = Sources::default();
    says(&mut held, &catalog, "Air", Some("   "));
    let air = catalog
        .artists
        .iter()
        .find(|a| a.name == "Air")
        .expect("Air");
    assert_eq!(country_of(&catalog, &held, air.id), None);
    assert!(countries(&catalog, &held).is_empty());
}

#[test]
fn browse_origin_keys_respect_the_country_filter_input_bounds() {
    let oversized = "é".repeat(129);
    for rejected in ["County\nAntrim", oversized.as_str()] {
        let facts = ArtistFacts {
            area: Some(rejected.into()),
            ..Default::default()
        };
        assert_eq!(browse_key(&facts), None);
    }
    let facts = ArtistFacts {
        country_code: Some(" C\nA ".into()),
        area: Some(" County Antrim ".into()),
        ..Default::default()
    };
    assert_eq!(browse_key(&facts).as_deref(), Some("County Antrim"));
}

#[test]
fn malformed_origin_codes_do_not_mask_areas_or_create_country_rows() {
    let catalogue = library(&["Named", "No area", "Invalid area", "Code only"]);
    let mut held = Sources::default();
    says_with_code(&mut held, &catalogue, "Named", Some("France"), Some("FRA"));
    says_with_code(&mut held, &catalogue, "No area", None, Some("1A"));
    says_with_code(
        &mut held,
        &catalogue,
        "Invalid area",
        Some("Bad\narea"),
        Some(" fr "),
    );
    says_with_code(&mut held, &catalogue, "Code only", None, Some(" gb "));

    let named = ArtistFacts {
        area: Some("France".into()),
        country_code: Some("FRA".into()),
        ..Default::default()
    };
    assert_eq!(browse_key(&named).as_deref(), Some("France"));

    let rows = crate::stats::country_buckets(&catalogue, &held);
    let rows: Vec<_> = rows
        .iter()
        .map(|row| (row.label.as_str(), row.count))
        .collect();
    assert_eq!(rows, [("FR", 1), ("France", 1), ("GB", 1)]);
}

#[test]
fn a_legacy_origin_requires_a_proven_local_identity_and_yields_to_the_current_key() {
    let mbid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let canonical = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let mut catalog = library(&["Air", "Miles Davis"]);
    let artist = catalog
        .artists
        .iter_mut()
        .find(|artist| artist.name == "Air")
        .unwrap();
    artist.mbid = Some(mbid.into());
    let id = artist.id;
    let mut held = Sources::default();
    says(&mut held, &catalog, "Air", Some("France"));
    let mut legacy = held.records.pop().unwrap();
    legacy.key = format!("mbid:{}", mbid.to_ascii_uppercase());
    legacy.source_id = Some(canonical.into());
    held.set(legacy.clone());
    held.set_review(crate::sources::SourceReview {
        entity: legacy.entity(),
        source: legacy.source.clone(),
        source_id: legacy.source_id.clone(),
        decision: crate::sources::ReviewDecision::Accepted,
        reviewed_at: 2,
    });
    assert_eq!(country_of(&catalog, &held, id), None);

    let Facts::Artist(facts) = &mut legacy.facts else {
        unreachable!();
    };
    facts.lookup_mbid = Some(mbid.into());
    held.set(legacy);
    assert_eq!(country_of(&catalog, &held, id).as_deref(), Some("France"));
    assert_eq!(asked_about(&catalog, &held), 1);
    assert_eq!(countries(&catalog, &held)[0].artists, [id]);

    let mut ambiguous = catalog.clone();
    ambiguous
        .artists
        .iter_mut()
        .find(|artist| artist.id != id)
        .unwrap()
        .mbid = Some(mbid.into());
    assert_eq!(country_of(&ambiguous, &held, id), None);
    assert_eq!(asked_about(&ambiguous, &held), 0);

    says(&mut held, &catalog, "Air", None);
    assert_eq!(country_of(&catalog, &held, id), None);
    assert_eq!(asked_about(&catalog, &held), 1);
    assert!(countries(&catalog, &held).is_empty());
}

#[test]
fn the_listing_is_ranked_and_ties_are_broken_the_same_way_twice() {
    // A listing that shuffles itself between two runs over an unchanged
    // library cannot be diffed, and this one is meant to be read twice.
    let catalog = library(&["Air", "Daft Punk", "Miles Davis", "Portishead"]);
    let mut held = Sources::default();
    says(&mut held, &catalog, "Air", Some("France"));
    says(&mut held, &catalog, "Daft Punk", Some("France"));
    says(&mut held, &catalog, "Miles Davis", Some("United States"));
    says(&mut held, &catalog, "Portishead", Some("United Kingdom"));

    let found = countries(&catalog, &held);
    assert_eq!(
        found.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        vec!["France", "United Kingdom", "United States"],
        "two artists first, then the ones with one apiece in name order"
    );
    assert_eq!(found[0].artists.len(), 2);
    assert_eq!(countries(&catalog, &held), found, "and again, identically");
}

#[test]
fn a_name_matches_exactly_before_it_matches_partly() {
    let catalog = library(&["Air", "Miles Davis", "Portishead"]);
    let mut held = Sources::default();
    says(&mut held, &catalog, "Air", Some("France"));
    says(&mut held, &catalog, "Miles Davis", Some("United States"));
    says(&mut held, &catalog, "Portishead", Some("United Kingdom"));
    let all = countries(&catalog, &held);

    let (exact, how) = find(&all, "France");
    assert_eq!(how, TitleMatch::Exact);
    assert_eq!(exact.len(), 1);

    // Case and accents go through `normalize`, like every other facet.
    assert_eq!(find(&all, "  fRaNce ").0.len(), 1);

    // One word, two countries — and the caller is told it was a partial match
    // so the answer can say so rather than pretend one was asked for.
    let (partial, how) = find(&all, "united");
    assert_eq!(how, TitleMatch::Partial);
    assert_eq!(partial.len(), 2);

    assert!(find(&all, "Belgium").0.is_empty());
    assert!(find(&all, "").0.is_empty());
}

#[test]
fn how_many_artists_were_asked_about_is_a_different_count_from_how_many_answered() {
    // The denominator behind every message: "no country matches" means one
    // thing in a library that has been fetched and quite another in one that
    // has not.
    let catalog = library(&["Air", "Miles Davis", "Portishead"]);
    let mut held = Sources::default();
    says(&mut held, &catalog, "Air", Some("France"));
    // Asked, and MusicBrainz had no area for him.
    says(&mut held, &catalog, "Miles Davis", None);

    assert_eq!(asked_about(&catalog, &held), 2);
    assert_eq!(countries(&catalog, &held).len(), 1);
    assert_eq!(
        asked_about(&catalog, &Sources::default()),
        0,
        "a library that has never fetched has no countries and no question asked"
    );
}

#[test]
fn areas_with_only_punctuation_can_be_selected_by_their_literal_name() {
    let catalog = library(&["First artist", "Second artist", "Third artist"]);
    let mut held = Sources::default();
    says(&mut held, &catalog, "First artist", Some("!!!"));
    says(&mut held, &catalog, "Second artist", Some("???"));
    says(&mut held, &catalog, "Third artist", Some("! !"));
    let places = countries(&catalog, &held);
    assert_eq!(places.len(), 3);

    let (found, how) = find(&places, " !!! ");
    assert_eq!(how, TitleMatch::Exact);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "!!!");
    assert!(find(&places, "!!").0.is_empty());
    assert!(find(&places, "!").0.is_empty());
    assert!(find(&places, "  ").0.is_empty());
}

#[test]
fn a_short_form_is_derived_and_never_invented() {
    // The whole design decision. A table of synonyms — UK, GB, Great Britain,
    // Royaume-Uni — is a slope with no bottom: whose vernacular, in which
    // language, maintained by whom. So every short form here comes from the
    // source's own code or from the name itself.
    let catalog = library(&["Air", "Portishead", "Miles Davis"]);
    let mut held = Sources::default();
    says_with_code(&mut held, &catalog, "Air", Some("France"), Some("FR"));
    says_with_code(
        &mut held,
        &catalog,
        "Portishead",
        Some("United Kingdom"),
        Some("GB"),
    );
    says_with_code(
        &mut held,
        &catalog,
        "Miles Davis",
        Some("United States"),
        Some("US"),
    );
    let all = countries(&catalog, &held);

    let uk = all
        .iter()
        .find(|p| p.name == "United Kingdom")
        .expect("the United Kingdom");
    assert_eq!(uk.initials.as_deref(), Some("uk"));
    assert_eq!(uk.code.as_deref(), Some("gb"));
    assert_eq!(
        uk.short_forms(),
        vec!["GB".to_string(), "UK".to_string()],
        "the code an authority assigns first, then the initials"
    );

    // A one-word country has no initials: a single letter would match half
    // the world, so France is reachable by its code and its name alone.
    let france = all.iter().find(|p| p.name == "France").expect("France");
    assert_eq!(france.initials, None);
    assert_eq!(france.short_forms(), vec!["FR".to_string()]);

    // Where the code and the initials are the same word, it is offered once:
    // printing "US US" would look like two different things. Dropped from the
    // place rather than at the point of display, because there are three of
    // those — this list, the table's two columns, and the machine output — and
    // the one that was added last printed it twice.
    let us = all
        .iter()
        .find(|p| p.name == "United States")
        .expect("the United States");
    assert_eq!(us.initials, None, "the code says it already");
    assert_eq!(us.short_forms(), vec!["US".to_string()]);
    assert_eq!(find(&all, "us").0.len(), 1, "and it still answers to it");
}

#[test]
fn a_code_and_a_set_of_initials_are_identifiers_and_not_guesses() {
    let catalog = library(&["Air", "Portishead", "Miles Davis"]);
    let mut held = Sources::default();
    says_with_code(&mut held, &catalog, "Air", Some("France"), Some("FR"));
    says_with_code(
        &mut held,
        &catalog,
        "Portishead",
        Some("United Kingdom"),
        Some("GB"),
    );
    says_with_code(
        &mut held,
        &catalog,
        "Miles Davis",
        Some("United States"),
        Some("US"),
    );
    let all = countries(&catalog, &held);

    for (typed, expected) in [
        ("united kingdom", "United Kingdom"),
        ("GB", "United Kingdom"),
        ("uk", "United Kingdom"),
        ("fr", "France"),
        ("us", "United States"),
    ] {
        let (found, how) = find(&all, typed);
        assert_eq!(found.len(), 1, "\"{typed}\" reaches one country");
        assert_eq!(found[0].name, expected, "typed: {typed}");
        assert_eq!(
            how,
            TitleMatch::Exact,
            "\"{typed}\" names exactly one country, and telling the reader it \
             only partly matched would be false modesty about a certainty"
        );
    }

    // Only the last step widens, and it is reported as what it is.
    let (found, how) = find(&all, "united");
    assert_eq!(found.len(), 2);
    assert_eq!(how, TitleMatch::Partial);

    // Neither the source's name nor its code, and this program speaks English:
    // refused, so that the error can name the listing that does work.
    for refused in ["USA", "Royaume-Uni", "Great Britain", "England"] {
        assert!(find(&all, refused).0.is_empty(), "refused: {refused}");
    }
}

#[test]
fn a_code_only_origin_does_not_hide_named_places_with_the_same_code() {
    let catalog = library(&["Air", "Legacy", "Portishead", "The Beatles"]);
    let mut held = Sources::default();
    says_with_code(&mut held, &catalog, "Air", Some("France"), Some("FR"));
    says(&mut held, &catalog, "Legacy", Some("GB"));
    says_with_code(&mut held, &catalog, "Portishead", None, Some(" gb "));
    says_with_code(
        &mut held,
        &catalog,
        "The Beatles",
        Some("United Kingdom"),
        Some("GB"),
    );
    let all = countries(&catalog, &held);

    let (found, how) = find(&all, " gb ");
    assert_eq!(how, TitleMatch::Exact);
    let names: Vec<_> = found.iter().map(|place| place.name.as_str()).collect();
    assert_eq!(names, ["GB", "United Kingdom"]);
    assert_eq!(found[0].artists.len(), 2);
    assert_eq!(find(&all, "United Kingdom").0, [found[1].clone()]);

    // Older cache files put the code only in the area field. Such a row
    // must still match alongside another area with the explicit code.
    let mut legacy_only = held.clone();
    let portishead = catalog
        .artists
        .iter()
        .find(|artist| artist.name == "Portishead")
        .unwrap();
    legacy_only
        .records
        .retain(|record| record.key != portishead.key);
    let (found, how) = find(&countries(&catalog, &legacy_only), "GB");
    assert_eq!(how, TitleMatch::Exact);
    assert_eq!(found.len(), 2);
}

#[test]
fn case_variants_share_country_buckets_without_combining_conflicting_codes() {
    let catalogue = library(&["First", "Second", "Legacy", "Fourth", "Fifth"]);
    let mut held = Sources::default();
    for (artist, area, code) in [
        ("First", "France", Some("FR")),
        ("Second", "FRANCE", Some("fr")),
        ("Legacy", "france", None),
        ("Fourth", "Springfield", Some("US")),
        ("Fifth", "SPRINGFIELD", Some("CA")),
    ] {
        says_with_code(&mut held, &catalogue, artist, Some(area), code);
    }

    let all = countries(&catalogue, &held);
    let (france, _) = find(&all, "france");
    assert_eq!(france.len(), 1);
    assert_eq!(france[0].code.as_deref(), Some("fr"));
    assert_eq!(france[0].artists.len(), 3);
    let (springfield, _) = find(&all, "springfield");
    assert_eq!(springfield.len(), 2);
    assert!(springfield.iter().all(|area| area.artists.len() == 1));

    let buckets = crate::stats::country_buckets(&catalogue, &held);
    assert_eq!(buckets.len(), 3);
    assert!(buckets[0].label.eq_ignore_ascii_case("France"));
    assert_eq!(buckets[0].count, 3);
    for code in [" (CA)", " (US)"] {
        assert!(buckets.iter().any(|bucket| bucket.label.ends_with(code)));
    }
}

#[test]
fn homonymous_areas_keep_their_own_codes_and_leave_ambiguous_origins_uncoded() {
    let catalog = library(&["US Artist", "CA Artist", "Legacy Artist"]);
    let mut held = Sources::default();
    says_with_code(
        &mut held,
        &catalog,
        "US Artist",
        Some("Springfield"),
        Some("US"),
    );
    says_with_code(
        &mut held,
        &catalog,
        "CA Artist",
        Some("Springfield"),
        Some("CA"),
    );
    says(&mut held, &catalog, "Legacy Artist", Some("Springfield"));

    let all = countries(&catalog, &held);
    let (named, how) = find(&all, "Springfield");
    assert_eq!(how, TitleMatch::Exact);
    assert_eq!(named.len(), 3);
    assert_eq!(named[0].code, None);
    for (selector, artist) in [("US", "US Artist"), ("CA", "CA Artist")] {
        let (found, how) = find(&all, selector);
        assert_eq!(how, TitleMatch::Exact);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].artists.len(), 1);
        assert_eq!(catalog.artist(found[0].artists[0]).unwrap().name, artist);
    }
    let stats = crate::stats::country_buckets(&catalog, &held);
    let rows: Vec<_> = stats
        .iter()
        .map(|bucket| (bucket.label.as_str(), bucket.count))
        .collect();
    assert_eq!(
        rows,
        [
            ("Springfield", 1),
            ("Springfield (CA)", 1),
            ("Springfield (US)", 1)
        ]
    );
}

#[test]
fn initials_cannot_override_a_full_area_name() {
    let catalog = library(&["Legacy Artist", "Snow Patrol"]);
    let mut held = Sources::default();
    says(&mut held, &catalog, "Legacy Artist", Some("CA"));
    says(&mut held, &catalog, "Snow Patrol", Some("County Antrim"));
    let all = countries(&catalog, &held);
    let antrim = all
        .iter()
        .find(|place| place.name == "County Antrim")
        .unwrap();
    assert!(antrim.initials.is_none());
    let (found, how) = find(&all, "CA");
    assert_eq!(how, TitleMatch::Exact);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "CA");
}

#[test]
fn one_artist_fetched_since_the_code_was_kept_gives_the_whole_country_its_code() {
    // The code is a property of the place, not of whoever happened to be
    // asked about first — and a library part-fetched before this field
    // existed is the ordinary case, not an edge one.
    let catalog = library(&["Air", "Daft Punk"]);
    let mut held = Sources::default();
    says(&mut held, &catalog, "Air", Some("France"));
    says_with_code(&mut held, &catalog, "Daft Punk", Some("France"), Some("FR"));

    let all = countries(&catalog, &held);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].code.as_deref(), Some("fr"));
    assert_eq!(find(&all, "fr").0.len(), 1);

    // And with nobody fetched since, the country still works by name — it
    // simply offers no code, which is honest rather than broken.
    let mut older = Sources::default();
    says(&mut older, &catalog, "Air", Some("France"));
    let all = countries(&catalog, &older);
    assert_eq!(all[0].code, None);
    assert!(
        all[0].short_forms().is_empty(),
        "it offers only what it can actually match"
    );
    assert_eq!(find(&all, "france").0.len(), 1);

    // `fr` still reaches France, by the last step rather than the second —
    // and the difference is reported. A code is a certainty; a substring is
    // a widening that happens to land on one country today and may land on
    // two tomorrow.
    let (found, how) = find(&all, "fr");
    assert_eq!(found.len(), 1);
    assert_eq!(how, TitleMatch::Partial, "not offered, merely reached");
}

#[test]
fn initials_are_not_offered_when_they_answer_for_somebody_else() {
    // The fault, from a real shelf. MusicBrainz answers the most specific area
    // it holds, so a Northern Irish artist put **County Antrim** in a list
    // called Countries — and its initials are `CA`, in a library that also
    // holds Canadians. `--country CA` then meant two things, and the listing
    // showed the collision as though it were a helpful abbreviation.
    //
    // Derived is not the same as usable: initials are derived from the name and
    // invented by nobody, which is what the rule about short forms asks for and
    // is not enough on its own.
    let catalog = library(&["Snow Patrol", "Neil Young", "Air"]);
    let mut held = Sources::default();
    says_with_code(
        &mut held,
        &catalog,
        "Snow Patrol",
        Some("County Antrim"),
        None,
    );
    says_with_code(
        &mut held,
        &catalog,
        "Neil Young",
        Some("Canada"),
        Some("CA"),
    );
    says_with_code(&mut held, &catalog, "Air", Some("France"), Some("FR"));

    let all = countries(&catalog, &held);
    let antrim = all
        .iter()
        .find(|p| p.name == "County Antrim")
        .expect("the source said it, so it is listed");
    assert_eq!(
        antrim.initials, None,
        "CA is Canada's code here, and a code an authority assigned beats \
         initials this program worked out"
    );
    assert!(antrim.short_forms().is_empty());

    // Canada keeps its own code, and `CA` names exactly one place again.
    let (found, how) = find(&all, "ca");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "Canada");
    assert_eq!(how, TitleMatch::Exact);

    // The row itself is never dropped: refusing to list what the source said
    // would be this program overruling it, which is the one thing the whole
    // attributed layer exists not to do. It is reachable by its name.
    assert_eq!(find(&all, "county antrim").0.len(), 1);
}

#[test]
fn two_places_deriving_the_same_initials_leave_them_to_neither() {
    // No code involved: the collision is between two derivations, and picking
    // one would be arbitrary in the way `find_releases` refuses to be.
    let catalog = library(&["Air", "Portishead"]);
    let mut held = Sources::default();
    says(&mut held, &catalog, "Air", Some("South Africa"));
    says(&mut held, &catalog, "Portishead", Some("South Australia"));

    let all = countries(&catalog, &held);
    for place in &all {
        assert_eq!(
            place.initials, None,
            "{} may not claim the SA both derive",
            place.name
        );
    }
    // Still reachable by name, and `sa` now widens and says so rather than
    // naming one of the two as though it had been asked for.
    assert_eq!(find(&all, "south africa").0.len(), 1);
    let (found, how) = find(&all, "sa");
    assert!(found.is_empty(), "no longer an identifier: {found:?}");
    assert_eq!(how, TitleMatch::Partial);
}

#[test]
fn a_place_with_no_code_is_counted_so_the_listing_can_say_why() {
    // An empty column reads as "this program has no codes". The truth is "this
    // catalog has not been asked since the code was kept", and only one of the
    // two has a next step — so the number behind the message is derived here
    // rather than eyeballed from the table.
    let catalog = library(&["Air", "Neil Young"]);
    let mut held = Sources::default();
    says(&mut held, &catalog, "Air", Some("France"));
    says_with_code(
        &mut held,
        &catalog,
        "Neil Young",
        Some("Canada"),
        Some("CA"),
    );

    let all = countries(&catalog, &held);
    assert_eq!(all.len(), 2);
    assert_eq!(without_code(&all), 1);
    assert_eq!(without_code(&[]), 0);
}

#[test]
fn printed_initials_resolve_even_when_the_last_letter_changes_case_in_context() {
    let catalog = library(&["Artist"]);
    let mut held = Sources::default();
    says(&mut held, &catalog, "Artist", Some("Νότιο Σουδάν"));
    let all = countries(&catalog, &held);
    assert_eq!(all[0].short_forms(), ["ΝΣ"]);
    let (found, how) = find(&all, "ΝΣ");
    assert_eq!(how, TitleMatch::Exact);
    assert_eq!(found, all);
}
