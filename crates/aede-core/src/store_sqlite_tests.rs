use super::*;
use crate::model::{ScannedFile, build};
use crate::store_lock::test_support::Directory;
use crate::tags::RawTags;

pub(super) fn sample() -> Catalog {
    let files = [
        ("first", "Échos bleus", "Marie", "Batterie"),
        ("second", "Échos rouges", "Paul", "Clavier"),
        ("third", "Suite nocturne", "Marie", "Batterie"),
    ];
    build(
        files
            .into_iter()
            .map(|(file, title, artist, comment)| {
                let mut tags = RawTags::default();
                for (key, value) in [
                    ("title", title),
                    ("artist", artist),
                    ("album", "Album original"),
                    ("comment", comment),
                ] {
                    tags.insert(key, value);
                }
                ScannedFile {
                    path: format!("/library/{file}.flac"),
                    tags,
                    size: 1,
                    mtime: 1,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }
            })
            .collect(),
        vec!["/library".to_owned()],
        42,
        &[],
    )
}

#[test]
fn sqlite_full_and_indexed_reads_refuse_duplicate_catalogue_keys() {
    let dir = Directory::new("sqlite_duplicate_catalogue_keys");
    let path = dir.path().join(FILE);
    let catalog = sample();
    save(&path, Some(&catalog), false).unwrap();
    {
        let sql = Connection::open(&path).unwrap();
        let original: String = sql
            .query_row("SELECT payload FROM catalog_header", [], |row| row.get(0))
            .unwrap();
        let duplicate = original.replacen(r#""roots":"#, r#""roots":[],"roots":"#, 1);
        assert_ne!(original, duplicate);
        sql.execute("UPDATE catalog_header SET payload=?", [&duplicate])
            .unwrap();
        assert!(matches!(load(&path), Err(StoreError::Parse(_))));
        assert!(matches!(
            browse::Reader::open(&path),
            Err(StoreError::Parse(_))
        ));
        sql.execute("UPDATE catalog_header SET payload=?", [&original])
            .unwrap();
        sql.execute(
            "UPDATE track SET metadata_json=? WHERE ordinal=0",
            [r#"{"retained":"first","retained":"second"}"#],
        )
        .unwrap();
    }
    assert!(matches!(load(&path), Err(StoreError::Parse(_))));
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    assert!(matches!(
        reader.tracks(dir.path(), 0, 1, ""),
        Err(StoreError::Parse(_))
    ));
}

#[test]
fn sqlite_full_and_indexed_reads_refuse_invalid_root_and_exclusion_paths() {
    let dir = Directory::new("sqlite_invalid_catalogue_paths");
    let catalog = sample();
    for legacy in [true, false] {
        let parent = dir.path().join(if legacy { "legacy" } else { "typed" });
        std::fs::create_dir(&parent).unwrap();
        let path = parent.join(FILE);
        if legacy {
            legacy_tests::save_fixture(&path, &catalog);
        } else {
            save(&path, Some(&catalog), false).unwrap();
        }
        let sql = Connection::open(&path).unwrap();
        for field in ["roots", "excluded"] {
            for invalid in ["", "/library/invalid\0folder"] {
                let mut header = super::super::catalog_header(&catalog);
                header.set(
                    field,
                    Json::Arr(vec!["/library/Archive".into(), invalid.into()]),
                );
                let damaged = header.to_string_compact();
                sql.execute("UPDATE catalog_header SET payload=?", [&damaged])
                    .unwrap();
                assert!(matches!(
                    load(&path),
                    Err(StoreError::Invalid(
                        "invalid catalogue root or exclusion path"
                    ))
                ));
                assert!(matches!(
                    track_window(&path, 0, 1, ""),
                    Err(StoreError::Invalid(
                        "invalid catalogue root or exclusion path"
                    ))
                ));
                if !legacy {
                    assert!(matches!(
                        browse::Reader::open(&path),
                        Err(StoreError::Invalid(
                            "invalid catalogue root or exclusion path"
                        ))
                    ));
                }
            }
        }
        sql.execute(
            "UPDATE catalog_header SET payload=?",
            [super::super::catalog_header(&catalog).to_string_compact()],
        )
        .unwrap();
        assert_eq!(load(&path).unwrap().unwrap().roots, catalog.roots);
        assert_eq!(track_window(&path, 0, 1, "").unwrap().ids, [0]);
    }
}

#[test]
fn m2_selectors_audit_track_search_uses_each_image_members_own_tags() {
    let mut catalog = sample();
    let entries = (0..2)
        .map(|index| {
            let file = &catalog.files[index];
            let mut tags = RawTags {
                fields: file.tags.clone(),
                properties: file.properties.clone(),
                ..Default::default()
            };
            tags.fields
                .insert("comment".into(), vec![format!("MemberNeedle{index}")]);
            tags.insert(&format!("memberfield{index}"), "Custom value");
            crate::data_image::Entry {
                chapter: None,
                path: format!("Album/0{index}.flac"),
                size: file.size,
                tags,
                cue: None,
            }
        })
        .collect();
    let mut image = catalog.files[0].clone();
    image.path = "/library/disc.iso".into();
    image.size = 4096;
    image.properties.container = "iso".into();
    image.tags = [("containerfield".into(), vec!["ContainerNeedle".into()])].into();
    image.data_image = Some(crate::data_image::Metadata {
        filesystem: "iso9660".into(),
        entries,
    });
    let mut ordinary = catalog.files[2].clone();
    ordinary.id = 1;
    ordinary
        .tags
        .insert("ordinaryfield".into(), vec!["OrdinaryNeedle".into()]);
    catalog.files = vec![image, ordinary];
    for (index, track) in catalog.tracks.iter_mut().enumerate() {
        track.file_id = if index < 2 { 0 } else { 1 };
        track.image_member = (index < 2).then(|| format!("Album/0{index}.flac"));
    }
    let catalog = super::super::from_json(&super::super::to_json(&catalog)).unwrap();
    let directory = Directory::new("image_member_track_search");
    let path = directory.path().join(FILE);
    super::super::save_catalog_only(&catalog, &path).unwrap();
    let loaded = super::super::load_catalog_only(&path).unwrap().unwrap();
    assert_eq!(loaded.files.len(), 2);
    assert_eq!(loaded.tracks.len(), 3);
    let cases = [
        ("MemberNeedle0", vec![0]),
        ("memberfield0", vec![0]),
        ("MemberNeedle1", vec![1]),
        ("memberfield1", vec![1]),
        ("MemberNeedle", vec![0, 1]),
        ("ContainerNeedle", vec![]),
        ("containerfield", vec![]),
        ("ordinaryfield", vec![2]),
        ("OrdinaryNeedle", vec![2]),
    ];
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    for (query, ids) in &cases {
        let needle = text::normalize(query);
        let fields: Vec<_> = loaded
            .tracks
            .iter()
            .filter(|track| {
                track_search_fields(&loaded, track)
                    .any(|field| text::normalize(field).contains(&needle))
            })
            .map(|track| track.id)
            .collect();
        let page = track_window(&path, 0, 10, query).unwrap();
        actual.push((*query, fields, page.ids, page.total));
        expected.push((*query, ids.clone(), ids.clone(), ids.len()));
    }
    assert_eq!(actual, expected);

    // A normal publication rebuilds the derived index of an older snapshot.
    let sql = Connection::open(&path).unwrap();
    sql.execute(
        "UPDATE track_text SET searchable='old container text' WHERE id<2",
        [],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO track_search(track_search) VALUES ('rebuild')",
        [],
    )
    .unwrap();
    drop(sql);
    super::super::save_catalog_only(&loaded, &path).unwrap();
    assert_eq!(track_window(&path, 0, 1, "MemberNeedle").unwrap().ids, [0]);
    assert_eq!(track_window(&path, 1, 1, "MemberNeedle").unwrap().ids, [1]);
    assert!(
        track_window(&path, 2, 1, "MemberNeedle")
            .unwrap()
            .ids
            .is_empty()
    );
}

#[test]
fn m2_storage_audit_missing_track_index_rows_cannot_shift_or_repeat_an_unfiltered_page() {
    let directory = Directory::new("catalog_sqlite_index_gap");
    let data = directory.path();
    let path = data.join(FILE);
    let catalog = sample();
    super::super::save_catalog_only(&catalog, &path).unwrap();
    assert_eq!(track_window(&path, 1, 1, "").unwrap().ids, [1]);
    assert_eq!(track_window(&path, 1, 1, "Marie").unwrap().ids, [2]);
    Connection::open(&path)
        .unwrap()
        .execute("DELETE FROM track_text WHERE id=1", [])
        .unwrap();
    let loaded = super::super::load(&path).unwrap().unwrap();
    assert_eq!(
        super::super::to_json(&loaded),
        super::super::to_json(&catalog)
    );
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    let direct = track_window(&path, 1, 1, "").map(|page| page.ids);
    let projected = reader.tracks(data, 1, 1, "").map(|page| page.ids);
    assert!(
        direct.is_err() && projected.is_err(),
        "a missing index row must not substitute track2 for track1 and repeat it on the next page: direct={direct:?}, projected={projected:?}"
    );
    assert_eq!(track_window(&path, 1, 1, "Marie").unwrap().ids, [2]);
    assert_eq!(reader.tracks(data, 1, 1, "Marie").unwrap().ids, [2]);
    assert!(track_window(&path, 3, 1, "").unwrap().ids.is_empty());
    assert!(reader.tracks(data, 3, 1, "").unwrap().ids.is_empty());
}

#[test]
fn m2_storage_audit_out_of_range_offsets_return_empty_indexed_track_pages() {
    use crate::query::browse::TrackFilter;

    let directory = Directory::new("catalog_sqlite_track_offsets");
    let data = directory.path();
    let path = data.join(FILE);
    let mut catalog = sample();
    for release in &mut catalog.releases {
        release.year = Some(1984);
    }
    super::super::save_catalog_only(&catalog, &path).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    for mode in ["none", "both"] {
        for query in ["", "ÉCHOS"] {
            for reverse in [false, true] {
                let filter = TrackFilter::from_browse(&format!(
                    r#"{{"view":"tracks","mode":"{mode}","years":[1984,1984],"alphabet":[0,26],"includeUnknownYear":true,"query":"{query}","reverse":{reverse}}}"#
                ))
                .unwrap();
                let (expected, expected_histogram) = filter.select(&catalog, true);
                for histogram in [false, true] {
                    for offset in [0, expected.len(), expected.len() + 1, usize::MAX] {
                        let context = format!(
                            "mode={mode}, query={query:?}, reverse={reverse}, histogram={histogram}, offset={offset}"
                        );
                        let (page, bins) = reader
                            .tracks_filtered(data, offset, 1, &filter, histogram)
                            .unwrap_or_else(|error| panic!("{context}: {error}"));
                        assert_eq!(page.total, expected.len(), "{context}");
                        assert_eq!(page.ids.first(), expected.get(offset), "{context}");
                        assert_eq!(
                            page.ids.len(),
                            usize::from(expected.get(offset).is_some()),
                            "{context}"
                        );
                        if histogram {
                            assert_eq!(
                                serde_json::to_value(bins).unwrap(),
                                serde_json::to_value(&expected_histogram).unwrap(),
                                "{context}"
                            );
                        } else {
                            assert!(bins.is_none(), "{context}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn m2_storage_audit_out_of_range_offsets_return_empty_artist_track_pages() {
    let directory = Directory::new("catalog_sqlite_artist_track_offsets");
    let data = directory.path();
    let path = data.join(FILE);
    let catalog = sample();
    super::super::save_catalog_only(&catalog, &path).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    let artist = &catalog.artists[0];
    for query in ["", "ÉCHOS"] {
        let complete = reader
            .artist_tracks(data, &artist.key, query, 0, 200)
            .unwrap()
            .unwrap();
        assert!(!complete.ids.is_empty());
        for offset in [0, complete.total, complete.total + 1, usize::MAX] {
            let page = reader
                .artist_tracks(data, &artist.key, query, offset, 1)
                .unwrap_or_else(|error| panic!("artist tracks {query:?}/{offset}: {error}"))
                .unwrap();
            assert_eq!(page.total, complete.total);
            assert_eq!(page.ids.first(), complete.ids.get(offset));
            assert_eq!(
                page.ids.len(),
                usize::from(complete.ids.get(offset).is_some())
            );
        }
    }
}

#[test]
fn m2_storage_audit_index_preparation_refuses_future_catalogues_before_writing() {
    let future = super::super::FORMAT_VERSION + 1;
    for version in [
        Some(future),
        Some(super::super::FORMAT_VERSION),
        Some(1),
        None,
    ] {
        let directory = Directory::new("catalog_sqlite_prepare_version");
        let data = directory.path();
        let path = data.join(FILE);
        let catalog = sample();
        save(&path, version.map(|_| &catalog), false).unwrap();
        {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute_batch("DROP INDEX browse_label_key;")
                .unwrap();
            if let Some(version) = version {
                let payload: String = connection
                    .query_row("SELECT payload FROM catalog_header", [], |row| row.get(0))
                    .unwrap();
                let mut header = json::parse(&payload).unwrap();
                header.set("format_version", version.into());
                connection
                    .execute(
                        "UPDATE catalog_header SET payload=?",
                        [header.to_string_compact()],
                    )
                    .unwrap();
            }
        }
        let before = std::fs::read(&path).unwrap();
        let prepared = browse::prepare(&path);
        let after = std::fs::read(&path).unwrap();
        if version == Some(future) {
            assert!(
                matches!(&prepared, Err(StoreError::Version { found, expected })
                    if *found == future && *expected == super::super::FORMAT_VERSION)
                    && after == before,
                "an unsupported catalogue must be refused before index migration: result={prepared:?}, database_changed={}",
                after != before
            );
        } else {
            prepared.unwrap();
            let index_exists: bool = Connection::open(&path)
                .unwrap()
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='browse_label_key')",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(index_exists, "version={version:?}");
            let reader = browse::Reader::open(&path).unwrap();
            if version.is_none() {
                assert!(
                    reader.is_none(),
                    "empty storage remains selected without a catalogue"
                );
            } else {
                assert_eq!(
                    reader.unwrap().tracks(data, 0, 3, "").unwrap().ids,
                    [0, 1, 2]
                );
            }
        }
    }
}

#[test]
fn migration_preserves_the_graph_and_original_and_publishes_updated_index_on_write() {
    let directory = Directory::new("catalog_sqlite");
    let data = directory.path();
    let legacy = super::super::catalog_path(data);
    let catalog = sample();
    super::super::save_catalog_only(&catalog, &legacy).unwrap();
    let original = std::fs::read(&legacy).unwrap();

    assert!(migrate(data).unwrap());
    assert!(!migrate(data).unwrap());
    let database = super::super::catalog_path(data);
    assert!(is_catalog(&database));
    assert_eq!(std::fs::read(legacy).unwrap(), original);
    let loaded = super::super::load(&database).unwrap().unwrap();
    assert_eq!(
        super::super::to_json(&loaded),
        super::super::to_json(&catalog)
    );
    for (search, count) in [
        ("échos", 2),
        ("ÉCHOS", 2),
        ("rouges", 1),
        ("la", 1),
        ("batterie", 2),
    ] {
        let first = track_window(&database, 0, 1, search).unwrap();
        assert_eq!(first.total, count, "{search}");
        assert_eq!(first.ids.len(), 1);
        assert_eq!(first.scanned_at, 42);
        assert!(
            track_window(&database, count, 1, search)
                .unwrap()
                .ids
                .is_empty()
        );
    }
    let first = track_window(&database, 0, 1, "échos").unwrap();
    let second = track_window(&database, 1, 1, "échos").unwrap();
    assert_ne!(first.ids, second.ids);
    assert_eq!(first.revision, second.revision);
    let mut changed = loaded;
    changed.tracks[0].title = "Enregistrement inédit".into();
    super::super::save_catalog_only(&changed, &database).unwrap();
    let published = track_window(&database, 0, 5, "inédit").unwrap();
    assert_eq!(published.ids, vec![0]);
    assert!(published.revision > first.revision);
    assert_eq!(
        super::super::load(&database).unwrap().unwrap().tracks[0].title,
        changed.tracks[0].title
    );
}

#[test]
fn reset_and_invalid_database_never_reactivate_retained_json() {
    let directory = Directory::new("catalog_sqlite");
    let data = directory.path();
    let legacy = super::super::catalog_path(data);
    super::super::save_catalog_only(&sample(), &legacy).unwrap();
    migrate(data).unwrap();
    let database = super::super::catalog_path(data);
    reset(&database).unwrap();
    assert!(legacy.is_file());
    assert!(
        super::super::load(&super::super::catalog_path(data))
            .unwrap()
            .is_none()
    );
    std::fs::write(&database, b"invalid SQLite").unwrap();
    assert!(super::super::load(&super::super::catalog_path(data)).is_err());
    assert!(migrate(data).is_err());
}

#[test]
fn an_empty_directory_can_select_sqlite_before_the_first_scan() {
    let directory = Directory::new("catalog_sqlite");
    let data = directory.path();
    assert!(migrate(data).unwrap());
    let path = super::super::catalog_path(data);
    assert!(is_catalog(&path));
    assert!(super::super::load(&path).unwrap().is_none());
    super::super::save(&sample(), &path).unwrap();
    assert_eq!(track_window(&path, 0, 50, "").unwrap().total, 3);
    assert!(!data.join(CATALOG_FILE).exists());
}

#[test]
fn losing_the_header_does_not_make_existing_rows_look_like_an_empty_catalog() {
    let directory = Directory::new("catalog_sqlite");
    let path = directory.path().join(FILE);
    super::super::save_catalog_only(&sample(), &path).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute("DELETE FROM catalog_header", [])
        .unwrap();
    assert!(matches!(
        super::super::load(&path),
        Err(StoreError::Invalid("SQLite catalog has rows but no header"))
    ));
    assert!(migrate(directory.path()).is_err());
}

#[test]
fn composer_pages_match_the_graph_for_all_credit_targets() {
    use crate::model::{Credit, EntityKind, Work};

    let directory = Directory::new("catalog_sqlite_composers");
    let path = directory.path().join(FILE);
    let mut catalog = sample();
    let track = &catalog.tracks[0];
    let release = track.release_id.unwrap();
    let recording = track.recording_id;
    let track = track.id;
    catalog.works.push(Work {
        mbid: "f7e02a3d-b6ac-4179-bb15-ec9ad327e0cf".into(),
        recording_ids: vec![recording],
        ..Work::default()
    });
    catalog.recordings[recording as usize].work_ids.push(0);
    let artist = &catalog.artists[0];
    let artist_id = artist.id;
    let selected = [artist.key.clone()];

    for (entity_kind, entity_id) in [
        (EntityKind::Release, release),
        (EntityKind::Track, track),
        (EntityKind::Recording, recording),
        (EntityKind::Work, 0),
    ] {
        catalog.credits.push(Credit {
            artist_id,
            entity_kind,
            entity_id,
            role: "composer".into(),
            credited_as: None,
            attributes: Vec::new(),
            began: None,
            ended: None,
            order: None,
            source: "tags".into(),
            source_id: None,
        });
        super::super::save_catalog_only(&catalog, &path).unwrap();
        let reader = browse::Reader::open(&path).unwrap().unwrap();
        let selection = browse::Selection {
            composers: Some(&selected),
            ..Default::default()
        };
        let window = reader.select_albums(0, 1, &selection).unwrap();
        let expected = catalog.composers_by_release();
        assert_eq!(window.total, 1, "{entity_kind:?}");
        assert_eq!(window.ids, [release]);
        assert_eq!(window.catalog.composers_by_release(), expected);
        catalog.credits.pop();
    }
}

#[test]
fn indexed_artist_search_and_initial_fold_accented_display_names() {
    let directory = Directory::new("catalog_sqlite_accents");
    let path = directory.path().join(FILE);
    let mut catalog = sample();
    let id = catalog.artists[0].id;
    catalog.artists[0].name = "Élodie".into();
    catalog.artists[0].sort_name = "Élodie".into();
    catalog.artists[0].aliases = vec!["chanteuse".into()];
    catalog.releases[0].album_artist_id = Some(id);
    catalog.releases[0].year = Some(1984);
    let release = catalog.releases[0].id;
    super::super::save_catalog_only(&catalog, &path).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    let selection = browse::Selection {
        query: "ÉLODIE",
        by_name: true,
        alphabet: Some((5, 5)),
        ..Default::default()
    };
    let result = reader.select_artists(0, 50, &selection).unwrap();
    assert_eq!(result.ids, vec![id]);
    assert_eq!(result.total, 1);
    let alias = browse::Selection {
        query: "Chanteûse",
        ..Default::default()
    };
    assert_eq!(reader.select_artists(0, 1, &alias).unwrap().ids, [id]);
    assert_eq!(reader.select_albums(0, 1, &alias).unwrap().ids, [release]);
    let year = browse::Selection {
        query: "1984",
        ..Default::default()
    };
    assert_eq!(reader.select_albums(0, 1, &year).unwrap().ids, [release]);
}

#[test]
fn indexed_artist_search_keeps_original_and_administrator_entered_names() {
    use crate::sources::{ARTIST_DISPLAY, ArtistFacts, Confidence, Facts, SourceRecord, Sources};

    let directory = Directory::new("catalog_sqlite_artist_display_names");
    let path = directory.path().join(FILE);
    let mut catalog = sample();
    let artist = &mut catalog.artists[0];
    let id = artist.id;
    artist.sort_name = "Ancien Classement".into();
    artist.aliases = vec!["Alias local".into()];
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: artist.key.clone(),
        source: ARTIST_DISPLAY.into(),
        source_id: None,
        fetched_at: 20,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            sort_name: Some("Classement actuel".into()),
            aliases: vec!["Côte Ouest".into(), "Nouvelle Scène".into()],
            ..Default::default()
        }),
    });
    super::super::save_catalog_only(&catalog, &path).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    for query in [
        "ancien classement",
        "alias local",
        "classement actuel",
        "cote ouest",
        "nouvelle scene",
    ] {
        let selection = browse::Selection {
            query,
            artist_display: Some(&sources),
            by_name: true,
            ..Default::default()
        };
        let page = reader.select_artists(0, 1, &selection).unwrap();
        assert_eq!(page.total, 1, "{query}");
        assert_eq!(page.ids, [id], "{query}");
        let end = reader.select_artists(1, 1, &selection).unwrap();
        assert_eq!(end.total, 1, "{query}");
        assert!(end.ids.is_empty(), "{query}");
    }
}

#[test]
fn indexed_artist_pages_resolve_the_same_musicbrainz_references_as_the_graph() {
    use crate::user::EntityRef;

    let directory = Directory::new("catalog_sqlite_artist_reference");
    let path = directory.path().join(FILE);
    let mut catalog = sample();
    let mbid = "f7e02a3d-b6ac-4179-bb15-ec9ad327e0cf";
    let key = format!("mbid:{mbid}");
    let reference = EntityRef::new(EntityKind::Artist, &key);
    let expected = catalog.artists[0].id;
    catalog.artists[0].mbid = Some(mbid.into());
    let batch = [key.clone(), catalog.artists[0].key.clone()];
    assert_ne!(batch[0], batch[1]);

    for ambiguous in [false, true] {
        if ambiguous {
            catalog.artists[1].mbid = Some(mbid.into());
        }
        save(&path, Some(&catalog), ambiguous).unwrap();
        let reader = browse::Reader::open(&path).unwrap().unwrap();
        let exact = browse::Selection {
            reference: Some(&key),
            ..Default::default()
        };
        assert_eq!(
            reference.resolve(&catalog),
            (!ambiguous).then_some(expected)
        );
        let page = reader.select_artists(0, 5, &exact).unwrap();
        assert_eq!(page.ids.first().copied(), reference.resolve(&catalog));
        assert_eq!(page.total, usize::from(!ambiguous));
        let multiple = browse::Selection {
            references: Some(&batch),
            ..Default::default()
        };
        let page = reader.select_artists(0, 5, &multiple).unwrap();
        assert_eq!(page.ids, [expected]);
        assert_eq!(page.total, 1);
    }
}

#[test]
fn indexed_label_metadata_loads_only_the_requested_identity() {
    use crate::model::Label;

    let directory = Directory::new("catalog_sqlite_label_metadata");
    let path = directory.path().join(FILE);
    let mut catalog = sample();
    catalog.labels = (0..3)
        .map(|id| Label {
            id,
            name: format!("Label {id}"),
            key: format!("label {id}"),
            ..Default::default()
        })
        .collect();
    catalog.releases[0].label_ids = vec![2];
    save(&path, Some(&catalog), false).unwrap();
    connection(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .unwrap()
        .execute_batch("DROP INDEX IF EXISTS browse_label_key;")
        .unwrap();
    browse::prepare(&path).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    let page = reader.label_metadata("label 2").unwrap();
    assert_eq!(page.labels.len(), 1);
    assert_eq!(page.label(2).unwrap().name, "Label 2");
    assert!(page.releases.is_empty());
    assert!(reader.label_metadata("unknown").unwrap().labels.is_empty());
}

#[test]
fn indexed_label_albums_are_ordered_before_pagination() {
    use crate::model::Label;

    let directory = Directory::new("catalog_sqlite_label_order");
    let path = directory.path().join(FILE);
    let mut catalog = sample();
    assert!(catalog.releases.len() >= 2);
    catalog.labels.push(Label {
        name: "Label".into(),
        key: "label".into(),
        ..Default::default()
    });
    catalog.releases[0].year = None;
    catalog.releases[1].year = Some(1974);
    catalog.releases[0].label_ids = vec![0];
    catalog.releases[1].label_ids = vec![0];
    save(&path, Some(&catalog), false).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    let selection = browse::Selection {
        label: Some("label"),
        chronological: true,
        ..Default::default()
    };
    for (offset, expected) in [1, 0].into_iter().enumerate() {
        let page = reader.select_albums(offset, 1, &selection).unwrap();
        assert_eq!(page.ids, [expected]);
        assert_eq!(page.total, 2);
    }
    let explicit_catalogue_order = browse::Selection {
        chronological: false,
        ..selection
    };
    let page = reader
        .select_albums(0, 2, &explicit_catalogue_order)
        .unwrap();
    assert_eq!(page.ids, [0, 1]);
}

#[test]
fn indexed_track_rails_match_saved_rules_and_count_the_other_dimension() {
    use crate::query::browse::TrackFilter;

    let directory = Directory::new("catalog_sqlite_track_rails");
    let mut catalog = sample();
    catalog.releases[0].year = Some(1984);
    let dated = catalog.releases[0].id;
    catalog.tracks[0].release_id = Some(dated);
    let credited = catalog.tracks[0].id;
    catalog.credits.push(crate::model::Credit {
        artist_id: catalog.artists[0].id,
        entity_kind: EntityKind::Track,
        entity_id: credited,
        role: "theremin".into(),
        credited_as: None,
        attributes: Vec::new(),
        began: None,
        ended: None,
        order: None,
        source: "tags".into(),
        source_id: None,
    });
    let db = directory.path().join(FILE);
    save(&db, Some(&catalog), false).unwrap();

    // Pre-existing SQLite publications acquire the derived indexes without a rescan.
    connection(&db, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .unwrap()
        .execute_batch(
            "DROP TABLE browse_track_navigation; DROP TABLE browse_track_bins;
            DROP TABLE browse_biography_name; DROP INDEX browse_artist_mbid;
            DROP INDEX browse_file_path; DROP INDEX browse_track_file;",
        )
        .unwrap();
    browse::prepare(&db).unwrap();
    browse::prepare(&db).unwrap();
    let reader = browse::Reader::open(&db).unwrap().unwrap();
    for (mode, start, end, unknown, query) in [
        ("none", 0, 26, true, ""),
        ("none", 0, 26, true, "ÉCHOS"),
        ("none", 0, 26, true, "batterie"),
        ("none", 0, 26, true, "comment"),
        ("none", 0, 26, true, "Marie"),
        ("none", 0, 26, true, "theremin"),
        ("both", 0, 0, false, ""),
        ("both", 5, 5, false, ""),
        ("alphabet", 5, 5, true, "inconnu"),
    ] {
        let filter = TrackFilter::from_browse(&format!(
            r#"{{"view":"tracks","mode":"{mode}","years":[1984,1984],"alphabet":[{start},{end}],"includeUnknownYear":{unknown},"query":"{query}","reverse":true}}"#
        )).unwrap();
        let (expected, bins) = filter.select(&catalog, true);
        if query == "theremin" {
            assert_eq!(expected, [credited]);
        }
        for offset in 0..=catalog.tracks.len() {
            let (page, actual) = reader
                .tracks_filtered(directory.path(), offset, 1, &filter, offset == 0)
                .unwrap();
            assert_eq!(page.total, expected.len(), "{mode} / {query}");
            assert_eq!(page.ids.first(), expected.get(offset));
            if offset == 0 {
                assert_eq!(
                    serde_json::to_value(actual).unwrap(),
                    serde_json::to_value(&bins).unwrap()
                );
            }
        }
    }
}

#[test]
fn indexed_biography_reads_names_aliases_context_and_years_from_the_same_catalogue() {
    let directory = Directory::new("catalog_sqlite_biography");
    let mut catalog = sample();
    catalog.tracks[0].title = "Échos bleus (live)".into();
    let no_partial = catalog
        .tracks
        .iter()
        .find(|t| t.title == "Échos rouges")
        .unwrap()
        .id;
    assert_ne!(catalog.tracks[0].id, no_partial);
    catalog.releases[0].year = Some(1984);
    let db = directory.path().join(FILE);
    save(&db, Some(&catalog), false).unwrap();
    let reader = browse::Reader::open(&db).unwrap().unwrap();
    let prose = "Marie a joué « Échos bleus » en 1984. SuperPaul use des échos rougesâtres.";
    let indexed = serde_json::to_value(reader.biography(prose).unwrap()).unwrap();
    let resident = serde_json::to_value(browse::biography(&catalog, prose)).unwrap();
    assert_eq!(indexed, resident);
    assert_eq!(indexed["tracks"].as_array().unwrap().len(), 1);
    assert_eq!(indexed["tracks"][0]["title"], "Échos bleus (live)");
    assert_eq!(indexed["years"], serde_json::json!([1984]));
    assert!(
        indexed["artists"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "Marie" && row["mentioned"] == true)
    );
}

#[test]
fn artwork_lookup_resolves_release_identity_without_loading_its_tracks_or_files() {
    let directory = Directory::new("catalog_sqlite_cover");
    let path = directory.path().join(FILE);
    let mut catalog = sample();
    let release = &mut catalog.releases[0];
    release.folder = "/library/artist/album".into();
    release.cover_path = Some("/library/artist/album/cover.png".into());
    let reference = crate::user::EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    super::super::save_catalog_only(&catalog, &path).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    let projected = reader
        .release_artwork(&format!("{}/CD1", reference.key))
        .unwrap();
    let loaded = projected.release(0).unwrap();
    assert_eq!(loaded.cover_path, catalog.releases[0].cover_path);
    assert_eq!(reference.resolve(&projected), Some(0));
    assert!(projected.tracks.is_empty());
    assert!(projected.files.is_empty());
    assert!(
        reader
            .release_artwork("unknown")
            .unwrap()
            .releases
            .is_empty()
    );
}

#[test]
fn indexed_history_preserves_pending_editions_and_exact_discography_trophies() {
    use crate::user::{EntityRef, Play, UserData};

    let directory = Directory::new("catalog_sqlite_history_evidence");
    let path = directory.path().join(FILE);
    let catalog = build(
        [
            ("/library/alpha/one.flac", "Alpha", "Artist"),
            ("/library/alpha/two.flac", "Alpha", "Artist"),
            ("/library/beta/one.flac", "Beta", "Artist"),
            ("/library/gamma/one.flac", "Gamma", "Other"),
        ]
        .into_iter()
        .map(|(path, album, artist)| {
            let mut tags = RawTags::default();
            tags.insert("album", album);
            tags.insert("albumartist", artist);
            tags.insert("artist", artist);
            ScannedFile {
                path: path.into(),
                tags,
                size: 1,
                mtime: 1,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect(),
        vec!["/library".into()],
        42,
        &[],
    );
    let track = |suffix| EntityRef::new(EntityKind::Track, format!("/library/{suffix}"));
    let alpha_one = track("alpha/one.flac");
    let alpha_two = track("alpha/two.flac");
    let beta_one = track("beta/one.flac");
    let gamma_one = track("gamma/one.flac");
    let alpha = catalog
        .releases
        .iter()
        .find(|r| r.title == "Alpha")
        .unwrap();
    let alpha = EntityRef::of(&catalog, EntityKind::Release, alpha.id).unwrap();
    save(&path, Some(&catalog), false).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    let mut data = UserData::default();
    crate::listen_later::set(&catalog, &mut data, "alice", &alpha, true, 1).unwrap();

    let read = reader
        .annotation_target_evidence(&data, "alice", &gamma_one, None)
        .unwrap()
        .unwrap();
    assert_eq!(read.files.len(), 1);
    assert_eq!(gamma_one.resolve(&read), gamma_one.resolve(&catalog));
    let mut annotated = UserData::default();
    annotated.entry("bob", &beta_one, 4).loved = true;
    let write = reader
        .annotation_target_evidence(&annotated, "alice", &gamma_one, Some(directory.path()))
        .unwrap()
        .unwrap();
    assert_eq!(write.files.len(), 2);
    assert_eq!(
        write.releases.len(),
        3,
        "include sibling releases for trophies"
    );
    let mut full = annotated.clone();
    crate::user::reconcile(&mut full, &catalog);
    crate::user::reconcile(&mut annotated, &write);
    assert_eq!(
        crate::user::to_json(&full),
        crate::user::to_json(&annotated)
    );
    let mut missing = full.clone();
    missing.track_identities[0].path = "/old/moved.flac".into();
    missing.annotations[0]
        .target
        .key
        .clone_from(&missing.track_identities[0].path);
    assert!(
        reader
            .annotation_target_evidence(&missing, "bob", &beta_one, None)
            .unwrap()
            .is_none()
    );

    let evidence = reader
        .history_evidence(
            std::slice::from_ref(&alpha_one),
            &[],
            std::slice::from_ref(&alpha),
        )
        .unwrap();
    crate::listen_later::observe(
        &evidence,
        &mut data,
        "alice",
        &alpha_one,
        2,
        &[[0, 42]],
        Some(42),
    );
    assert_eq!(
        data.listen_later.iter().count(),
        1,
        "an unheard member prevents retirement"
    );

    let evidence = reader
        .history_evidence(
            std::slice::from_ref(&alpha_two),
            std::slice::from_ref(&alpha_one),
            std::slice::from_ref(&alpha),
        )
        .unwrap();
    assert!(beta_one.resolve(&evidence).is_none());
    assert!(gamma_one.resolve(&evidence).is_none());
    crate::listen_later::observe(
        &evidence,
        &mut data,
        "alice",
        &alpha_two,
        2,
        &[[0, 42]],
        Some(42),
    );
    assert_eq!(data.listen_later.iter().count(), 0);
    let report = |catalog: &Catalog, mut data: UserData| {
        crate::achievements::refresh(catalog, &mut data, "alice", false, 10).unwrap()
    };
    let indexed = report(&evidence, data.clone());
    assert_eq!(indexed, report(&catalog, data.clone()));
    assert_eq!(
        indexed["unlocked"], 1,
        "the other unheard edition prevents a discography trophy"
    );

    let evidence = reader
        .history_evidence(
            std::slice::from_ref(&beta_one),
            &[alpha_one, alpha_two],
            &[],
        )
        .unwrap();
    data.record_play(Play {
        owner: "alice".into(),
        track: beta_one,
        at: 2,
        ms_played: 42,
        position_ms: Some(42),
        completed: true,
    });
    let indexed = report(&evidence, data.clone());
    assert_eq!(indexed, report(&catalog, data));
    assert_eq!(indexed["unlocked"], 3);
}

#[test]
fn indexed_history_does_not_resolve_an_ambiguous_legacy_disc_folder() {
    use crate::model::tests::track;
    use crate::user::EntityRef;

    let directory = Directory::new("catalog_sqlite_history_legacy_disc");
    let path = directory.path().join(FILE);
    let tags = &[("album", "Same title"), ("albumartist", "Artist")];
    let mut catalog = build(
        vec![
            track("/library/first/one.flac", tags, 42),
            track("/library/second/two.flac", tags, 42),
        ],
        vec!["/library".into()],
        42,
        &[],
    );
    for release in &mut catalog.releases {
        release.folder = "/library/merged".into();
    }
    assert_eq!(catalog.releases.len(), 2);
    let target = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let alias = EntityRef::new(EntityKind::Release, format!("{}/CD1", target.key));
    let current = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    assert!(alias.resolve(&catalog).is_none());
    save(&path, Some(&catalog), false).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    let evidence = reader
        .history_evidence(&[current], &[], std::slice::from_ref(&alias))
        .unwrap();
    assert!(alias.resolve(&evidence).is_none());
}

#[test]
fn indexed_history_reattaches_a_moved_count_before_the_first_new_play() {
    use crate::user::{EntityRef, Play, UserData};
    let directory = Directory::new("catalog_sqlite_history_relocation");
    let path = directory.path().join(FILE);
    let old_path = "/old/song.flac";
    let new_path = "/new/song.flac";
    let other_path = "/copy/song.flac";
    let library = |paths: &[&str]| {
        build(
            paths
                .iter()
                .map(|path| {
                    let mut file = crate::model::tests::track(path, &[("title", "Song")], 1000);
                    file.mtime = 1;
                    file
                })
                .collect(),
            vec![],
            42,
            &[],
        )
    };
    let old_catalog = library(&[old_path]);
    let from = EntityRef::new(EntityKind::Track, old_path);
    let to = EntityRef::new(EntityKind::Track, new_path);
    let mut original = UserData::default();
    original.record_play(Play {
        owner: "alice".into(),
        track: from.clone(),
        at: 1,
        ms_played: 700,
        position_ms: Some(700),
        completed: true,
    });
    original.entry("bob", &from, 1).note = Some("private to Bob".into());
    crate::user::reconcile(&mut original, &old_catalog);

    let current = library(&[new_path]);
    save(&path, Some(&current), false).unwrap();
    let mut data = original.clone();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    assert!(
        reader
            .reattach_played_tracks(&mut data, "alice", &[&current.files[0]], directory.path())
            .unwrap()
    );
    assert_eq!(data.play_count("alice", &from), 0);
    assert_eq!(data.play_count("alice", &to), 1);
    assert_eq!(data.plays[0].track, to);
    assert!(data.find("bob", &from).is_some());
    assert!(data.find("bob", &to).is_none());
    let mut undone = original.clone();
    let relink = undone.relink("alice", &from, &to, &current, 2).unwrap();
    undone.undo_relink("alice", relink, 3).unwrap();
    assert!(
        !reader
            .reattach_played_tracks(&mut undone, "alice", &[&current.files[0]], directory.path())
            .unwrap()
    );
    assert_eq!(undone.play_count("alice", &from), 1);
    let mut fingerprinted = original.clone();
    fingerprinted.track_identities[0].fingerprint = Some("expected".into());
    assert!(
        !reader
            .reattach_played_tracks(
                &mut fingerprinted,
                "alice",
                &[&current.files[0]],
                directory.path()
            )
            .unwrap()
    );
    assert_eq!(fingerprinted.play_count("alice", &from), 1);
    let mut fingerprint_catalog = current.clone();
    fingerprint_catalog.files[0].fingerprint = Some(crate::fingerprint::Fingerprint {
        data: "expected".into(),
        seconds: 1,
    });
    crate::conclusions::save(
        &crate::conclusions::Conclusions::from_catalog(&fingerprint_catalog),
        &crate::conclusions::conclusions_path(directory.path()),
    )
    .unwrap();
    assert!(
        reader
            .reattach_played_tracks(
                &mut fingerprinted,
                "alice",
                &[&current.files[0]],
                directory.path()
            )
            .unwrap()
    );
    assert_eq!(fingerprinted.play_count("alice", &to), 1);
    fingerprinted.remember_played_file(&current.files[0]);
    assert!(fingerprinted.track_identities.iter().any(|identity| {
        identity.path == new_path && identity.fingerprint.as_deref() == Some("expected")
    }));
    drop(reader);

    for second in [old_path, other_path] {
        let current = library(&[new_path, second]);
        save(&path, Some(&current), true).unwrap();
        let reader = browse::Reader::open(&path).unwrap().unwrap();
        let played = current
            .files
            .iter()
            .find(|file| file.path == new_path)
            .unwrap();
        let mut data = original.clone();
        assert!(
            !reader
                .reattach_played_tracks(&mut data, "alice", &[played], directory.path())
                .unwrap()
        );
        assert_eq!(data.play_count("alice", &from), 1);
        assert_eq!(data.play_count("alice", &to), 0);
    }
}

#[test]
fn artwork_lookup_without_a_sidecar_stops_at_the_first_file_carrying_a_picture() {
    let directory = Directory::new("catalog_sqlite_embedded_cover");
    let path = directory.path().join(FILE);
    let mut catalog = sample();
    let release = catalog.releases[0].clone();
    catalog.releases[0].cover_path = None;
    let track = catalog.track(release.track_ids[0]).unwrap().clone();
    for file in &mut catalog.files {
        file.has_embedded_art = file.id == track.file_id;
    }
    let reference = crate::user::EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    super::super::save_catalog_only(&catalog, &path).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    let projected = reader.release_artwork(&reference.key).unwrap();
    let found = projected
        .embedded_cover_track(projected.release(0).unwrap())
        .unwrap();
    assert_eq!(found.id, track.id);
    assert_eq!(projected.tracks.len(), 1);
    assert_eq!(projected.files.len(), 1);
}

#[test]
fn embedded_cover_lookup_skips_image_members_and_loads_only_the_selected_source() {
    let mut catalog = build(
        ["01", "02", "03"]
            .into_iter()
            .map(|name| {
                let mut tags = RawTags::default();
                for (key, value) in [
                    ("title", name),
                    ("artist", "Artist"),
                    ("albumartist", "Artist"),
                    ("album", "Album"),
                ] {
                    tags.insert(key, value);
                }
                ScannedFile {
                    path: format!("/library/{name}.flac"),
                    tags,
                    size: 1,
                    mtime: 1,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }
            })
            .collect(),
        vec!["/library".into()],
        1,
        &[],
    );
    let [member, uncovered, ordinary]: [Id; 3] =
        catalog.releases[0].track_ids.clone().try_into().unwrap();
    let image_id = catalog.track(member).unwrap().file_id;
    let audio_id = catalog.track(ordinary).unwrap().file_id;
    let entry = "Album/01.flac";
    catalog
        .tracks
        .iter_mut()
        .find(|row| row.id == member)
        .unwrap()
        .image_member = Some(entry.into());
    let image = catalog
        .files
        .iter_mut()
        .find(|row| row.id == image_id)
        .unwrap();
    image.path = "/library/01.iso".into();
    image.data_image = Some(crate::data_image::Metadata {
        filesystem: "iso9660".into(),
        entries: vec![crate::data_image::Entry {
            chapter: None,
            path: entry.into(),
            size: 1,
            tags: RawTags::default(),
            cue: None,
        }],
    });
    image.has_embedded_art = true;
    catalog
        .files
        .iter_mut()
        .find(|row| row.id == audio_id)
        .unwrap()
        .has_embedded_art = true;
    let reference = crate::user::EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    assert_eq!(
        catalog
            .embedded_cover_track(&catalog.releases[0])
            .unwrap()
            .id,
        ordinary
    );

    let directory = Directory::new("catalog_sqlite_ordinary_embedded_cover");
    let path = directory.path().join(FILE);
    super::super::save_catalog_only(&catalog, &path).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    let projected = reader.release_artwork(&reference.key).unwrap();
    assert_eq!(
        projected
            .embedded_cover_track(projected.release(0).unwrap())
            .unwrap()
            .id,
        ordinary
    );
    assert_eq!(projected.tracks.len(), 1);
    assert!(projected.track(uncovered).is_none());
    assert_eq!(projected.files.len(), 1);

    assert!(reader.artists(0, 1).unwrap().catalog.files.is_empty());
    let principal = reader
        .select_artists(
            0,
            1,
            &browse::Selection {
                principal: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(principal.catalog.files.len(), 1);
    assert!(principal.catalog.track(ordinary).is_some());
}

#[test]
fn annotation_write_cannot_make_an_ambiguous_artist_reference_unique() {
    use crate::user::{EntityRef, UserData};
    let directory = Directory::new("annotation_ambiguous_artist");
    let path = directory.path().join(FILE);
    let mut catalog = sample();
    let mbid = "f7e02a3d-b6ac-4179-bb15-ec9ad327e0cf";
    catalog.artists[0].mbid = Some(mbid.into());
    catalog.artists[1].mbid = Some(mbid.into());
    let alias = EntityRef::new(EntityKind::Artist, format!("mbid:{mbid}"));
    let artist = EntityRef::of(&catalog, EntityKind::Artist, catalog.artists[0].id).unwrap();
    assert!(alias.resolve(&catalog).is_none());
    let mut data = UserData::default();
    data.entry("alice", &alias, 1).note = Some("Unresolved credit".into());
    save(&path, Some(&catalog), false).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    assert!(
        reader
            .annotation_target_evidence(&data, "bob", &artist, Some(directory.path()))
            .unwrap()
            .is_none()
    );
    crate::user::reconcile(&mut data, &catalog);
    assert!(data.find("alice", &alias).is_some());
}
