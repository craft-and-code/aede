use super::*;
use crate::model::{ScannedFile, build};
use crate::store_lock::test_support::Directory;
use crate::tags::RawTags;

fn sample() -> Catalog {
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
