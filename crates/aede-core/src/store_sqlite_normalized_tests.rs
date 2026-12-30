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
fn legacy_group_reconstruction_matches_uuid_casing_in_json_and_sqlite() {
    let identifiers = [
        " aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa ",
        "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA",
        "legacy-group",
        "Legacy-group",
    ];
    let mut original = crate::model::build(
        (0..identifiers.len())
            .map(|index| {
                crate::model::tests::track(
                    &format!("/music/{index}/01.flac"),
                    &[("album", &format!("Edition {index}"))],
                    1000,
                )
            })
            .collect(),
        vec!["/music".into()],
        1,
        &[],
    );
    for (release, id) in original.releases.iter_mut().zip(identifiers) {
        release.release_group_mbid = Some(id.into());
    }
    let check = |restored: &Catalog| {
        let memberships: Vec<_> = restored
            .release_groups
            .iter()
            .map(|group| group.release_ids.as_slice())
            .collect();
        assert_eq!(memberships, [&[0, 1][..], &[2][..], &[3][..]]);
        assert_eq!(restored.release_groups[0].mbid, identifiers[0].trim());
        let raw: Vec<_> = restored
            .releases
            .iter()
            .map(|release| release.release_group_mbid.as_deref().unwrap())
            .collect();
        assert_eq!(raw, identifiers);
    };

    let mut document = super::super::to_json(&original);
    document.set("relation_rules", 0_u32.into());
    check(&super::super::from_json(&document).unwrap());

    let directory = Directory::new("legacy-group-identity");
    let path = directory.path().join(FILE);
    legacy(&path, &original);
    let sql = Connection::open(&path).unwrap();
    sql.execute(
        "UPDATE catalog_header SET payload=json_set(payload,'$.relation_rules',0)",
        [],
    )
    .unwrap();
    drop(sql);
    assert!(migrate(directory.path()).unwrap());
    check(&load(&path).unwrap().unwrap());
}

#[test]
fn catalogue_reads_keep_each_release_track_once_in_its_first_position() {
    use crate::{model, user::EntityRef};

    let files = ["A", "B"]
        .into_iter()
        .flat_map(|folder| {
            [("1", "First", 1000), ("2", "Second", 2000)].map(|(number, title, duration)| {
                model::tests::track(
                    &format!("/music/{folder}/{number}.flac"),
                    &[
                        ("album", "Edition"),
                        ("artist", "Artist"),
                        ("title", title),
                        ("tracknumber", number),
                    ],
                    duration,
                )
            })
        })
        .collect();
    let mut retained = model::build(files, vec!["/music".into()], 1, &[]);
    let first = retained.releases[0].track_ids[0];
    let second = retained.releases[0].track_ids[1];
    retained.releases[0].track_ids = vec![second, first, second, first];
    // Store the relation table that was derived from the longer track list.
    model::rebuild_relations(&mut retained);
    assert!(retained.related_releases(0, model::DUPLICATE).is_empty());

    let check_album = |catalog: &Catalog| {
        assert_eq!(catalog.release(0).unwrap().track_ids, [second, first]);
        let (header, rows) = crate::catalog_export::album_rows(catalog, &[0]);
        let json = crate::catalog_export::rows_json(&header, &rows);
        let exported = crate::json::parse(&json).unwrap();
        let row = &exported.as_arr().unwrap()[0];
        assert_eq!(row.field_u64("tracks"), Some(2));
        assert_eq!(row.field_u64("duration_ms"), Some(3000));
    };

    let document = super::super::to_json(&retained);
    let from_json = super::super::from_json(&document).unwrap();
    check_album(&from_json);
    assert_eq!(from_json.related_releases(0, model::DUPLICATE), [1]);

    let directory = Directory::new("repeated_edition_tracks");
    let path = directory.path().join(FILE);
    save(&path, Some(&retained), false).unwrap();
    let original = std::fs::read(&path).unwrap();
    let full = load(&path).unwrap().unwrap();
    check_album(&full);
    assert_eq!(full.related_releases(0, model::DUPLICATE), [1]);

    let reference = EntityRef::of(&retained, model::EntityKind::Release, 0).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    let (projected, id) = reader
        .release_tracks(&reference.key, None)
        .unwrap()
        .unwrap();
    assert_eq!(id, 0);
    check_album(&projected);
    assert_eq!(std::fs::read(&path).unwrap(), original);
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

fn connected_catalog() -> Catalog {
    use crate::model::{Genre, GenreLink, Label, ReleaseGroup, Work};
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
    catalog
}

#[test]
fn all_graph_families_and_ordered_links_survive_upgrade() {
    let dir = Directory::new("normalized_graph");
    let path = dir.path().join(FILE);
    let catalog = connected_catalog();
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
fn full_catalogue_reads_recover_a_missing_local_relation_table() {
    let catalog = tests::sample();
    assert!(!catalog.relations.is_empty());
    let expected = super::super::to_json(&catalog);
    let mut portable = expected.clone();
    portable.set("relation", Json::Arr(Vec::new()));
    let loaded = super::super::from_json(&portable).unwrap();
    assert_eq!(super::super::to_json(&loaded), expected);

    let dir = Directory::new("normalized_missing_relations");
    let path = dir.path().join(FILE);
    save(&path, Some(&catalog), false).unwrap();
    let sql = Connection::open(&path).unwrap();
    sql.execute("DELETE FROM relation", []).unwrap();
    drop(sql);
    let loaded = load(&path).unwrap().unwrap();
    assert_eq!(super::super::to_json(&loaded), expected);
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
#[cfg(unix)]
fn legacy_upgrade_skips_snapshot_names_occupied_by_dangling_links() {
    let dir = Directory::new("migration_retained_backup_link");
    let path = dir.path().join(FILE);
    let catalog = tests::sample();
    legacy(&path, &catalog);
    let reserved = dir.path().join(MIGRATION_BACKUPS.name(0));
    let missing = Path::new("offline-snapshot.sqlite3");
    std::os::unix::fs::symlink(missing, &reserved).unwrap();

    assert!(migrate(dir.path()).unwrap());
    let snapshot = dir.path().join(MIGRATION_BACKUPS.name(1));
    let expected = super::super::to_json(&catalog);
    assert_eq!(
        super::super::to_json(&load(&snapshot).unwrap().unwrap()),
        expected
    );
    assert_eq!(
        super::super::to_json(&load(&path).unwrap().unwrap()),
        expected
    );
    assert_eq!(std::fs::read_link(reserved).unwrap(), missing);
    assert!(!dir.path().join(missing).exists());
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

#[test]
fn migration_preserves_existing_independent_conclusions_without_rewriting_them() {
    use crate::{
        analysis::FileAnalysis,
        conclusions::{self, Conclusions},
        fingerprint::Fingerprint,
        model::IntegrityRecord,
    };
    for sqlite in [false, true] {
        let dir = Directory::new("migration_existing_conclusions");
        let catalog = tests::sample();
        if sqlite {
            legacy(&dir.path().join(FILE), &catalog);
        } else {
            std::fs::write(
                dir.path().join(CATALOG_FILE),
                super::super::to_json(&catalog).to_string_compact(),
            )
            .unwrap();
        }
        let mut measured = catalog.clone();
        measured.files[0].integrity = Some(IntegrityRecord {
            verdict: crate::audit::integrity::Verdict::Intact,
            method: "fixture-verification".into(),
            checked_at: 200,
        });
        // Independent evidence can await a newer file version than the catalogue.
        measured.files[1].mtime += 1;
        measured.files[1].fingerprint = Some(Fingerprint {
            data: "retained acoustic result".into(),
            seconds: 42,
        });
        measured.analyses.push(FileAnalysis {
            path: "/library/absent.flac".into(),
            source: "flaccompagnon".into(),
            summary: Some("Retained report".into()),
            ..Default::default()
        });
        let retained = Conclusions::from_catalog(&measured);
        let path = conclusions::conclusions_path(dir.path());
        let mut encoded = conclusions::to_json(&retained);
        encoded.set("future_field", Json::Null);
        let before = format!("\n{}\n", encoded.to_string_pretty());
        std::fs::write(&path, &before).unwrap();
        assert!(migrate(dir.path()).unwrap());
        let actual = conclusions::load(&path).unwrap().unwrap();
        assert_eq!(
            conclusions::to_json(&actual),
            conclusions::to_json(&retained),
            "format sqlite={sqlite} must preserve matching and pending evidence"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            before,
            "the independent JSON must stay byte-for-byte unchanged"
        );
    }
}

#[test]
fn migration_preserves_all_personal_entity_links_and_account_backup_scope() {
    use crate::{
        account_backup,
        user::{self, ClientPreference, EntityRef, Play, UserData},
    };
    for sqlite in [false, true] {
        let dir = Directory::new("migration_personal_graph");
        let catalog = connected_catalog();
        if sqlite {
            legacy(&dir.path().join(FILE), &catalog);
        } else {
            std::fs::write(
                dir.path().join(CATALOG_FILE),
                super::super::to_json(&catalog).to_string_compact(),
            )
            .unwrap();
        }
        let kinds = [
            EntityKind::Artist,
            EntityKind::Release,
            EntityKind::Track,
            EntityKind::Recording,
            EntityKind::Work,
            EntityKind::ReleaseGroup,
            EntityKind::Label,
            EntityKind::Genre,
        ];
        let targets: Vec<_> = kinds
            .into_iter()
            .map(|kind| EntityRef::of(&catalog, kind, 0).unwrap())
            .collect();
        let waiting = EntityRef::new(EntityKind::Track, "/library/absent.flac");
        let track = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
        let mut personal = UserData::default();
        for (index, owner) in [user::LOCAL_USER, "second-account"].into_iter().enumerate() {
            for target in targets.iter().chain(std::iter::once(&waiting)) {
                let note = personal.entry(owner, target, 10);
                note.note = Some(format!("Private {owner}: café 🎵"));
                note.loved = index == 0;
                note.rating = Some((5 - index) as u8);
                note.tags.insert("personal label".into());
            }
            personal.client_preferences.push(ClientPreference {
                owner: owner.into(),
                key: "phemios.home".into(),
                value: format!(r#"{{"owner":"{owner}","unknown":null}}"#),
            });
            personal
                .save_collection(owner, "My selection", "genre:Rock", 10)
                .unwrap();
            personal
                .create_playlist(
                    owner,
                    "Ordered selection",
                    vec![track.clone(), waiting.clone(), track.clone()],
                    10,
                )
                .unwrap();
            personal.record_play(Play {
                owner: owner.into(),
                track: track.clone(),
                at: 10,
                ms_played: 1000,
                position_ms: Some(1000),
                completed: false,
            });
        }
        let user_path = user::user_path(dir.path());
        user::save(&personal, &user_path).unwrap();
        let mut document = user::to_json(&personal);
        document.set("future_field", Json::Null);
        let original = format!("\n{}\n", document.to_string_pretty());
        std::fs::write(&user_path, &original).unwrap();
        let before: Vec<_> = [user::LOCAL_USER, "second-account"]
            .into_iter()
            .map(|owner| {
                user::to_json(
                    account_backup::capture(dir.path(), owner)
                        .unwrap()
                        .personal(),
                )
            })
            .collect();
        let database = dir.path().join(FILE);
        if sqlite {
            Connection::open(&database)
                .unwrap()
                .execute_batch("CREATE TABLE file(blocker TEXT)")
                .unwrap();
        } else {
            std::fs::create_dir(&database).unwrap();
        }
        assert!(migrate(dir.path()).is_err());
        assert_eq!(std::fs::read_to_string(&user_path).unwrap(), original);
        if sqlite {
            Connection::open(&database)
                .unwrap()
                .execute_batch("DROP TABLE file")
                .unwrap();
        } else {
            std::fs::remove_dir(&database).unwrap();
        }
        assert!(migrate(dir.path()).unwrap());
        assert!(!migrate(dir.path()).unwrap());
        assert_eq!(std::fs::read_to_string(&user_path).unwrap(), original);
        let restored = user::load(&user_path).unwrap().unwrap();
        assert_eq!(user::to_json(&restored), user::to_json(&personal));
        let migrated = load(&dir.path().join(FILE)).unwrap().unwrap();
        for target in &targets {
            assert_eq!(target.resolve(&catalog), Some(0));
            assert_eq!(target.resolve(&migrated), Some(0));
        }
        assert!(waiting.resolve(&migrated).is_none());
        for (index, owner) in [user::LOCAL_USER, "second-account"].into_iter().enumerate() {
            let archive = account_backup::capture(dir.path(), owner).unwrap();
            assert_eq!(user::to_json(archive.personal()), before[index]);
            assert_eq!(archive.personal().annotations.len(), targets.len() + 1);
            for target in &targets {
                assert_eq!(restored.find(owner, target).unwrap().loved, index == 0);
            }
        }
    }
}

#[test]
fn invalid_legacy_publication_metadata_is_refused_before_any_schema_change() {
    for corruption in [
        "UPDATE catalog_header SET scanned_at=scanned_at+1",
        "UPDATE catalog_header SET revision='invalid'",
        "UPDATE catalog_header SET revision=-1",
    ] {
        let dir = Directory::new("migration_header_preflight");
        let path = dir.path().join(FILE);
        legacy(&path, &tests::sample());
        let sql = Connection::open(&path).unwrap();
        sql.execute_batch(corruption).unwrap();
        drop(sql);
        let before = std::fs::read(&path).unwrap();
        assert!(migrate(dir.path()).is_err());
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "refused input must remain schema 1"
        );
        assert!(!dir.path().join("catalog-v1-0.sqlite3.bak").exists());
    }
}

#[test]
fn negative_catalogue_revision_is_refused_by_full_and_indexed_readers() {
    let dir = Directory::new("negative_catalogue_revision");
    let path = dir.path().join(FILE);
    let catalogue = tests::sample();
    save(&path, Some(&catalogue), false).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch("UPDATE catalog_header SET revision=-1")
        .unwrap();
    let original = std::fs::read(&path).unwrap();
    for (operation, rejected) in [
        ("full load", load(&path).is_err()),
        ("indexed reader", browse::Reader::open(&path).is_err()),
        ("track window", track_window(&path, 0, 1, "").is_err()),
        (
            "ordinary publication",
            save(&path, Some(&catalogue), true).is_err(),
        ),
    ] {
        assert!(
            rejected,
            "{operation} accepted a negative catalogue revision"
        );
    }
    assert_eq!(std::fs::read(&path).unwrap(), original);

    restore(&path, &catalogue).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    assert!(reader.revision > 0);
}

#[test]
fn direct_track_windows_refuse_inconsistent_publication_metadata() {
    for corruption in [
        "UPDATE catalog_header SET scanned_at=scanned_at+1",
        "UPDATE catalog_header SET payload=json_set(payload,'$.format_version',999)",
        "UPDATE catalog_header SET track_count=1",
    ] {
        let dir = Directory::new("track_window_metadata");
        let path = dir.path().join(FILE);
        save(&path, Some(&tests::sample()), false).unwrap();
        Connection::open(&path)
            .unwrap()
            .execute_batch(corruption)
            .unwrap();
        assert!(browse::Reader::open(&path).is_err());
        assert!(track_window(&path, 0, 1, "échos").is_err(), "{corruption}");
    }
}

#[test]
fn upgrade_regenerates_missing_legacy_track_search_tables() {
    let dir = Directory::new("upgrade_legacy_search");
    let path = dir.path().join(FILE);
    let catalog = tests::sample();
    legacy(&path, &catalog);
    Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE track_search; DROP TABLE track_text;")
        .unwrap();
    assert!(migrate(dir.path()).unwrap());
    let page = track_window(&path, 0, 10, "échos").unwrap();
    assert_eq!(page.ids, [0, 1]);
    assert_eq!(page.revision, 12345);
    assert_eq!(
        super::super::to_json(&load(&path).unwrap().unwrap()),
        super::super::to_json(&catalog)
    );
}

#[test]
fn missing_track_search_tables_do_not_block_preparation_after_a_reset() {
    let dir = Directory::new("recover_empty_search");
    let path = dir.path().join(FILE);
    save(&path, None, false).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE track_search; DROP TABLE track_text;")
        .unwrap();
    browse::prepare(&path).unwrap();
    assert!(browse::Reader::open(&path).unwrap().is_none());
    let sql = read_connection(&path).unwrap();
    assert!(
        !sql.prepare("SELECT 1 FROM track_search")
            .unwrap()
            .exists([])
            .unwrap()
    );
}

#[test]
fn search_repair_rolls_back_if_the_graph_is_incomplete() {
    let dir = Directory::new("recover_search_rollback");
    let path = dir.path().join(FILE);
    save(&path, Some(&tests::sample()), false).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "PRAGMA foreign_keys=OFF;
         DROP TABLE track_text;
         DELETE FROM track WHERE ordinal=1;",
        )
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        browse::prepare(&path),
        Err(StoreError::Invalid(
            "SQLite catalog rows are not contiguous"
        ))
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn preparation_recovers_missing_track_search_tables_without_a_rescan() {
    for missing in ["track_search", "track_text"] {
        let dir = Directory::new("recover_search");
        let path = dir.path().join(FILE);
        let catalog = tests::sample();
        save(&path, Some(&catalog), false).unwrap();
        let revision = browse::Reader::open(&path).unwrap().unwrap().revision;
        Connection::open(&path)
            .unwrap()
            .execute_batch(&format!("DROP TABLE {missing}"))
            .unwrap();

        browse::prepare(&path).unwrap();
        let prepared = std::fs::read(&path).unwrap();
        browse::prepare(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), prepared);
        let reader = browse::Reader::open(&path).unwrap().unwrap();
        assert_eq!(reader.revision, revision);
        for (term, expected) in [("", vec![0, 1, 2]), ("Échos", vec![0, 1]), ("bl", vec![0])] {
            let page = reader.tracks(dir.path(), 0, 10, term).unwrap();
            assert_eq!(page.ids, expected, "{missing}: {term}");
        }
        assert_eq!(
            super::super::to_json(&load(&path).unwrap().unwrap()),
            super::super::to_json(&catalog)
        );
    }
}

#[test]
fn preparation_rebuilds_an_incomplete_navigation_index_family() {
    use crate::query::browse::TrackFilter;

    for missing in ["browse_track_bins", "browse_biography_name"] {
        let dir = Directory::new("partial_navigation_indexes");
        let path = dir.path().join(FILE);
        let catalogue = tests::sample();
        save(&path, Some(&catalogue), false).unwrap();
        let revision = browse::Reader::open(&path).unwrap().unwrap().revision;
        Connection::open(&path)
            .unwrap()
            .execute_batch(&format!("DROP TABLE {missing}"))
            .unwrap();

        browse::prepare(&path).unwrap();
        browse::prepare(&path).unwrap();
        let reader = browse::Reader::open(&path).unwrap().unwrap();
        let filter = TrackFilter::from_browse(
            r#"{"view":"tracks","mode":"none","years":[0,9999],"alphabet":[0,26],"includeUnknownYear":true,"query":""}"#,
        )
        .unwrap();
        let (page, histogram) = reader
            .tracks_filtered(dir.path(), 0, 1, &filter, true)
            .unwrap();
        assert_eq!(page.total, catalogue.tracks.len());
        assert!(histogram.is_some());
        assert_eq!(reader.revision, revision);
        assert_eq!(
            load(&path).unwrap().unwrap().files.len(),
            catalogue.files.len()
        );
    }
}

#[test]
fn preparation_restores_missing_artist_and_catalogue_indexes() {
    for (kind, name) in [
        ("TABLE", "browse_artist_release"),
        ("TABLE", "browse_composer_release"),
        ("INDEX", "browse_artist_release_reverse"),
        ("INDEX", "browse_release_folder"),
        ("INDEX", "browse_artist_uuid"),
        ("INDEX", "browse_credit_target"),
    ] {
        let dir = Directory::new(name);
        let path = dir.path().join(FILE);
        let catalogue = connected_catalog();
        save(&path, Some(&catalogue), false).unwrap();
        let artist = &catalogue.artists[0];
        let reader = browse::Reader::open(&path).unwrap().unwrap();
        let revision = reader.revision;
        let (_, before) = reader
            .artist_discography_evidence(&artist.key)
            .unwrap()
            .unwrap();
        let expected = super::super::to_json(&before);
        assert!(!before.releases.is_empty());
        drop(reader);
        Connection::open(&path)
            .unwrap()
            .execute_batch(&format!("DROP {kind} {name}"))
            .unwrap();

        browse::prepare(&path).unwrap();
        let prepared = std::fs::read(&path).unwrap();
        browse::prepare(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), prepared);
        let reader = browse::Reader::open(&path).unwrap().unwrap();
        let (_, actual) = reader
            .artist_discography_evidence(&artist.key)
            .unwrap()
            .unwrap();
        assert_eq!(super::super::to_json(&actual), expected);
        assert_eq!(reader.album_genres().unwrap(), ["Rock"]);
        assert_eq!(reader.revision, revision);
        let sql = read_connection(&path).unwrap();
        assert!(
            sql.prepare("SELECT 1 FROM sqlite_schema WHERE name=?")
                .unwrap()
                .exists([name])
                .unwrap()
        );
    }
}

#[test]
fn a_refused_commit_keeps_the_legacy_catalogue_and_independent_json_for_retry() {
    use crate::{
        analysis::FileAnalysis,
        conclusions::{self, Conclusions},
        user::{self, EntityRef, UserData},
    };
    let dir = Directory::new("migration_refused_commit");
    let path = dir.path().join(FILE);
    let catalog = tests::sample();
    legacy(&path, &catalog);
    let conclusions_path = conclusions::conclusions_path(dir.path());
    let retained = Conclusions {
        analyses: vec![FileAnalysis {
            path: catalog.files[0].path.clone(),
            source: "flaccompagnon".into(),
            detail: Some("Retain this measured result".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    conclusions::save(&retained, &conclusions_path).unwrap();
    let mut personal = UserData::default();
    let target = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    personal.entry(user::LOCAL_USER, &target, 1).loved = true;
    personal.entry(user::LOCAL_USER, &target, 1).note = Some("Keep this favourite and note".into());
    let user_path = user::user_path(dir.path());
    user::save(&personal, &user_path).unwrap();
    let original = std::fs::read(&path).unwrap();
    let measured = std::fs::read(&conclusions_path).unwrap();
    let private = std::fs::read(&user_path).unwrap();
    let reader = read_connection(&path).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    assert!(load_on(&reader).unwrap().is_some());
    assert!(
        matches!(migrate(dir.path()),Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(code,_))) if code.code==rusqlite::ErrorCode::DatabaseBusy)
    );
    assert!(std::fs::read(&path).unwrap() == original);
    assert_eq!(std::fs::read(&conclusions_path).unwrap(), measured);
    assert_eq!(std::fs::read(&user_path).unwrap(), private);
    drop(reader);
    assert!(migrate(dir.path()).unwrap());
    assert_eq!(std::fs::read(&conclusions_path).unwrap(), measured);
    assert_eq!(std::fs::read(&user_path).unwrap(), private);
    assert_eq!(target.resolve(&load(&path).unwrap().unwrap()), Some(0));
}

#[test]
fn restoring_an_unreadable_schema_never_replaces_a_catalogue_with_a_live_wal() {
    let dir = Directory::new("migration_restore_live_wal");
    let path = dir.path().join(FILE);
    let catalog = tests::sample();
    save(&path, Some(&catalog), false).unwrap();
    let writer = Connection::open(&path).unwrap();
    writer.execute_batch("PRAGMA journal_mode=WAL").unwrap();
    writer
        .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    let original = std::fs::read(&path).unwrap();
    let wal = dir.path().join("catalog.sqlite3-wal");
    let pending = std::fs::read(&wal).unwrap();
    let mut replacement = catalog.clone();
    replacement.tracks[0].title = "Restored title".into();
    assert!(
        restore(&path, &replacement).is_err(),
        "an unreadable header must not bypass live-journal admission"
    );
    assert!(std::fs::read(&path).unwrap() == original);
    assert!(std::fs::read(&wal).unwrap() == pending);
    drop(writer);
    restore(&path, &replacement).unwrap();
    assert_eq!(
        super::super::to_json(&load(&path).unwrap().unwrap()),
        super::super::to_json(&replacement)
    );
}

#[test]
fn unreadable_catalogue_repair_retains_pending_recovery_files() {
    for suffix in ["-journal", "-shm"] {
        let dir = Directory::new("migration_restore_pending_journal");
        let path = dir.path().join(FILE);
        std::fs::write(&path, b"unreadable catalogue").unwrap();
        let journal = dir.path().join(format!("{FILE}{suffix}"));
        std::fs::write(&journal, b"retained recovery evidence").unwrap();
        assert!(restore(&path, &tests::sample()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"unreadable catalogue");
        assert_eq!(
            std::fs::read(&journal).unwrap(),
            b"retained recovery evidence"
        );
    }
}

#[test]
fn restore_preflight_refuses_pending_recovery_for_an_unrelated_sqlite_file() {
    let dir = Directory::new("foreign_sqlite_recovery");
    let path = dir.path().join(FILE);
    let sql = Connection::open(&path).unwrap();
    sql.execute_batch("CREATE TABLE retained (value TEXT); PRAGMA journal_mode=WAL;")
        .unwrap();
    sql.execute("INSERT INTO retained VALUES ('Keep this row')", [])
        .unwrap();
    let wal = dir.path().join(format!("{FILE}-wal"));
    let original = std::fs::read(&path).unwrap();
    let pending = std::fs::read(&wal).unwrap();

    assert!(preflight_repair(&path).is_err());
    assert!(restore(&path, &tests::sample()).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert_eq!(std::fs::read(wal).unwrap(), pending);
    let value: String = sql
        .query_row("SELECT value FROM retained", [], |row| row.get(0))
        .unwrap();
    assert_eq!(value, "Keep this row");
}

#[test]
fn missing_catalogue_publication_retains_orphaned_wal_recovery_files() {
    for operation in ["save", "migrate", "restore"] {
        let dir = Directory::new("migration_missing_main_wal");
        let path = dir.path().join(FILE);
        let catalog = tests::sample();
        save(&path, Some(&catalog), false).unwrap();
        let writer = Connection::open(&path).unwrap();
        writer.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        writer
            .execute(
                "UPDATE track SET title='Pending old title' WHERE ordinal=0",
                [],
            )
            .unwrap();
        let wal = dir.path().join(format!("{FILE}-wal"));
        let shm = dir.path().join(format!("{FILE}-shm"));
        let pending = std::fs::read(&wal).unwrap();
        let shared = std::fs::read(&shm).unwrap();
        drop(writer);
        // Recreate a missing-main recovery case without deleting an open file,
        // which Windows does not permit. These are real committed WAL pages.
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&wal, &pending).unwrap();
        std::fs::write(&shm, &shared).unwrap();
        let mut replacement = catalog.clone();
        replacement.tracks[0].title = "Restored title".into();
        let legacy = dir.path().join(CATALOG_FILE);
        let fingerprint = crate::fingerprint::Fingerprint {
            data: "retained-legacy-fingerprint".into(),
            seconds: 42,
        };
        let mut document = super::super::to_json(&replacement);
        let mut files = document.get("file").unwrap().as_arr().unwrap().to_vec();
        let mut inline = Json::obj();
        inline.set("data", fingerprint.data.clone().into());
        inline.set("seconds", fingerprint.seconds.into());
        files[0].set("fingerprint", inline);
        document.set("file", Json::Arr(files));
        let legacy_bytes = document.to_string_compact();
        std::fs::write(&legacy, &legacy_bytes).unwrap();
        let conclusions = crate::conclusions::conclusions_path(dir.path());
        let publish = || match operation {
            "save" => save(&path, Some(&replacement), true),
            "migrate" => migrate(dir.path()).map(|_| ()),
            _ => restore(&path, &replacement),
        };
        assert!(
            publish().is_err(),
            "{operation} must retain recovery files when the main catalogue is missing"
        );
        assert!(!path.exists());
        assert_eq!(std::fs::read(&wal).unwrap(), pending);
        assert_eq!(std::fs::read(&shm).unwrap(), shared);
        assert_eq!(std::fs::read_to_string(&legacy).unwrap(), legacy_bytes);
        assert!(
            !conclusions.exists(),
            "{operation} must not materialize inline evidence before refusing publication"
        );
        // Retire only this fixture's synthetic evidence, as an explicit recovery
        // step. A refused attempt must not prevent a later legitimate publication.
        std::fs::remove_file(&wal).unwrap();
        std::fs::remove_file(&shm).unwrap();
        publish().unwrap();
        assert_eq!(
            super::super::to_json(&load(&path).unwrap().unwrap()),
            super::super::to_json(&replacement)
        );
        assert_eq!(std::fs::read_to_string(&legacy).unwrap(), legacy_bytes);
        if operation == "migrate" {
            let loaded = super::super::load(&path).unwrap().unwrap();
            assert_eq!(loaded.files[0].fingerprint.as_ref(), Some(&fingerprint));
        }
    }
}
