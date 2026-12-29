//! Tests for [`super`], split out of `query.rs`.
//!
//! Declared there with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.
//! Only the length of a file changed.

use super::*;
use crate::model::build;
use crate::model::tests::{example_catalog, first_release, track};

#[test]
fn m2_transfer_audit_direct_release_genres_survive_an_empty_track_set() {
    use crate::{store, store_lock::test_support::Directory};

    let catalog = Catalog {
        roots: vec!["/library".into()],
        scanned_at: 42,
        artists: vec![Artist {
            id: 0,
            name: "Example Player".into(),
            sort_name: "Example Player".into(),
            key: "example player".into(),
            ..Default::default()
        }],
        releases: vec![Release {
            id: 0,
            title: "Empty Edition".into(),
            key: "empty edition".into(),
            folder: "/library/Empty Edition".into(),
            album_artist_id: Some(0),
            ..Default::default()
        }],
        genres: vec![Genre {
            id: 0,
            name: "Ambient".into(),
            key: "ambient".into(),
        }],
        genre_links: vec![crate::model::GenreLink {
            entity_kind: EntityKind::Release,
            entity_id: 0,
            genre_id: 0,
        }],
        ..Default::default()
    };
    let directory = Directory::new("empty-release-genre");
    let path = directory.path().join("catalog.json");
    store::save_catalog_only(&catalog, &path).unwrap();
    let restored = store::load_catalog_only(&path).unwrap().unwrap();
    assert_eq!(restored.releases.len(), 1);
    assert!(restored.releases[0].track_ids.is_empty());
    assert_eq!(
        restored.genres_of(EntityKind::Release, 0)[0].name,
        "Ambient"
    );
    assert!(restored.tracks_of_genre(0).is_empty());
    let data = crate::user::UserData::default();
    let context = crate::query::Context::new(&restored, &data, "local");
    assert!(crate::query::run(&crate::query::parse("genre:Ambient").unwrap(), &context).is_empty());
    assert_eq!(restored.releases_of_genre(0), [0]);

    let mut mixed = build(
        vec![track(
            "/library/Full Edition/opening.flac",
            &[
                ("title", "Opening"),
                ("album", "Full Edition"),
                ("artist", "Example Player"),
                ("genre", "Ambient"),
            ],
            1000,
        )],
        vec!["/library".into()],
        42,
        &[],
    );
    assert_eq!(mixed.genres[0].name, "Ambient");
    let mut empty = restored.releases[0].clone();
    empty.id = 1;
    mixed.releases.push(empty);
    for (entity_kind, entity_id) in [
        (EntityKind::Release, 1),
        (EntityKind::Release, 1),
        (EntityKind::Track, 0),
    ] {
        mixed.genre_links.push(crate::model::GenreLink {
            entity_kind,
            entity_id,
            genre_id: 0,
        });
    }
    crate::model::rebuild_relations(&mut mixed);
    store::save_catalog_only(&mixed, &path).unwrap();
    let mixed = store::load_catalog_only(&path).unwrap().unwrap();
    assert_eq!(mixed.tracks_of_genre(0), [0]);
    assert_eq!(mixed.releases_of_genre(0), [0, 1]);
    assert!(mixed.releases_of_genre(99).is_empty());
}

#[test]
fn m1_audit_virtual_recordings_resolve_their_exact_source_references() {
    for sacd in [false, true] {
        let catalog = Catalog {
            files: vec![AudioFile {
                path: "/music/disc.iso".into(),
                ..Default::default()
            }],
            tracks: (0..2)
                .map(|id| Track {
                    id,
                    recording_id: id,
                    image_member: (!sacd).then(|| format!("audio/{id}.flac")),
                    sacd: sacd.then_some(crate::sacd::Selection {
                        area: 0,
                        track: id as u8,
                        first_frame: id * 750,
                        frames: 750,
                    }),
                    ..Default::default()
                })
                .collect(),
            recordings: (0..2)
                .map(|id| Recording {
                    id,
                    track_ids: vec![id],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        for id in 0..2 {
            let reference =
                crate::user::EntityRef::of(&catalog, EntityKind::Recording, id).unwrap();
            assert_eq!(
                catalog
                    .find_recordings(&reference.key)
                    .iter()
                    .map(|row| row.id)
                    .collect::<Vec<_>>(),
                [id],
                "SACD={sacd}, recording={id}"
            );
        }
    }
}

#[test]
fn m1_audit_declared_entity_identifiers_match_uuid_case_and_keep_legacy_literal() {
    let uuid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    for (stored, query, expected) in [
        (uuid.to_ascii_uppercase(), uuid, vec![0]),
        ("OPAQUE-ID".into(), "opaque-id", vec![]),
        ("OPAQUE-ID".into(), "OPAQUE-ID", vec![0]),
    ] {
        let catalog = Catalog {
            recordings: vec![Recording {
                title: "Example Performance".into(),
                key: "example performance".into(),
                mbid: Some(stored.clone()),
                ..Default::default()
            }],
            works: vec![Work {
                title: "Example Work".into(),
                key: "example work".into(),
                mbid: stored.clone(),
                ..Default::default()
            }],
            release_groups: vec![ReleaseGroup {
                title: "Example Group".into(),
                key: "example group".into(),
                mbid: stored.clone(),
                ..Default::default()
            }],
            releases: vec![Release {
                title: "Example Edition".into(),
                key: "example edition".into(),
                mbid: Some(stored.clone()),
                ..Default::default()
            }],
            ..Default::default()
        };
        for (kind, actual) in [
            (
                "recording",
                catalog
                    .find_recordings(query)
                    .iter()
                    .map(|row| row.id)
                    .collect::<Vec<_>>(),
            ),
            (
                "work",
                catalog.find_works(query).iter().map(|row| row.id).collect(),
            ),
            (
                "group",
                catalog
                    .find_release_groups(query)
                    .iter()
                    .map(|row| row.id)
                    .collect(),
            ),
            (
                "release",
                catalog
                    .find_releases(query)
                    .0
                    .iter()
                    .map(|row| row.id)
                    .collect(),
            ),
        ] {
            assert_eq!(actual, expected, "{kind}: {stored} queried as {query}");
        }
        assert_eq!(catalog.works[0].mbid, stored);
    }
}

#[test]
fn symbolic_artist_names_remain_distinct_and_keep_exact_navigation() {
    use crate::{store, store_lock::test_support::Directory, user::EntityRef};

    let mbid = "f31ea1c4-03b0-4bdb-92b4-9cbdbe58f63b";
    let catalog = build(
        vec![
            track(
                "/music/first.flac",
                &[("artist", "!!!"), ("musicbrainz_artistid", mbid)],
                1,
            ),
            track("/music/second.flac", &[("artist", "†††")], 1),
            track(
                "/music/alias.flac",
                &[("artist", "Other Spelling"), ("musicbrainz_artistid", mbid)],
                1,
            ),
        ],
        vec!["/music".into()],
        1,
        &[],
    );
    let directory = Directory::new("symbolic-artists");
    for filename in [store::CATALOG_FILE, store::sqlite::FILE] {
        let path = directory.path().join(filename);
        store::save_catalog_only(&catalog, &path).unwrap();
        let restored = store::load_catalog_only(&path).unwrap().unwrap();
        assert_eq!(restored.artists.len(), 2);
        for (name, count) in [("!!!", 2), ("†††", 1)] {
            let artist = restored.find_artist(name).unwrap();
            let (matches, kind) = restored.find_artists(name);
            assert_eq!(kind, TitleMatch::Exact);
            assert_eq!(
                matches.iter().map(|row| row.id).collect::<Vec<_>>(),
                [artist.id]
            );
            assert_eq!(restored.tracks_of_artist(artist.id).len(), count);
            let reference = EntityRef::of(&restored, EntityKind::Artist, artist.id).unwrap();
            assert_eq!(reference.key, name);
            assert_eq!(reference.resolve(&restored), Some(artist.id));
        }
        let (alias, kind) = restored.find_artists("OTHER SPELLING");
        assert_eq!(kind, TitleMatch::Exact);
        assert_eq!(alias.len(), 1);
        assert_eq!(alias[0].name, "!!!");
        assert!(restored.find_artists("???").0.is_empty());
        assert!(restored.find_artist(" ").is_none());
    }
}

#[test]
fn artist_lookup_keeps_merged_spellings_and_preserves_ambiguous_aliases() {
    let mut catalog = build(
        vec![
            track(
                "/music/Current/01.flac",
                &[
                    ("artist", "Current Artist"),
                    ("musicbrainz_artistid", "shared-artist-id"),
                ],
                1,
            ),
            track(
                "/music/Previous/01.flac",
                &[
                    ("artist", "Previous Name"),
                    ("musicbrainz_artistid", "shared-artist-id"),
                ],
                1,
            ),
        ],
        vec!["/music".into()],
        1,
        &[],
    );
    assert_eq!(catalog.artists.len(), 1);
    assert_eq!(catalog.artists[0].name, "Current Artist");
    assert_eq!(catalog.artists[0].aliases, ["previous name"]);

    for (name, expected_match) in [
        ("Current Artist", TitleMatch::Exact),
        ("PREVIOUS NAME", TitleMatch::Exact),
        ("Previous", TitleMatch::Partial),
    ] {
        let (found, matching) = catalog.find_artists(name);
        assert_eq!(matching, expected_match);
        assert_eq!(
            found.iter().map(|artist| artist.id).collect::<Vec<_>>(),
            [0]
        );
    }

    catalog.artists.push(Artist {
        id: 1,
        name: "Previous Name".into(),
        key: "previous name".into(),
        ..Default::default()
    });
    let (found, matching) = catalog.find_artists("Previous Name");
    assert_eq!(matching, TitleMatch::Exact);
    assert_eq!(
        found.iter().map(|artist| artist.id).collect::<Vec<_>>(),
        [1]
    );

    catalog.artists[1].name = "Other Artist".into();
    catalog.artists[1].key = "other artist".into();
    catalog.artists[1].aliases.push("previous name".into());
    for (name, expected_match) in [
        ("Previous Name", TitleMatch::Exact),
        ("Previous", TitleMatch::Partial),
    ] {
        let (found, matching) = catalog.find_artists(name);
        assert_eq!(matching, expected_match);
        assert_eq!(
            found.iter().map(|artist| artist.id).collect::<Vec<_>>(),
            [0, 1]
        );
    }
}

#[test]
fn recordings_and_works_are_found_by_title_or_external_identity() {
    let mut catalog = example_catalog();
    catalog.recordings = vec![
        Recording {
            id: 0,
            title: "Patient Number 9".to_string(),
            key: crate::text::normalize("Patient Number 9"),
            mbid: Some("recording-id".to_string()),
            ..Default::default()
        },
        Recording {
            id: 1,
            title: "Patient Number 9 (live)".to_string(),
            key: crate::text::normalize("Patient Number 9 (live)"),
            ..Default::default()
        },
    ];
    catalog.works = vec![Work {
        id: 0,
        title: "Patient Number 9".to_string(),
        key: crate::text::normalize("Patient Number 9"),
        mbid: "work-id".to_string(),
        recording_ids: vec![0, 1],
    }];

    assert_eq!(catalog.find_recordings("recording-id")[0].id, 0);
    assert_eq!(catalog.find_recordings("patient number").len(), 2);
    assert_eq!(catalog.find_works("work-id")[0].recording_ids, vec![0, 1]);
}

#[test]
fn graph_detail_lookup_prefers_an_exact_id_and_respects_symbol_only_titles() {
    let mbid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let entries = [
        (0, "Chosen composition", mbid),
        (1, mbid, "another-id"),
        (2, "?", "question-id"),
    ];
    let catalog = Catalog {
        recordings: entries
            .iter()
            .map(|&(id, title, identity)| Recording {
                id,
                title: title.into(),
                key: text::normalize(title),
                mbid: Some(identity.into()),
                ..Default::default()
            })
            .collect(),
        works: entries
            .iter()
            .map(|&(id, title, identity)| Work {
                id,
                title: title.into(),
                key: text::normalize(title),
                mbid: identity.into(),
                ..Default::default()
            })
            .collect(),
        release_groups: entries
            .iter()
            .map(|&(id, title, identity)| ReleaseGroup {
                id,
                title: title.into(),
                key: text::normalize(title),
                mbid: identity.into(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    for (selector, expected) in [(mbid, &[0][..]), ("chosen", &[0]), ("?", &[2]), ("!", &[])] {
        for ids in [
            catalog
                .find_recordings(selector)
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            catalog
                .find_works(selector)
                .into_iter()
                .map(|row| row.id)
                .collect(),
            catalog
                .find_release_groups(selector)
                .into_iter()
                .map(|row| row.id)
                .collect(),
        ] {
            assert_eq!(ids, expected, "{selector}");
        }
    }
}

#[test]
fn a_local_recording_can_be_opened_by_its_file_when_titles_collide() {
    let catalog = Catalog {
        files: vec![
            AudioFile {
                id: 0,
                path: "/music/studio.flac".into(),
                ..Default::default()
            },
            AudioFile {
                id: 1,
                path: "/music/live.flac".into(),
                ..Default::default()
            },
        ],
        tracks: vec![
            Track {
                id: 0,
                file_id: 0,
                recording_id: 0,
                ..Default::default()
            },
            Track {
                id: 1,
                file_id: 1,
                recording_id: 1,
                ..Default::default()
            },
        ],
        recordings: vec![
            Recording {
                id: 0,
                title: "Same Song".into(),
                key: "same song".into(),
                track_ids: vec![0],
                ..Default::default()
            },
            Recording {
                id: 1,
                title: "Same Song".into(),
                key: "same song".into(),
                track_ids: vec![1],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert_eq!(catalog.find_recordings("Same Song").len(), 2);
    assert_eq!(catalog.find_recordings("local:/music/live.flac")[0].id, 1);
    assert!(
        catalog
            .find_recordings("local:/music/missing.flac")
            .is_empty()
    );
}

#[test]
fn a_local_prefix_can_also_be_part_of_a_recording_title_or_legacy_id() {
    let mut catalog = build(
        vec![
            track("/music/studio.flac", &[("title", "local:Studio Take")], 1),
            track("/music/live.flac", &[("title", "Live Take")], 1),
            track(
                "/music/other.flac",
                &[("title", "local:/music/live.flac")],
                1,
            ),
        ],
        vec!["/music".into()],
        0,
        &[],
    );
    let studio = catalog.find_recordings("Studio Take")[0].id;
    let live = catalog.find_recordings("Live Take")[0].id;
    assert_eq!(catalog.find_recordings("local:Studio Take")[0].id, studio);
    let by_path = catalog.find_recordings("local:/music/live.flac");
    assert_eq!(by_path.len(), 1);
    assert_eq!(by_path[0].id, live);

    catalog.recordings[live as usize].mbid = Some("local:Studio Take".into());
    let by_id = catalog.find_recordings("local:Studio Take");
    assert_eq!(by_id.len(), 1);
    assert_eq!(by_id[0].id, live);
}

#[test]
fn one_album_edition_can_be_opened_by_its_release_identity() {
    let c = build(
        vec![track(
            "/m/Band/Record/01.flac",
            &[
                ("title", "Song"),
                ("artist", "Band"),
                ("albumartist", "Band"),
                ("album", "Record"),
                ("musicbrainz_albumid", "release-id"),
            ],
            1,
        )],
        vec!["/m".into()],
        1,
        &[],
    );
    let (found, kind) = c.find_releases("release-id");
    assert_eq!(kind, TitleMatch::Exact);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].title, "Record");
}

#[test]
fn global_search_includes_the_canonical_graph_objects() {
    let c = build(
        vec![track(
            "/m/Band/Record/01.flac",
            &[
                ("title", "Shared Song"),
                ("artist", "Band"),
                ("albumartist", "Band"),
                ("album", "Shared Record"),
                ("musicbrainz_recordingid", "recording-id"),
                ("musicbrainz_workid", "work-id"),
                ("musicbrainz_releasegroupid", "group-id"),
            ],
            1,
        )],
        vec!["/m".into()],
        1,
        &[],
    );
    let song_kinds: std::collections::BTreeSet<_> = c
        .search("Shared Song", 20)
        .into_iter()
        .map(|hit| hit.kind)
        .collect();
    assert!(song_kinds.contains(&EntityKind::Track));
    assert!(song_kinds.contains(&EntityKind::Recording));
    assert!(song_kinds.contains(&EntityKind::Work));
    assert!(
        c.search("Shared Record", 20)
            .iter()
            .any(|hit| hit.kind == EntityKind::ReleaseGroup)
    );
}

#[test]
fn global_search_resolves_exact_local_musicbrainz_identities() {
    let c = build(
        vec![track(
            "/music/edition/01.flac",
            &[
                ("title", "Song"),
                ("artist", "Band"),
                (
                    "musicbrainz_artistid",
                    "abcdefab-cdef-4abc-8def-000000000001",
                ),
                ("album", "Edition"),
                (
                    "musicbrainz_albumid",
                    "abcdefab-cdef-4abc-8def-000000000002",
                ),
                (
                    "musicbrainz_recordingid",
                    "abcdefab-cdef-4abc-8def-000000000003",
                ),
                ("musicbrainz_workid", "abcdefab-cdef-4abc-8def-000000000004"),
                (
                    "musicbrainz_releasegroupid",
                    "abcdefab-cdef-4abc-8def-000000000005",
                ),
                ("label", "Label"),
                ("musicbrainz_labelid", "Legacy-Label"),
            ],
            1,
        )],
        vec!["/music".into()],
        1,
        &[],
    );
    for (selector, expected) in [
        (
            " ABCDEFAB-CDEF-4ABC-8DEF-000000000001 ",
            &[EntityKind::Artist][..],
        ),
        (
            "ABCDEFAB-CDEF-4ABC-8DEF-000000000002",
            &[EntityKind::Release][..],
        ),
        (
            "ABCDEFAB-CDEF-4ABC-8DEF-000000000003",
            &[EntityKind::Track, EntityKind::Recording][..],
        ),
        (
            "ABCDEFAB-CDEF-4ABC-8DEF-000000000004",
            &[EntityKind::Work][..],
        ),
        (
            "ABCDEFAB-CDEF-4ABC-8DEF-000000000005",
            &[EntityKind::ReleaseGroup][..],
        ),
        ("Legacy-Label", &[EntityKind::Label][..]),
        ("legacy-label", &[][..]),
        ("CDEF-4ABC-8DEF", &[][..]),
    ] {
        let hits: Vec<_> = c
            .search(selector, 20)
            .into_iter()
            .map(|hit| hit.kind)
            .collect();
        assert_eq!(hits.as_slice(), expected, "{selector}");
    }
}

#[test]
fn the_shared_tracks_match_the_collaboration_weight() {
    // The weight of a `collaborated` relation is a count; the tracks it
    // counts must be reachable, or the graph cannot be walked.
    let c = example_catalog();
    let garou = c.find_artist("Garou").expect("Garou present");
    let celine = c.find_artist("Céline Dion").expect("Céline Dion present");
    let shared = c.tracks_in_common(garou.id, celine.id);
    let (_, weight, _) = c.neighbours_of_artist(garou.id)[0];
    assert_eq!(shared.len() as u32, weight, "count and list must agree");
    assert_eq!(
        c.track(shared[0]).map(|t| t.title.as_str()),
        Some("Sous le vent")
    );
    // A composer credit is not a collaboration, and neither is being alone.
    assert!(c.tracks_in_common(garou.id, garou.id).len() == 1);
}

#[test]
fn an_exact_album_title_wins_over_the_ones_beginning_with_it() {
    // "Danzig" used to match "Danzig 4" and return whichever came first in
    // the catalog: an arbitrary answer, given without saying so.
    let album = |folder: &str, title: &'static str| {
        track(
            &format!("{folder}/01.flac"),
            &[
                ("title", "A song"),
                ("artist", "Danzig"),
                ("albumartist", "Danzig"),
                ("album", title),
            ],
            120_000,
        )
    };
    let c = build(
        vec![
            album("/m/4", "Danzig 4"),
            album("/m/1", "Danzig"),
            album("/m/2", "Danzig II: Lucifuge"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );

    let (exact, kind) = c.find_releases("Danzig");
    assert_eq!(kind, TitleMatch::Exact);
    assert_eq!(exact.len(), 1, "one album is titled exactly that");
    assert_eq!(exact[0].title, "Danzig");
    assert_eq!(
        first_release(&c, "Danzig").map(|r| r.title.as_str()),
        Some("Danzig")
    );

    // With no exact title, every match is returned rather than one of them.
    let (partial, kind) = c.find_releases("danzig i");
    assert_eq!(kind, TitleMatch::Partial);
    assert_eq!(partial.len(), 1);
    // Normalization trims the query, so a trailing space is not a way to
    // ask for "the longer titles"; a fragment is.
    let (several, kind) = c.find_releases("anzig");
    assert_eq!(kind, TitleMatch::Partial);
    assert_eq!(several.len(), 3, "every title containing it");
}

#[test]
fn every_track_sharing_a_title_is_returned() {
    // The studio version and the live one are two different recordings
    // that happen to share a name; neither may hide the other.
    let c = build(
        vec![
            track(
                "/m/a/01 Ride the Lightning.flac",
                &[
                    ("title", "Ride the Lightning"),
                    ("artist", "Metallica"),
                    ("album", "Ride the Lightning"),
                ],
                120_000,
            ),
            track(
                "/m/b/03 Ride the Lightning.flac",
                &[
                    ("title", "Ride the Lightning"),
                    ("artist", "Metallica"),
                    ("album", "Live Shit"),
                ],
                400_000,
            ),
        ],
        vec!["/m".to_string()],
        0,
        &[],
    );
    let (found, kind) = c.find_tracks("ride the lightning");
    assert_eq!(kind, TitleMatch::Exact, "the title matches as written");
    assert_eq!(found.len(), 2, "both recordings are returned");
    let durations: Vec<Option<u64>> = found.iter().map(|t| t.duration_ms).collect();
    assert!(durations.contains(&Some(400_000)), "the live one is there");
}

#[test]
fn symbol_only_titles_remain_reachable_on_track_and_album_pages() {
    let c = build(
        ["?", "!", "??", "Question?"]
            .into_iter()
            .enumerate()
            .map(|(index, title)| {
                track(
                    &format!("/music/{index}/01.flac"),
                    &[("title", title), ("album", title), ("artist", "Example")],
                    1000,
                )
            })
            .collect(),
        vec!["/music".into()],
        0,
        &[],
    );
    for (query, expected) in [
        (" ? ", vec!["?"]),
        ("!", vec!["!"]),
        ("???", vec![]),
        (" ", vec![]),
    ] {
        let (tracks, track_match) = c.find_tracks(query);
        let (albums, album_match) = c.find_releases(query);
        assert_eq!(track_match, TitleMatch::Exact);
        assert_eq!(album_match, TitleMatch::Exact);
        assert_eq!(
            tracks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            albums.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn a_partial_title_widens_the_search_only_as_a_last_resort() {
    let c = example_catalog();
    let (exact, kind) = c.find_tracks("Fight Fire with Fire");
    assert_eq!(kind, TitleMatch::Exact);
    assert_eq!(exact.len(), 1);

    let (partial, kind) = c.find_tracks("fight fire");
    assert_eq!(kind, TitleMatch::Partial, "no title is exactly that");
    assert_eq!(partial.len(), 1);

    let (nothing, _) = c.find_tracks("nothing of the sort");
    assert!(nothing.is_empty());
}

#[test]
fn tracks_are_ordered_within_the_release() {
    let c = example_catalog();
    let album = first_release(&c, "Ride the Lightning").expect("album found");
    let titles: Vec<&str> = album
        .track_ids
        .iter()
        .map(|&id| c.track(id).unwrap().title.as_str())
        .collect();
    assert_eq!(titles, ["Fight Fire with Fire", "Ride the Lightning"]);
    assert_eq!(album.year, Some(1984));
}

#[test]
fn a_guest_appearance_is_not_part_of_the_discography() {
    // Exactly the shape that made "The Sinister Urge" show up under Ozzy
    // Osbourne: he sings one track on a Rob Zombie album.
    let c = build(
        vec![
            track(
                "/m/Rob Zombie/The Sinister Urge/04 Never Gonna Stop.flac",
                &[
                    ("title", "Never Gonna Stop"),
                    ("artist", "Rob Zombie"),
                    ("albumartist", "Rob Zombie"),
                    ("album", "The Sinister Urge"),
                    ("date", "2001"),
                ],
                60_000,
            ),
            track(
                "/m/Rob Zombie/The Sinister Urge/05 Iron Head.flac",
                &[
                    ("title", "Iron Head"),
                    ("artist", "Rob Zombie"),
                    ("performer", "Ozzy Osbourne"),
                    ("albumartist", "Rob Zombie"),
                    ("album", "The Sinister Urge"),
                    ("date", "2001"),
                ],
                60_000,
            ),
            track(
                "/m/Ozzy Osbourne/Blizzard of Ozz/01 I Dont Know.flac",
                &[
                    ("title", "I Don't Know"),
                    ("artist", "Ozzy Osbourne"),
                    ("albumartist", "Ozzy Osbourne"),
                    ("album", "Blizzard of Ozz"),
                    ("date", "1980"),
                ],
                60_000,
            ),
        ],
        vec!["/m".into()],
        0,
        &[],
    );

    let ozzy = c
        .find_artist("Ozzy Osbourne")
        .expect("Ozzy is in the catalog");
    let own: Vec<&str> = c
        .releases_as_album_artist(ozzy.id)
        .iter()
        .filter_map(|&id| c.release(id))
        .map(|r| r.title.as_str())
        .collect();
    assert_eq!(
        own,
        ["Blizzard of Ozz"],
        "the discography holds his own albums only"
    );

    let guest: Vec<&str> = c
        .guest_appearances(ozzy.id)
        .iter()
        .filter_map(|&id| c.release(id))
        .map(|r| r.title.as_str())
        .collect();
    assert_eq!(
        guest,
        ["The Sinister Urge"],
        "the guest album is listed apart"
    );

    // The old, undifferentiated view still returns both.
    assert_eq!(c.releases_of_artist(ozzy.id).len(), 2);
}

#[test]
fn a_writing_credit_is_neither_discography_nor_appearance() {
    let c = build(
        vec![track(
            "/m/Ozzy Osbourne/Blizzard of Ozz/01 Crazy Train.flac",
            &[
                ("title", "Crazy Train"),
                ("artist", "Ozzy Osbourne"),
                ("albumartist", "Ozzy Osbourne"),
                ("album", "Blizzard of Ozz"),
                ("composer", "Randy Rhoads"),
                ("date", "1980"),
            ],
            60_000,
        )],
        vec!["/m".into()],
        0,
        &[],
    );

    let rhoads = c
        .find_artist("Randy Rhoads")
        .expect("the composer is an entity");
    assert!(c.releases_as_album_artist(rhoads.id).is_empty());
    assert!(c.guest_appearances(rhoads.id).is_empty());
    assert_eq!(c.releases_written_without_performing(rhoads.id).len(), 1);
    assert!(c.performed_tracks_of_artist(rhoads.id).is_empty());
}

#[test]
fn what_someone_wrote_is_counted_even_when_they_play_it_too() {
    // Ozzy Osbourne, sixty-nine composer credits and sixty-eight as
    // lyricist, was announced on his own page as writing one track: the
    // figure reported the size of a display table, which leaves out
    // everything he also sings on. A number that answers a narrower
    // question than its label is worse than no number.
    let c = build(
        vec![track(
            "/m/Ozzy Osbourne/Blizzard of Ozz/01 Crazy Train.flac",
            &[
                ("title", "Crazy Train"),
                ("artist", "Ozzy Osbourne"),
                ("albumartist", "Ozzy Osbourne"),
                ("album", "Blizzard of Ozz"),
                ("composer", "Ozzy Osbourne"),
                ("date", "1980"),
            ],
            60_000,
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    let ozzy = c.find_artist("Ozzy Osbourne").expect("the artist");

    // He sings it and he wrote it: both are true, and both are counted.
    assert_eq!(c.performed_tracks_of_artist(ozzy.id).len(), 1);
    assert_eq!(
        c.writing_tracks_of_artist(ozzy.id).len(),
        1,
        "writing counts what he wrote, not what he wrote and does not play"
    );
    assert_eq!(c.releases_with_writing_credit(ozzy.id).len(), 1);

    // The display set is the one that subtracts, and it is empty here:
    // the album is already in the discography above it.
    assert!(c.written_tracks_without_performing(ozzy.id).is_empty());
    assert!(c.releases_written_without_performing(ozzy.id).is_empty());

    // The property that makes the page consistent: every non-performing
    // credit the artist holds on a track is in the writing set. This is
    // what the summary line and the Roles panel are both read from, so
    // they cannot contradict one another again.
    let written: std::collections::BTreeSet<Id> =
        c.writing_tracks_of_artist(ozzy.id).into_iter().collect();
    for credit in c.credits.iter().filter(|x| x.artist_id == ozzy.id) {
        if credit.entity_kind == EntityKind::Track && !is_performing_role(&credit.role) {
            assert!(
                written.contains(&credit.entity_id),
                "a {} credit is missing from the writing set",
                credit.role
            );
        }
    }
}

#[test]
fn navigation_from_artist_to_albums() {
    let c = example_catalog();
    let metallica = c.find_artist("Metallica").unwrap();
    let albums = c.releases_of_artist(metallica.id);
    assert_eq!(albums.len(), 1);
    assert_eq!(c.release(albums[0]).unwrap().title, "Ride the Lightning");
}

#[test]
fn search_is_accent_insensitive() {
    let c = example_catalog();
    let hits = c.search("celine", 10);
    assert!(
        hits.iter().any(|h| h.name == "Céline Dion"),
        "got: {hits:?}"
    );
}

#[test]
fn genres_attached_to_track_and_album() {
    let c = example_catalog();
    let album = first_release(&c, "Ride the Lightning").unwrap();
    let genres = c.genres_of(EntityKind::Release, album.id);
    assert_eq!(genres.len(), 1);
    assert_eq!(genres[0].name, "Thrash Metal");
}

#[test]
fn playback_release_order_keeps_unknown_years_last_and_track_order_intact() {
    let c = Catalog {
        releases: [
            ("C", None),
            ("A", Some(1950)),
            ("B", Some(0)),
            ("D", Some(u32::MAX)),
        ]
        .into_iter()
        .enumerate()
        .map(|(id, (folder, year))| Release {
            id: id as Id,
            folder: folder.into(),
            year,
            track_ids: vec![1, 0],
            ..Default::default()
        })
        .collect(),
        ..Default::default()
    };
    assert_eq!(c.playback_release_order(vec![0, 2, 3, 1]), [1, 3, 2, 0]);
    assert_eq!(c.releases[2].year, Some(0));
    assert_eq!(c.releases[2].track_ids, [1, 0]);
}

#[test]
fn release_added_date_uses_earliest_known_path_and_keeps_legacy_unknown() {
    let mut catalog = example_catalog();
    let release = catalog.releases[0].id;
    assert_eq!(catalog.release_added_at(release), None);
    let ids = catalog.releases[0].track_ids.clone();
    for (i, id) in ids.iter().enumerate() {
        let path = catalog
            .file(catalog.track(*id).unwrap().file_id)
            .unwrap()
            .path
            .clone();
        catalog.file_added_at.insert(path, 100 + i as u64);
    }
    assert_eq!(catalog.release_added_at(release), Some(100));
    let first = catalog.files[0].path.clone();
    catalog.file_added_at.insert(first.clone(), 0);
    assert_eq!(catalog.release_added_at(release), None);
    catalog.file_added_at.remove(&first);
    assert_eq!(catalog.release_added_at(release), None);
    catalog.file_added_at.clear();
    assert_eq!(catalog.release_added_at(release), None);
}

#[test]
fn release_disc_count_uses_present_discs_without_inventing_gaps_or_declared_totals() {
    let mut catalog = Catalog {
        releases: vec![Release {
            id: 0,
            track_ids: vec![0, 1, 2],
            ..Default::default()
        }],
        tracks: (0..3)
            .map(|id| Track {
                id,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    assert_eq!(catalog.release_disc_count(0), 1);
    catalog.tracks[0].disc_no = Some(1);
    catalog.tracks[1].disc_no = Some(1);
    catalog.tracks[2].disc_no = Some(3);
    assert_eq!(catalog.release_disc_count(0), 2);
    for track in &mut catalog.tracks {
        track.disc_no = Some(3);
    }
    assert_eq!(catalog.release_disc_count(0), 1);
    catalog.tracks[0].disc_no = None;
    assert_eq!(catalog.release_disc_count(0), 2);
    catalog.tracks[0].disc_no = Some(0);
    assert_eq!(catalog.release_disc_count(0), 2);
    catalog.releases[0].track_ids.clear();
    assert_eq!(catalog.release_disc_count(0), 0);
    assert_eq!(catalog.release_disc_count(99), 0);
}
