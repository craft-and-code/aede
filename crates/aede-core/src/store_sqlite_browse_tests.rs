use super::*;
use rusqlite::StatementStatus;

#[test]
fn m2_sqlite_audit_name_ties_keep_catalogue_order_in_both_directions() {
    use crate::{model, store, store_lock::test_support::Directory};

    let mut catalog = model::build(
        ["Same Album", "Same Album", "Zebra Album"]
            .into_iter()
            .enumerate()
            .map(|(index, album)| {
                model::tests::track(
                    &format!("/library/{index}/opening.flac"),
                    &[
                        ("title", "Opening"),
                        ("album", album),
                        ("artist", &format!("Artist {index}")),
                    ],
                    1000,
                )
            })
            .collect(),
        vec!["/library".into()],
        42,
        &[],
    );
    assert_eq!(catalog.artists.len(), 3);
    assert_eq!(catalog.releases.len(), 3);
    for (index, artist) in catalog.artists.iter_mut().enumerate() {
        artist.sort_name = if index < 2 {
            "Same Artist"
        } else {
            "Zebra Artist"
        }
        .into();
    }
    let directory = Directory::new("name-sort-ties");
    let path = directory.path().join(super::super::FILE);
    store::save_catalog_only(&catalog, &path).unwrap();
    let reader = Reader::open(&path).unwrap().unwrap();
    for album in [false, true] {
        for descending in [false, true] {
            let expected = if descending {
                vec![2, 0, 1]
            } else {
                vec![0, 1, 2]
            };
            for offset in 0..=expected.len() {
                let selection = Selection {
                    by_name: true,
                    descending,
                    ..Default::default()
                };
                let page = if album {
                    reader.select_albums(offset, 1, &selection)
                } else {
                    reader.select_artists(offset, 1, &selection)
                }
                .unwrap();
                assert_eq!(page.total, 3);
                assert_eq!(
                    page.ids,
                    expected
                        .iter()
                        .copied()
                        .skip(offset)
                        .take(1)
                        .collect::<Vec<_>>(),
                    "album={album}, descending={descending}, offset={offset}"
                );
            }
        }
        let selection = Selection {
            descending: true,
            ..Default::default()
        };
        let page = if album {
            reader.select_albums(0, 3, &selection)
        } else {
            reader.select_artists(0, 3, &selection)
        }
        .unwrap();
        assert_eq!(page.ids, [2, 1, 0]);
    }
}

#[test]
fn m2_sqlite_audit_album_initial_filters_match_saved_collections_without_changing_sort() {
    use crate::{model, query, store, store_lock::test_support::Directory, user::UserData};
    use serde_json::json;

    let titles = [
        "The Beginning",
        "A Quiet Day",
        "Le Jardin",
        "…Échos",
        "Écho",
    ];
    let catalog = model::build(
        titles
            .iter()
            .enumerate()
            .map(|(index, title)| {
                let year = if index == 3 { "" } else { "1995" };
                model::tests::track(
                    &format!("/library/album-{index}/opening.flac"),
                    &[
                        ("title", "Opening"),
                        ("album", title),
                        ("artist", "Example Player"),
                        ("composer", "Zed Writer"),
                        ("date", year),
                    ],
                    1000,
                )
            })
            .collect(),
        vec!["/library".into()],
        42,
        &[],
    );
    let directory = Directory::new("album-title-initials");
    let path = directory.path().join(super::super::FILE);
    store::save_catalog_only(&catalog, &path).unwrap();
    let reader = Reader::open(&path).unwrap().unwrap();
    let data = UserData::default();
    let context = query::Context::new(&catalog, &data, "alice");
    let composers: [String; 0] = [];
    let alphabet = json!([
        {"value":0,"count":1},
        {"value":1,"count":1},
        {"value":5,"count":1},
        {"value":12,"count":1},
        {"value":20,"count":1}
    ]);

    for layout in ["name", "picker", "composer"] {
        let selection = Selection {
            by_name: layout != "picker",
            picker_order: layout == "picker",
            composers: (layout == "composer").then_some(composers.as_slice()),
            histogram: true,
            ..Default::default()
        };
        let unfiltered = reader.select_albums(0, 10, &selection).unwrap();
        let sorted: Vec<_> = unfiltered
            .ids
            .iter()
            .map(|id| catalog.release(*id).unwrap().title.as_str())
            .collect();
        assert_eq!(
            sorted,
            if layout == "picker" {
                vec![
                    "…Échos",
                    "A Quiet Day",
                    "Écho",
                    "Le Jardin",
                    "The Beginning",
                ]
            } else {
                vec![
                    "…Échos",
                    "A Quiet Day",
                    "The Beginning",
                    "Écho",
                    "Le Jardin",
                ]
            },
            "{layout}: existing title ordering"
        );
        if layout != "picker" {
            let landmarks = reader
                .select_albums(
                    0,
                    10,
                    &Selection {
                        alphabet_index: true,
                        ..selection
                    },
                )
                .unwrap()
                .order
                .unwrap();
            // These are positions in sort order, independent of title filters.
            assert_eq!(
                landmarks.keys[2].initial(),
                if layout == "composer" { 'Z' } else { 'B' }
            );
            let letters: String = landmarks
                .alphabet
                .unwrap()
                .iter()
                .map(|entry| entry.letter)
                .collect();
            assert_eq!(letters, if layout == "composer" { "Z" } else { "#ABEJ" });
        }

        for bounds in [(20, 20), (1, 1), (12, 12), (0, 0), (5, 5), (0, 26)] {
            let mut rule = json!({
                "view":if layout == "composer" { "composers" } else { "albums" },
                "mode":"alphabet", "years":[0,9999], "alphabet":[bounds.0,bounds.1],
                "includeUnknownYear":true, "query":""
            });
            if layout == "composer" {
                rule["composers"] = json!([]);
            }
            let expected: BTreeSet<_> = query::run(
                &query::parse(&format!("browse-v1:{rule}")).unwrap(),
                &context,
            )
            .into_iter()
            .filter_map(|id| catalog.track(id).unwrap().release_id)
            .collect();
            assert_eq!(expected.len(), if bounds == (0, 26) { 5 } else { 1 });
            let expected_ids: Vec<_> = unfiltered
                .ids
                .iter()
                .copied()
                .filter(|id| expected.contains(id))
                .collect();
            let years = if bounds == (0, 0) {
                json!([])
            } else {
                json!([{"value":1995,"count":if bounds == (0,26) { 4 } else { 1 }}])
            };
            for offset in 0..=expected.len() {
                let page = reader
                    .select_albums(
                        offset,
                        1,
                        &Selection {
                            alphabet: Some(bounds),
                            ..selection
                        },
                    )
                    .unwrap();
                assert_eq!(page.total, expected.len(), "{layout} {bounds:?}");
                assert_eq!(
                    page.ids,
                    expected_ids
                        .iter()
                        .copied()
                        .skip(offset)
                        .take(1)
                        .collect::<Vec<_>>(),
                    "{layout} {bounds:?} offset={offset}"
                );
                assert_eq!(
                    serde_json::to_value(page.histogram.unwrap()).unwrap(),
                    json!({"years":years,"alphabet":alphabet}),
                    "{layout} {bounds:?}: title histogram is independent of page and its own bounds"
                );
            }
        }
    }
}

#[test]
fn m2_storage_audit_artist_references_preserve_graph_resolution_after_retag() {
    use crate::{
        model::{Artist, ScannedFile},
        store_lock::test_support::Directory,
        tags::RawTags,
        user::EntityRef,
    };

    let lower = "f7e02a3d-b6ac-4179-bb15-ec9ad327e0cf";
    let upper = "F7E02A3D-B6AC-4179-BB15-EC9AD327E0CF";
    let directory = Directory::new("artist-reference-retag");
    let path = directory.path().join(super::super::FILE);
    for (name, tagged, requested, other, exact_key, expected) in [
        ("retag to lower", lower, upper, None, false, Some(0)),
        ("retag to upper", upper, lower, None, false, Some(0)),
        ("ambiguous UUID", lower, lower, Some(upper), false, None),
        (
            "exact local key wins",
            lower,
            lower,
            Some(upper),
            true,
            Some(1),
        ),
        (
            "opaque lower remains distinct",
            "legacy-artist",
            "legacy-artist",
            Some("LEGACY-ARTIST"),
            false,
            Some(0),
        ),
        (
            "opaque upper remains distinct",
            "legacy-artist",
            "LEGACY-ARTIST",
            Some("LEGACY-ARTIST"),
            false,
            Some(1),
        ),
        (
            "opaque spelling is not an alias",
            "legacy-artist",
            "LEGACY-ARTIST",
            None,
            false,
            None,
        ),
    ] {
        let mut tags = RawTags::default();
        for (key, value) in [
            ("title", "Opening"),
            ("album", "Example Album"),
            ("artist", "Example Performer"),
            ("musicbrainz_artistid", tagged),
        ] {
            tags.insert(key, value);
        }
        let mut catalog = crate::model::build(
            vec![ScannedFile {
                path: "/music/album/opening.flac".into(),
                tags,
                size: 1,
                mtime: 1,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }],
            vec!["/music".into()],
            42,
            &[],
        );
        // A retained MBID reference must survive a tag's spelling changing at
        // the next scan. An old catalogue can also contain distinct local rows.
        let reference = EntityRef::new(EntityKind::Artist, format!("mbid:{requested}"));
        if let Some(other) = other {
            catalog.artists.push(Artist {
                id: 1,
                key: if exact_key {
                    reference.key.clone()
                } else {
                    "other performer".into()
                },
                name: "Other Performer".into(),
                mbid: Some(other.into()),
                ..Default::default()
            });
        }
        assert_eq!(reference.resolve(&catalog), expected, "{name}: graph");
        super::super::super::save_catalog_only(&catalog, &path).unwrap();
        let reader = Reader::open(&path).unwrap().unwrap();
        let page = reader
            .select_artists(
                0,
                10,
                &Selection {
                    reference: Some(&reference.key),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(page.ids, expected.into_iter().collect::<Vec<_>>(), "{name}");
        assert_eq!(page.total, usize::from(expected.is_some()), "{name}");
        let tracks = reader
            .artist_tracks(directory.path(), &reference.key, "", 0, 10)
            .unwrap();
        assert_eq!(tracks.is_some(), expected.is_some(), "{name}: tracks");
        if let Some(tracks) = tracks {
            let expected_tracks = if expected == Some(0) { vec![0] } else { vec![] };
            assert_eq!(tracks.ids, expected_tracks, "{name}: credited tracks");
            assert_eq!(tracks.total, expected_tracks.len(), "{name}: track count");
        }
    }
}

#[test]
fn artist_artwork_reads_principal_folders_without_guest_releases() {
    use crate::{model::ScannedFile, store_lock::test_support::Directory, tags::RawTags};

    let directory = Directory::new("artist-artwork");
    let legacy = super::super::super::catalog_path(directory.path());
    let files = (0..513)
        .map(|index| {
            let (folder, album_artist) = if index == 0 {
                ("/music/Performer/Own".to_owned(), "Performer")
            } else {
                (format!("/music/Other/Guest {index}"), "Other")
            };
            let mut tags = RawTags::default();
            for (key, value) in [
                ("title", "Song"),
                ("album", folder.rsplit('/').next().unwrap()),
                ("artist", "Performer"),
                ("albumartist", album_artist),
            ] {
                tags.insert(key, value);
            }
            ScannedFile {
                path: format!("{folder}/song.flac"),
                tags,
                size: 1,
                mtime: 1,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let catalogue = crate::model::build(files, vec!["/music".into()], 42, &[]);
    super::super::super::save_catalog_only(&catalogue, &legacy).unwrap();
    super::super::migrate(directory.path()).unwrap();
    let path = super::super::super::catalog_path(directory.path());
    let reader = Reader::open(&path).unwrap().unwrap();
    let artist = catalogue
        .artists
        .iter()
        .find(|row| row.name == "Performer")
        .unwrap();
    let previous = reader
        .select_artists(
            0,
            1,
            &Selection {
                reference: Some(&artist.key),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(previous.catalog.releases.len(), 513);
    let artwork = reader.artist_artwork(&artist.key).unwrap();
    assert_eq!(artwork.artists.len(), 1);
    assert_eq!(artwork.releases.len(), 1);
    assert_eq!(artwork.releases[0].folder, "/music/Performer/Own");
    assert!(artwork.credits.is_empty());
}

#[test]
fn finding_a_late_ordinary_track_does_not_scan_other_tracks() {
    let sql = Connection::open_in_memory().unwrap();
    sql.execute_batch(SCHEMA).unwrap();
    sql.execute_batch(
        "WITH RECURSIVE sequence(id) AS (
             VALUES(0) UNION ALL SELECT id+1 FROM sequence WHERE id<1023
         )
         INSERT INTO catalog_row
         SELECT 'track',id,json_object('file_id',id,'title','Track') FROM sequence
         UNION ALL
         SELECT 'file',id,json_object('path','/music/'||id) FROM sequence;
         INSERT INTO catalog_row VALUES
           ('file',1024,json_object('path','/music/image')),
           ('track',1024,json_object('file_id',1024,'title','Track','image_member','audio.flac')),
           ('file',1025,json_object('path','/music/sacd')),
           ('track',1025,json_object('file_id',1025,'title','Track','sacd',json_object()));",
    )
    .unwrap();
    navigation::install(&sql).unwrap();

    let mut lookup = sql.prepare(ORDINARY_TRACK).unwrap();
    for (path, expected) in [
        ("/music/1023", true),
        ("/music/image", false),
        ("/music/sacd", false),
        ("/music/missing", false),
    ] {
        lookup.reset_status(StatementStatus::VmStep);
        assert_eq!(
            lookup
                .query_row([path], |row| row.get::<_, bool>(0))
                .unwrap(),
            expected
        );
        let steps = lookup.get_status(StatementStatus::VmStep);
        assert!(steps < 1024, "{path} needed {steps} SQLite instructions");
    }
}

#[test]
fn edition_grouping_precedes_pagination_and_keeps_the_preferred_cover_row() {
    use crate::{
        model::{Artist, Release, ReleaseGroup},
        store_lock::test_support::Directory,
        user::EntityRef,
    };
    let directory = Directory::new("edition-pages");
    let catalog = Catalog {
        artists: vec![Artist {
            id: 0,
            key: "example-artist".into(),
            name: "Example Artist".into(),
            ..Default::default()
        }],
        releases: (0..4)
            .map(|id| Release {
                id,
                title: "Example".into(),
                album_artist_id: Some(0),
                key: "example".into(),
                folder: format!("/music/{id}"),
                release_group_id: (id < 2).then_some(0),
                ..Default::default()
            })
            .collect(),
        release_groups: vec![ReleaseGroup {
            id: 0,
            release_ids: vec![0, 1],
            mbid: "example-group".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let path = super::super::super::catalog_path(directory.path());
    super::super::super::save_catalog_only(&catalog, &path).unwrap();
    super::super::migrate(directory.path()).unwrap();
    let path = super::super::super::catalog_path(directory.path());
    let reader = Reader::open(&path).unwrap().unwrap();
    let preferred = EntityRef::of(&catalog, EntityKind::Release, 1).unwrap();
    let projected = reader.album_edition_catalog().unwrap();
    assert_eq!(
        crate::user::preferred_editions::cover_overrides(
            &projected,
            std::slice::from_ref(&preferred)
        ),
        vec![(
            EntityRef::of(&catalog, EntityKind::Release, 0).unwrap(),
            preferred.clone()
        )]
    );
    let ids = reader.album_edition_representatives(&[preferred]).unwrap();
    assert_eq!(ids, vec![1, 2, 3]);
    let selection = Selection {
        edition_ids: Some(&ids),
        by_name: true,
        alphabet_index: true,
        histogram: true,
        ..Default::default()
    };
    let first = reader.select_albums(0, 1, &selection).unwrap();
    let next = reader.select_albums(1, 2, &selection).unwrap();
    assert_eq!(first.total, 3);
    assert_eq!(first.ids, vec![1]);
    assert_eq!(first.catalog.release(1).unwrap().folder, "/music/1");
    assert_eq!(next.total, 3);
    assert_eq!(next.ids, vec![2, 3]);
    assert_eq!(first.order.unwrap().alphabet.unwrap()[0].count, 3);
    assert_eq!(
        reader
            .select_albums(0, 10, &Selection::default())
            .unwrap()
            .total,
        4
    );
}

#[test]
fn sqlite_preferred_artwork_switches_between_tagged_and_cue_editions() {
    use crate::{
        cue::{FORMAT, Range},
        data_image::{Entry, Metadata},
        model::{Artist, AudioFile, Release, ReleaseGroup, Track},
        store_lock::test_support::Directory,
        tags::{AudioProperties, RawTags},
        user::{EntityRef, preferred_editions},
    };

    let member = "cue-track-01";
    let catalog = Catalog {
        artists: vec![Artist {
            id: 0,
            key: "example artist".into(),
            name: "Example Artist".into(),
            ..Default::default()
        }],
        files: vec![
            AudioFile {
                id: 0,
                path: "/music/flac/track.flac".into(),
                ..Default::default()
            },
            AudioFile {
                id: 1,
                path: "/music/cue/album.ape".into(),
                size: 1,
                properties: AudioProperties {
                    container: "ape".into(),
                    ..Default::default()
                },
                data_image: Some(Metadata {
                    filesystem: FORMAT.into(),
                    entries: vec![Entry {
                        path: member.into(),
                        size: 1,
                        tags: RawTags {
                            properties: AudioProperties {
                                codec: "ape".into(),
                                sample_rate: Some(44_100),
                                bit_depth: Some(16),
                                channels: Some(2),
                                duration_ms: Some(10_000),
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                        cue: Some(Range {
                            sheet: "album.cue".into(),
                            number: 1,
                            start: 0,
                            end: 441_000,
                        }),
                    }],
                }),
                ..Default::default()
            },
        ],
        tracks: (0..2)
            .map(|id| Track {
                id,
                file_id: id,
                release_id: Some(id),
                image_member: (id == 1).then(|| member.into()),
                title: "Opening".into(),
                track_no: Some(1),
                duration_ms: Some(10_000),
                ..Default::default()
            })
            .collect(),
        releases: (0..2)
            .map(|id| Release {
                id,
                title: "Example Album".into(),
                key: "example album".into(),
                year: Some(2003),
                album_artist_id: Some(0),
                folder: if id == 0 { "/music/flac" } else { "/music/cue" }.into(),
                cover_path: Some(format!("/music/cover-{id}.jpg")),
                release_group_id: (id == 0).then_some(0),
                track_ids: vec![id],
                ..Default::default()
            })
            .collect(),
        release_groups: vec![ReleaseGroup {
            id: 0,
            mbid: "11111111-1111-4111-8111-111111111111".into(),
            release_ids: vec![0],
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(catalog.cue_edition_group(&catalog.releases[1]), Some(0));
    let directory = Directory::new("cue-edition-covers");
    let path = super::super::super::catalog_path(directory.path());
    super::super::super::save_catalog_only(&catalog, &path).unwrap();
    super::super::migrate(directory.path()).unwrap();

    let refs = [0, 1].map(|id| EntityRef::of(&catalog, EntityKind::Release, id).unwrap());
    let mut data = crate::user::UserData::default();
    for current in [1, 0, 1] {
        preferred_editions::choose(
            &catalog,
            &mut data,
            "alice",
            &refs[0],
            Some(&refs[current]),
            1,
        )
        .unwrap();
        let current_ref = preferred_editions::selected(&catalog, &data, "alice", &refs[0])
            .unwrap()
            .unwrap();
        let reader = Reader::open(&super::super::super::catalog_path(directory.path()))
            .unwrap()
            .unwrap();
        let projection = reader.album_edition_catalog().unwrap();
        assert_eq!(
            preferred_editions::cover_overrides(&projection, std::slice::from_ref(&current_ref)),
            vec![(refs[1 - current].clone(), refs[current].clone())]
        );
        assert_eq!(
            reader
                .album_edition_representatives(&[current_ref])
                .unwrap(),
            [current as u32]
        );
    }
}
