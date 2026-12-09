use super::*;
use crate::store_lock::test_support::Directory;

fn legacy(path: &Path, catalog: &Catalog) {
    legacy_tests::save_fixture(path, catalog);
}

#[test]
fn legacy_upgrade_preserves_graph_personal_json_unknown_metadata_and_backup() {
    let dir = Directory::new("normalized_catalogue");
    let path = dir.path().join(FILE);
    let catalog = tests::sample();
    legacy(&path, &catalog);
    let sql = Connection::open(&path).unwrap();
    sql.execute("UPDATE catalog_row SET payload=json_set(payload,'$.future_metadata',json('{\"retained\":null}')) WHERE kind='artist'",[]).unwrap();
    drop(sql);
    let stores = [
        "user.json",
        "accounts.json",
        "parental.json",
        "sources.json",
    ];
    for store in stores {
        std::fs::write(dir.path().join(store), format!("private {store}\n")).unwrap();
    }
    assert!(migrate(dir.path()).unwrap());
    assert_eq!(
        super::super::to_json(&load(&path).unwrap().unwrap()),
        super::super::to_json(&catalog)
    );
    let sql = read_connection(&path).unwrap();
    let value: String = sql
        .query_row("SELECT metadata_json FROM artist LIMIT 1", [], |r| r.get(0))
        .unwrap();
    assert!(value.contains("future_metadata"));
    for store in stores {
        assert_eq!(
            std::fs::read_to_string(dir.path().join(store)).unwrap(),
            format!("private {store}\n")
        );
    }
    let backup = dir.path().join("catalog-v1-0.sqlite3.bak");
    assert_eq!(
        super::super::to_json(&load(&backup).unwrap().unwrap()),
        super::super::to_json(&catalog)
    );
    assert!(!migrate(dir.path()).unwrap());
    assert!(!dir.path().join("catalog-v1-1.sqlite3.bak").exists());
    assert_eq!(
        sql.query_row("SELECT revision FROM catalog_header", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        12345
    );
}

#[test]
fn dedicated_tables_keep_tags_json_and_enforce_links() {
    let dir = Directory::new("normalized_catalogue");
    let path = dir.path().join(FILE);
    let catalog = tests::sample();
    save(&path, Some(&catalog), false).unwrap();
    let sql = connection(&path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
    sql.pragma_update(None, "foreign_keys", true).unwrap();
    assert_eq!(
        sql.query_row(
            "SELECT type FROM sqlite_schema WHERE name='catalog_row'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "view"
    );
    assert_eq!(
        sql.query_row("SELECT count(*) FROM track", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        3
    );
    let metadata: String = sql
        .query_row("SELECT metadata_json FROM file WHERE ordinal=0", [], |r| {
            r.get(0)
        })
        .unwrap();
    let value = json::parse(&metadata).unwrap();
    assert!(value.get("tags").is_some());
    assert!(value.get("path").is_none());
    assert!(
        sql.execute("UPDATE track SET file_id=999 WHERE ordinal=0", [])
            .is_err()
    );
    normalized::validate(&sql).unwrap();
}

#[test]
fn future_or_invalid_legacy_catalogue_is_unchanged() {
    for future in [true, false] {
        let dir = Directory::new("normalized_catalogue");
        let path = dir.path().join(FILE);
        legacy(&path, &tests::sample());
        let sql = Connection::open(&path).unwrap();
        if future {
            sql.execute(
                "UPDATE catalog_header SET payload=json_set(payload,'$.format_version',999)",
                [],
            )
            .unwrap();
        } else {
            sql.execute("UPDATE catalog_row SET payload=json_set(payload,'$.file_id',999) WHERE kind='track'",[]).unwrap();
        }
        drop(sql);
        let original = std::fs::read(&path).unwrap();
        assert!(migrate(dir.path()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(!dir.path().join("catalog-v1-0.sqlite3.bak").exists());
    }
}

#[test]
fn all_graph_families_and_ordered_links_survive_upgrade() {
    use crate::model::{Genre, GenreLink, Label, ReleaseGroup, Work};
    let dir = Directory::new("normalized_graph");
    let path = dir.path().join(FILE);
    let mut catalog = tests::sample();
    catalog.artists[0].aliases = vec!["Alias second".into(), "Alias first".into()];
    catalog.labels.push(Label {
        name: "Independent".into(),
        key: "independent".into(),
        ..Default::default()
    });
    catalog.genres.push(Genre {
        name: "Rock".into(),
        key: "rock".into(),
        ..Default::default()
    });
    let releases = catalog.releases.iter().map(|r| r.id).rev().collect();
    catalog.release_groups.push(ReleaseGroup {
        title: "Editions".into(),
        key: "editions".into(),
        mbid: "group-identifier".into(),
        release_ids: releases,
        ..Default::default()
    });
    for release in &mut catalog.releases {
        release.label_ids = vec![0, 0];
        release.track_ids.reverse();
        release.release_group_id = Some(0);
        release.release_group_mbid = Some("group-identifier".into());
        catalog.genre_links.push(GenreLink {
            genre_id: 0,
            entity_kind: EntityKind::Release,
            entity_id: release.id,
        });
    }
    let recordings = catalog.recordings.iter().map(|r| r.id).rev().collect();
    catalog.works.push(Work {
        title: "Composition".into(),
        key: "composition".into(),
        mbid: "work-identifier".into(),
        recording_ids: recordings,
        ..Default::default()
    });
    for recording in &mut catalog.recordings {
        recording.work_ids = vec![0, 0];
        recording.track_ids.reverse();
    }
    let expected = super::super::to_json(&catalog);
    super::super::from_json(&expected).unwrap();
    legacy(&path, &catalog);
    migrate(dir.path()).unwrap();
    assert_eq!(
        super::super::to_json(&load(&path).unwrap().unwrap()),
        expected
    );
}

#[test]
fn failed_schema_upgrade_rolls_back_and_can_be_retried_without_replacing_backups() {
    let dir = Directory::new("normalized_rollback");
    let path = dir.path().join(FILE);
    let catalog = tests::sample();
    legacy(&path, &catalog);
    let sql = Connection::open(&path).unwrap();
    sql.execute_batch("CREATE TABLE file(blocker TEXT)")
        .unwrap();
    drop(sql);
    let before = std::fs::read(&path).unwrap();
    assert!(migrate(dir.path()).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let first = std::fs::read(dir.path().join("catalog-v1-0.sqlite3.bak")).unwrap();
    let sql = Connection::open(&path).unwrap();
    sql.execute_batch("DROP TABLE file").unwrap();
    drop(sql);
    assert!(migrate(dir.path()).unwrap());
    assert_eq!(
        std::fs::read(dir.path().join("catalog-v1-0.sqlite3.bak")).unwrap(),
        first
    );
    assert_eq!(
        super::super::to_json(&load(&path).unwrap().unwrap()),
        super::super::to_json(&catalog)
    );
}

#[test]
fn wal_backup_includes_committed_rows_and_existing_readers_keep_their_snapshot() {
    let dir = Directory::new("normalized_wal");
    let path = dir.path().join(FILE);
    let catalog = tests::sample();
    legacy(&path, &catalog);
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch("PRAGMA journal_mode=WAL; UPDATE catalog_header SET revision=67890;")
        .unwrap();
    let reader = read_connection(&path).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    assert!(load_on(&reader).unwrap().is_some());
    assert!(migrate(dir.path()).unwrap());
    assert_eq!(
        reader
            .pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        super::super::to_json(&load_on(&reader).unwrap().unwrap()),
        super::super::to_json(&catalog)
    );
    let backup = Connection::open(dir.path().join("catalog-v1-0.sqlite3.bak")).unwrap();
    assert_eq!(
        backup
            .query_row("SELECT revision FROM catalog_header", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        67890
    );
    drop(reader);
    drop(writer);
    assert_eq!(
        super::super::to_json(&load(&path).unwrap().unwrap()),
        super::super::to_json(&catalog)
    );
}

#[test]
fn account_owned_favourites_ratings_and_notes_keep_the_same_references_and_json() {
    use crate::user::{self, Annotation, EntityRef, UserData};
    let dir = Directory::new("normalized_personal_refs");
    let path = dir.path().join(FILE);
    let catalog = tests::sample();
    legacy(&path, &catalog);
    let target = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let personal = UserData {
        annotations: vec![
            Annotation {
                owner: user::LOCAL_USER.into(),
                target: target.clone(),
                loved: true,
                rating: Some(5),
                note: Some("Personal review kept outside the catalogue".into()),
                ..Default::default()
            },
            Annotation {
                owner: "second-account".into(),
                target: target.clone(),
                note: Some("An independent opinion".into()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let user_path = user::user_path(dir.path());
    user::save(&personal, &user_path).unwrap();
    let before = std::fs::read(&user_path).unwrap();
    migrate(dir.path()).unwrap();
    assert_eq!(std::fs::read(&user_path).unwrap(), before);
    let after = user::load(&user_path).unwrap().unwrap();
    assert_eq!(user::to_json(&personal), user::to_json(&after));
    let migrated = load(&path).unwrap().unwrap();
    assert_eq!(target.resolve(&migrated), Some(0));
}

#[test]
fn normalized_constraints_and_reader_refuse_malformed_scalars_and_links() {
    let dir = Directory::new("normalized_admission");
    let path = dir.path().join(FILE);
    save(&path, Some(&tests::sample()), false).unwrap();
    let sql = connection(&path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
    assert!(
        sql.execute(
            "UPDATE file SET sample_rate='not a number' WHERE ordinal=0",
            []
        )
        .is_err()
    );
    assert!(
        sql.execute("UPDATE file SET lossless=2 WHERE ordinal=0", [])
            .is_err()
    );
    assert!(
        sql.execute("UPDATE track SET title=NULL WHERE ordinal=0", [])
            .is_err()
    );
    sql.pragma_update(None, "foreign_keys", false).unwrap();
    sql.execute("UPDATE track SET file_id=999 WHERE ordinal=0", [])
        .unwrap();
    drop(sql);
    let before = std::fs::read(&path).unwrap();
    assert!(load(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn catalogue_replacement_waits_for_external_wal_readers_instead_of_reusing_their_journal() {
    let dir = Directory::new("normalized_wal_replacement");
    let path = dir.path().join(FILE);
    let original = tests::sample();
    save(&path, Some(&original), false).unwrap();
    let reader = Connection::open(&path).unwrap();
    reader
        .execute_batch("PRAGMA journal_mode=WAL; BEGIN;")
        .unwrap();
    assert!(load_on(&reader).unwrap().is_some());
    let mut changed = original.clone();
    changed.tracks[0].title = "Updated title".into();
    assert!(save(&path, Some(&changed), true).is_err());
    assert_eq!(
        super::super::to_json(&load(&path).unwrap().unwrap()),
        super::super::to_json(&original)
    );
    drop(reader);
    save(&path, Some(&changed), true).unwrap();
    assert_eq!(
        super::super::to_json(&load(&path).unwrap().unwrap()),
        super::super::to_json(&changed)
    );
    assert_eq!(
        read_connection(&path)
            .unwrap()
            .pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))
            .unwrap(),
        "delete"
    );
}

#[test]
fn migration_preserves_conclusions_after_its_own_page_cache_spills() {
    let dir = Directory::new("normalized_cache_spill");
    let path = dir.path().join(FILE);
    let catalog = tests::sample();
    legacy(&path, &catalog);
    let sql = Connection::open(&path).unwrap();
    // Persist a deliberately tiny default so the next migration writer spills.
    sql.execute_batch("PRAGMA default_cache_size=1;").unwrap();
    drop(sql);
    assert!(migrate(dir.path()).unwrap());
    assert_eq!(
        super::super::to_json(&load(&path).unwrap().unwrap()),
        super::super::to_json(&catalog)
    );
}

#[test]
fn upgrade_rebuilds_stale_search_rows_from_the_preserved_catalogue() {
    let dir = Directory::new("normalized_search");
    let path = dir.path().join(FILE);
    legacy(&path, &tests::sample());
    let sql = Connection::open(&path).unwrap();
    sql.execute_batch("UPDATE track_text SET searchable='obsolete'; INSERT INTO track_search(track_search) VALUES('rebuild');").unwrap();
    drop(sql);
    assert_eq!(track_window(&path, 0, 50, "échos").unwrap().total, 0);
    assert!(migrate(dir.path()).unwrap());
    assert_eq!(track_window(&path, 0, 50, "échos").unwrap().total, 2);
}

#[test]
fn publication_refuses_to_replace_invalid_source_identifiers_with_row_ordinals() {
    for artist in [false, true] {
        let dir = Directory::new("normalized_identity");
        let path = dir.path().join(FILE);
        let mut catalog = tests::sample();
        save(&path, Some(&catalog), false).unwrap();
        let original = std::fs::read(&path).unwrap();
        if artist {
            catalog.artists[0].id = 7;
        } else {
            catalog.files[0].id = 7;
        }
        assert!(save(&path, Some(&catalog), true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
}
