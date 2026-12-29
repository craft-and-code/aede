use super::*;
use rusqlite::StatementStatus;

#[test]
fn year_bounds_exclude_legacy_zero_years() {
    use crate::{model, query::browse::TrackFilter, store, store_lock::test_support::Directory};

    let directory = Directory::new("sqlite-known-year-bounds");
    for (name, years, expected) in [
        (
            "mixed",
            vec![Some(0), None, Some(1990), Some(2001)],
            Some((1990, 2001)),
        ),
        ("undated", vec![Some(0), None], None),
    ] {
        let mut catalog = model::build(
            (0..years.len())
                .map(|id| {
                    model::tests::track(
                        &format!("/music/{id}/01.flac"),
                        &[("album", &format!("Album {id}"))],
                        1000,
                    )
                })
                .collect(),
            vec!["/music".into()],
            1,
            &[],
        );
        for (release, year) in catalog.releases.iter_mut().zip(years) {
            release.year = year;
        }
        let folder = directory.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join(super::super::FILE);
        store::save_catalog_only(&catalog, &path).unwrap();
        let reader = Reader::open(&path).unwrap().unwrap();
        assert_eq!(reader.years().unwrap(), expected);

        let albums = reader
            .select_albums(
                0,
                10,
                &Selection {
                    chronological: true,
                    histogram: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let expected_ids = if expected.is_some() {
            vec![2, 3, 0, 1]
        } else {
            vec![0, 1]
        };
        assert_eq!(albums.ids, expected_ids);
        let histogram = serde_json::to_value(albums.histogram).unwrap();
        let expected_years = if expected.is_some() {
            serde_json::json!([{"value":1990,"count":1},{"value":2001,"count":1}])
        } else {
            serde_json::json!([])
        };
        assert_eq!(histogram["years"], expected_years);

        for unknown in [false, true] {
            let albums = reader
                .select_albums(
                    0,
                    10,
                    &Selection {
                        years: Some((1980, 1980, unknown)),
                        ..Default::default()
                    },
                )
                .unwrap();
            let expected_ids = if unknown { vec![0, 1] } else { Vec::new() };
            assert_eq!(albums.ids, expected_ids);
            let filter = TrackFilter::from_browse(&format!(
                r#"{{"view":"tracks","mode":"years","years":[1980,1980],"alphabet":[0,26],"includeUnknownYear":{unknown},"query":""}}"#
            )).unwrap();
            let (page, histogram) = reader
                .tracks_filtered(&folder, 0, 10, &filter, true)
                .unwrap();
            assert_eq!(page.total, expected_ids.len());
            assert_eq!(page.ids, expected_ids);
            assert_eq!(
                serde_json::to_value(histogram).unwrap()["years"],
                expected_years
            );
        }
    }
}

#[test]
fn album_added_order_and_ranges_use_exact_dates_and_keep_unknowns_last() {
    use crate::{model, store, store_lock::test_support::Directory};

    let rows = [
        ("A Newer", [Some(u64::MAX), Some(u64::MAX)]),
        ("B Older", [Some(u64::MAX), Some(u64::MAX - 1)]),
        ("C Zero", [Some(0), Some(75)]),
        ("D Known", [Some(50), Some(40)]),
        ("E Missing", [None, Some(99)]),
        (
            "F Signed boundary",
            [Some(i64::MAX as u64), Some(i64::MAX as u64)],
        ),
    ];
    let mut files = Vec::new();
    let mut dates = BTreeMap::new();
    for (album, added) in rows {
        for (index, date) in added.into_iter().enumerate() {
            let path = format!("/music/{album}/{index:02}.flac");
            files.push(model::tests::track(&path, &[("album", album)], 1000));
            if let Some(date) = date {
                dates.insert(path, date);
            }
        }
    }
    let mut catalog = model::build(files, vec!["/music".into()], 42, &[]);
    catalog.file_added_at = dates;
    let directory = Directory::new("added-date-order");
    let path = directory.path().join(super::super::FILE);
    store::save_catalog_only(&catalog, &path).unwrap();
    let reader = Reader::open(&path).unwrap().unwrap();

    for (descending, expected) in [(false, [3, 5, 1, 0, 2, 4]), (true, [0, 1, 5, 3, 4, 2])] {
        let selection = Selection {
            by_added: true,
            descending,
            ..Default::default()
        };
        for (offset, id) in expected.into_iter().enumerate() {
            let page = reader.select_albums(offset, 1, &selection).unwrap();
            assert_eq!(page.total, 6);
            assert_eq!(page.ids, [id], "descending={descending}, offset={offset}");
        }
    }
    for (added, id) in [((0, 100), 3), ((i64::MAX, i64::MAX), 5)] {
        let selection = Selection {
            added: Some(added),
            ..Default::default()
        };
        let page = reader.select_albums(0, 6, &selection).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.ids, [id]);
    }
}

#[test]
fn m2_checkpoint_audit_index_preparation_recovers_an_interrupted_index_transaction() {
    use crate::{conclusions, model, store, store_lock::StoreLock};

    const CHILD_PATH: &str = "AEDE_SQLITE_INDEX_RECOVERY_TEST_PATH";
    if let Some(path) = std::env::var_os(CHILD_PATH) {
        let path = Path::new(&path);
        let _guard = StoreLock::acquire(path.parent().unwrap()).unwrap();
        let mut connection = connection(path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
        connection
            .execute_batch("PRAGMA cache_size=5; PRAGMA cache_spill=1;")
            .unwrap();
        let transaction = connection.transaction().unwrap();
        transaction.execute_batch(INDEXES).unwrap();
        // The small cache reproduces page spill during a large index migration.
        // Exit without dropping SQLite's transaction: ordinary unwinding would
        // roll back and remove the very recovery evidence this test needs.
        let journal = path.with_file_name(format!("{}-journal", super::super::FILE));
        assert!(
            std::fs::read(journal)
                .unwrap()
                .starts_with(&[0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7,])
        );
        std::process::exit(0);
    }

    let catalog = model::build(
        (0..4096)
            .map(|index| {
                model::tests::track(
                    &format!("/fictional/library/{index:05}.flac"),
                    &[
                        ("title", &format!("Fixture recording {index:05}")),
                        ("artist", "Fixture performer"),
                        ("album", "Fixture album"),
                    ],
                    10_000,
                )
            })
            .collect(),
        vec!["/fictional/library".into()],
        42,
        &[],
    );
    let mut conclusions = conclusions::Conclusions::default();
    conclusions.analyses.push(crate::analysis::FileAnalysis {
        path: "/temporarily-offline/analysed.flac".into(),
        source: "flaccompagnon".into(),
        imported_at: 41,
        result_at_ns: 9_007_199_254_740_993,
        ..Default::default()
    });
    let mut replacement = model::build(
        (0..3)
            .map(|index| {
                model::tests::track(
                    &format!("/restored/library/{index:05}.flac"),
                    &[
                        ("title", &format!("Restored recording {index}")),
                        ("artist", "Restored performer"),
                    ],
                    20_000,
                )
            })
            .collect(),
        vec!["/restored/library".into()],
        99,
        &[],
    );
    conclusions.attach(&mut replacement);
    let operations = ["migration", "save", "restore"]
        .into_iter()
        .chain(cfg!(unix).then_some("restore-unwritable"));
    let mut results = Vec::new();
    for operation in operations {
        let directory = crate::store_lock::test_support::Directory::new(operation);
        let path = directory.path().join(super::super::FILE);
        let conclusions_path = conclusions::conclusions_path(directory.path());
        let previous_revision = i64::MAX - 100;
        {
            let _guard = StoreLock::acquire(directory.path()).unwrap();
            store::save_catalog_only(&catalog, &path).unwrap();
            conclusions::save(&conclusions, &conclusions_path).unwrap();
            let connection = connection(&path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
            connection
                .execute("UPDATE catalog_header SET revision=?", [previous_revision])
                .unwrap();
            connection
                .execute_batch(
                    "DROP INDEX browse_release_artist;
                 DROP INDEX browse_credit_artist;
                 DROP INDEX browse_credit_target;
                 DROP INDEX browse_genre_target;
                 DROP INDEX browse_relation_artist;
                 DROP TABLE browse_label_release;",
                )
                .unwrap();
        }
        let conclusions_before = std::fs::read(&conclusions_path).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "store::sqlite::browse::tests::m2_checkpoint_audit_index_preparation_recovers_an_interrupted_index_transaction",
                "--nocapture",
            ])
            .env(CHILD_PATH, &path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );

        let _guard = StoreLock::acquire(directory.path()).unwrap();
        let journal = path.with_file_name(format!("{}-journal", super::super::FILE));
        let journal_before = std::fs::read(&journal).unwrap();
        let interrupted = std::fs::read(&path).unwrap();
        assert!(matches!(
            Reader::open(&path),
            Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _)))
                if code.extended_code == rusqlite::ffi::SQLITE_READONLY_ROLLBACK
        ));
        assert_eq!(std::fs::read(&path).unwrap(), interrupted);
        assert_eq!(std::fs::read(&journal).unwrap(), journal_before);

        #[cfg(unix)]
        if operation == "restore-unwritable" {
            let permissions = std::fs::metadata(&path).unwrap().permissions();
            let mut readonly = permissions.clone();
            readonly.set_readonly(true);
            std::fs::set_permissions(&path, readonly).unwrap();
            // Privileged test runners may bypass Unix mode bits. Only use this
            // failure fixture when opening this actual file for writing fails.
            if std::fs::OpenOptions::new().write(true).open(&path).is_err() {
                let result = store::restore_catalog(&replacement, &path);
                results.push((
                    operation,
                    vec![
                        result.is_err(),
                        std::fs::read(&path).unwrap() == interrupted,
                        std::fs::read(&journal).ok().as_deref() == Some(journal_before.as_slice()),
                        std::fs::read(&conclusions_path).unwrap() == conclusions_before,
                    ],
                ));
            }
            std::fs::set_permissions(&path, permissions).unwrap();
            continue;
        }

        let (publication, expected) = match operation {
            "migration" => (
                store::sqlite::migrate(directory.path()).map(|changed| {
                    assert!(!changed);
                }),
                &catalog,
            ),
            "save" => (store::save(&replacement, &path), &replacement),
            "restore" => (store::restore_catalog(&replacement, &path), &replacement),
            _ => unreachable!(),
        };
        // Observe through read-only connections; repairing here would conceal
        // a writer that published while retaining the previous main's journal.
        let recovered = store::load(&path);
        let graph_matches = recovered
            .as_ref()
            .ok()
            .and_then(|value| value.as_ref())
            .is_some_and(|value| {
                store::to_json(value) == store::to_json(expected)
                    && value.analyses == conclusions.analyses
            });
        let integrity = read_connection(&path).ok().and_then(|connection| {
            connection
                .query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
                .ok()
        });
        let revision = Reader::open(&path)
            .ok()
            .flatten()
            .map(|reader| reader.revision);
        results.push((
            operation,
            vec![
                publication.is_ok(),
                !journal.exists(),
                graph_matches,
                integrity.as_deref() == Some("ok"),
                std::fs::read(&conclusions_path).unwrap() == conclusions_before,
                revision
                    == Some(if operation == "migration" {
                        previous_revision
                    } else {
                        previous_revision + 1
                    }),
            ],
        ));

        if operation == "migration" {
            let connection = connection(&path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
            let installed: bool = connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='browse_label_release')",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(installed);
            assert_eq!(
                Reader::open(&path)
                    .unwrap()
                    .unwrap()
                    .tracks(directory.path(), 0, 3, "")
                    .unwrap()
                    .ids,
                [0, 1, 2]
            );
            let mut header = super::super::super::catalog_header(&catalog);
            header.set("format_version", (store::FORMAT_VERSION + 1).into());
            connection
                .execute(
                    "UPDATE catalog_header SET payload=?",
                    [header.to_string_compact()],
                )
                .unwrap();
            connection
                .execute_batch("DROP INDEX browse_label_key;")
                .unwrap();
            drop(connection);
            let future = std::fs::read(&path).unwrap();
            assert!(matches!(prepare(&path), Err(StoreError::Version { .. })));
            assert_eq!(std::fs::read(&path).unwrap(), future);
            std::fs::write(&path, b"unreadable SQLite catalogue").unwrap();
            assert!(prepare(&path).is_err());
            assert_eq!(
                std::fs::read(&path).unwrap(),
                b"unreadable SQLite catalogue"
            );
            assert_eq!(
                std::fs::read(&conclusions_path).unwrap(),
                conclusions_before
            );
        }
    }
    assert!(
        results
            .iter()
            .all(|(_, checks)| checks.iter().all(|check| *check)),
        "{results:?}"
    );
}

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
fn case_insensitive_artist_uuid_lookup_uses_an_index_seek() {
    let sql = Connection::open_in_memory().unwrap();
    sql.pragma_update(None, "foreign_keys", false).unwrap();
    sql.execute_batch(SCHEMA).unwrap();
    sql.execute_batch(REFERENCE_INDEXES).unwrap();
    sql.execute_batch(
        "WITH RECURSIVE sequence(id) AS (
             VALUES(0) UNION ALL SELECT id+1 FROM sequence WHERE id<1023
         )
         INSERT INTO artist(ordinal,name,sort_name,key,mbid,metadata_json)
         SELECT id,'Artist','Artist','artist'||id,printf('abcdefab-1234-4400-abcd-%012d',id),'{}'
         FROM sequence;",
    )
    .unwrap();
    let mut lookup = sql.prepare(navigation::ARTIST_UUID_LOOKUP).unwrap();
    for (uuid, expected) in [
        ("ABCDEFAB-1234-4400-ABCD-000000001023", Some(1023)),
        ("ABCDEFAB-1234-4400-ABCD-000000001024", None),
    ] {
        let id: Option<Id> = lookup
            .query_row([uuid], |row| row.get(0))
            .optional()
            .unwrap();
        assert_eq!(id, expected);
        assert_eq!(lookup.get_status(StatementStatus::FullscanStep), 0);
    }
}

#[test]
fn finding_a_late_ordinary_track_does_not_scan_other_tracks() {
    let sql = Connection::open_in_memory().unwrap();
    // Query-cost fixtures deliberately omit the rest of the graph.
    sql.pragma_update(None, "foreign_keys", false).unwrap();
    sql.execute_batch(SCHEMA).unwrap();
    sql.execute_batch(
        "WITH RECURSIVE sequence(id) AS (
             VALUES(0) UNION ALL SELECT id+1 FROM sequence WHERE id<1023
         )
         INSERT INTO catalog_row
         SELECT 'track',id,json_object('file_id',id,'recording_id',id,'title','Track') FROM sequence
         UNION ALL
         SELECT 'file',id,json_object('size',1,'mtime',1,'codec','flac','container','flac','lossless',json('true'),'has_embedded_art',json('false'),'path','/music/'||id) FROM sequence;
         INSERT INTO catalog_row VALUES
           ('file',1024,json_object('size',1,'mtime',1,'codec','flac','container','iso','lossless',json('true'),'has_embedded_art',json('false'),'path','/music/image')),
           ('track',1024,json_object('file_id',1024,'recording_id',1024,'title','Track','image_member','audio.flac')),
           ('file',1025,json_object('size',1,'mtime',1,'codec','flac','container','iso','lossless',json('true'),'has_embedded_art',json('false'),'path','/music/sacd')),
           ('track',1025,json_object('file_id',1025,'recording_id',1025,'title','Track','sacd',json_object()));",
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
    use serde_json::json;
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
                year: Some(if id == 0 { 1990 } else { 2010 }),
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
    let ids = reader
        .album_edition_representatives(std::slice::from_ref(&preferred))
        .unwrap();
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
    let grouped = reader
        .select_albums(
            0,
            1,
            &Selection {
                grouped_editions: Some(std::slice::from_ref(&preferred)),
                years: Some((1990, 1990, false)),
                by_name: true,
                alphabet_index: true,
                histogram: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(grouped.ids, vec![0]);
    assert_eq!(grouped.total, 1);
    assert_eq!(grouped.order.unwrap().alphabet.unwrap()[0].count, 1);
    assert_eq!(
        serde_json::to_value(grouped.histogram.unwrap()).unwrap(),
        json!({
            "years": [{"value":2010,"count":3}],
            "alphabet": [{"value":5,"count":1}]
        })
    );
    assert_eq!(
        reader
            .select_albums(0, 10, &Selection::default())
            .unwrap()
            .total,
        4
    );
}

#[test]
fn album_search_matches_artist_fields_independently() {
    use crate::{model, store, store_lock::test_support::Directory};

    let mut catalog = model::build(
        vec![model::tests::track(
            "/music/album/01.flac",
            &[
                ("album", "First album"),
                ("albumartist", "Blue Sky"),
                ("artist", "Blue Sky"),
            ],
            1000,
        )],
        vec!["/music".into()],
        1,
        &[],
    );
    catalog.artists[0].aliases = vec!["Ocean Dreams".into(), "Moon Beam".into()];
    let dir = Directory::new("album_search_fields");
    let path = dir.path().join(FILE);
    store::save_catalog_only(&catalog, &path).unwrap();
    let reader = Reader::open(&path).unwrap().unwrap();
    for (query, expected) in [
        ("sky blue", 0),
        ("blue sky", 1),
        ("dreams moon", 0),
        ("ocean", 1),
    ] {
        let page = reader
            .select_albums(
                0,
                1,
                &Selection {
                    query,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(page.total, expected, "{query}");
    }
}

#[test]
fn indexed_punctuation_search_filters_albums_and_artists_before_paging() {
    use crate::{model, sources, store, store_lock::test_support::Directory};

    let catalogue = model::build(
        vec![
            model::tests::track(
                "/music/first/01.flac",
                &[
                    ("album", "…Échos"),
                    ("artist", "Groupe A?"),
                    ("albumartist", "Groupe A?"),
                ],
                1000,
            ),
            model::tests::track(
                "/music/second/01.flac",
                &[
                    ("album", "Ordinary Album"),
                    ("artist", "Groupe B"),
                    ("albumartist", "Groupe B"),
                ],
                1000,
            ),
        ],
        vec!["/music".into()],
        42,
        &[],
    );
    let directory = Directory::new("literal-browse-search");
    let path = directory.path().join(super::super::FILE);
    store::save_catalog_only(&catalogue, &path).unwrap();
    let reader = Reader::open(&path).unwrap().unwrap();
    let with_alias = catalogue
        .artists
        .iter()
        .find(|row| row.name == "Groupe B")
        .unwrap();
    let mut display = sources::Sources::default();
    display.set(sources::SourceRecord {
        key: with_alias.key.clone(),
        source: sources::ARTIST_DISPLAY.into(),
        source_id: None,
        fetched_at: 42,
        confidence: sources::Confidence::Identified,
        facts: sources::Facts::Artist(sources::ArtistFacts {
            sort_name: Some("Groupe B".into()),
            aliases: vec!["Alias +++".into()],
            ..Default::default()
        }),
    });
    for (query, expected) in [("…", Some("…Échos")), ("?", Some("…Échos")), ("!!!", None)] {
        let selection = Selection {
            query,
            by_name: true,
            alphabet_index: true,
            histogram: true,
            ..Default::default()
        };
        let page = reader.select_albums(0, 1, &selection).unwrap();
        assert_eq!(page.total, usize::from(expected.is_some()), "{query}");
        let title = page
            .ids
            .first()
            .and_then(|id| page.catalog.release(*id))
            .map(|release| release.title.as_str());
        assert_eq!(title, expected, "{query}");
        assert!(
            reader
                .select_albums(1, 1, &selection)
                .unwrap()
                .ids
                .is_empty()
        );
    }
    for (query, expected) in [
        ("?", Some("Groupe A?")),
        ("+++", Some("Groupe B")),
        ("!!!", None),
    ] {
        let page = reader
            .select_artists(
                0,
                1,
                &Selection {
                    query,
                    artist_display: Some(&display),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(page.total, usize::from(expected.is_some()), "{query}");
        let name = page
            .ids
            .first()
            .and_then(|id| page.catalog.artist(*id))
            .map(|artist| artist.name.as_str());
        assert_eq!(name, expected, "{query}");
    }
}

#[test]
fn sqlite_composer_search_matches_each_selected_credit_without_changing_the_sort_key() {
    use crate::{
        model::{Artist, Credit, Release},
        store,
        store_lock::test_support::Directory,
    };

    let directory = Directory::new("composer-credit-search");
    let catalog = Catalog {
        artists: ["Ada Writer", "Zoe Writer?"]
            .into_iter()
            .enumerate()
            .map(|(id, name)| Artist {
                id: id as Id,
                name: name.into(),
                key: text::normalize(name),
                aliases: if id == 1 {
                    vec!["Une Autre Signature".into(), "#".into()]
                } else {
                    Vec::new()
                },
                ..Default::default()
            })
            .collect(),
        releases: vec![Release {
            id: 0,
            title: "Selections".into(),
            key: "selections".into(),
            folder: "/music/selections".into(),
            ..Default::default()
        }],
        credits: (0..2)
            .map(|artist_id| Credit {
                artist_id,
                entity_kind: EntityKind::Release,
                entity_id: 0,
                role: "composer".into(),
                credited_as: None,
                attributes: Vec::new(),
                began: None,
                ended: None,
                order: None,
                source: "tags".into(),
                source_id: None,
            })
            .collect(),
        ..Default::default()
    };
    let path = directory.path().join(super::super::FILE);
    store::save_catalog_only(&catalog, &path).unwrap();
    let reader = Reader::open(&path).unwrap().unwrap();
    let selection = Selection {
        composers: Some(&[]),
        query: "Zoe Writer",
        by_name: true,
        ..Default::default()
    };
    let matching = reader.select_albums(0, 10, &selection).unwrap();
    assert_eq!(matching.ids, vec![0]);
    assert_eq!(matching.order.unwrap().keys[0].name, "ada writer");
    let literal = reader
        .select_albums(
            0,
            1,
            &Selection {
                query: "?",
                ..selection
            },
        )
        .unwrap();
    assert_eq!(literal.ids, vec![0]);
    assert_eq!(literal.order.unwrap().keys[0].name, "ada writer");
    for query in ["autre signature", "#"] {
        let matching = reader
            .select_albums(0, 1, &Selection { query, ..selection })
            .unwrap();
        assert_eq!(matching.ids, vec![0], "{query}");
        assert_eq!(matching.order.unwrap().keys[0].name, "ada writer");
    }
    let names = [catalog.artists[0].key.clone()];
    let ignored = reader
        .select_albums(
            0,
            10,
            &Selection {
                composers: Some(&names),
                ..selection
            },
        )
        .unwrap();
    assert_eq!(ignored.total, 0);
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
                        chapter: None,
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
