use super::*;
use crate::model::{self, ScannedFile};
use crate::tags::RawTags;

#[cfg(unix)]
use crate::store_lock::test_support as persistence_test_support;

#[test]
fn legacy_catalogue_refuses_conflicting_object_keys() {
    let dir = crate::store_lock::test_support::Directory::new("catalogue_duplicate_keys");
    let path = dir.path().join(CATALOG_FILE);
    let catalogue = example_catalog();
    let canonical = to_json(&catalogue).to_string_compact();
    assert!(canonical.contains(r#""roots":"#));
    assert!(canonical.contains(r#""title":"#));
    std::fs::write(&path, &canonical).unwrap();
    assert!(load_catalog_only(&path).unwrap().is_some());

    for (field, prefix) in [
        (r#""roots":"#, r#""roots":["/unexpected"],"#),
        (r#""title":"#, r#""titl\u0065":"Discarded","#),
    ] {
        let ambiguous = canonical.replacen(field, &format!("{prefix}{field}"), 1);
        std::fs::write(&path, &ambiguous).unwrap();
        assert!(matches!(
            load_catalog_only(&path),
            Err(StoreError::Parse(_))
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), ambiguous);
    }
}

#[test]
fn a_blank_retained_fingerprint_is_read_as_unmeasured() {
    let mut row = Json::obj();
    row.set("seconds", 180u32.into());
    for data in ["", " \t\r\n", "\u{a0}"] {
        row.set("data", data.into());
        assert!(fingerprint_from_json(Some(&row)).is_none(), "{data:?}");
    }
    row.set("data", "AQAA".into());
    let fingerprint = fingerprint_from_json(Some(&row)).unwrap();
    assert_eq!(fingerprint.data, "AQAA");
    assert_eq!(fingerprint.seconds, 180);
}

#[test]
fn m0_audit_supplied_graph_references_cannot_become_absence_or_legacy_defaults() {
    fn set_reference(document: &mut Json, table: &str, field: &str, value: Option<Json>) {
        let mut entries = rows(document, table).to_vec();
        let Json::Obj(fields) = &mut entries[0] else {
            panic!("the fixture row is an object");
        };
        match value {
            Some(value) => {
                fields.insert(field.into(), value);
            }
            None => {
                fields.remove(field);
            }
        }
        document.set(table, Json::Arr(entries));
    }

    let catalog = example_catalog();
    let standalone = model::build(
        vec![model::tests::track(
            "/music/standalone.flac",
            &[("title", "Standalone"), ("artist", "Artist")],
            1000,
        )],
        vec!["/music".into()],
        1,
        &[],
    );
    let grouped = model::build(
        vec![model::tests::track(
            "/music/Album/01.flac",
            &[
                ("title", "Song"),
                ("artist", "Artist"),
                ("album", "Album"),
                (
                    "musicbrainz_releasegroupid",
                    "12345678-1234-4234-8234-123456789abc",
                ),
            ],
            1000,
        )],
        vec!["/music".into()],
        1,
        &[],
    );
    assert_eq!(catalog.releases[0].album_artist_id, Some(0));
    assert_eq!(catalog.tracks[0].recording_id, 0);
    assert!(standalone.releases.is_empty());
    assert!(catalog.release_groups.is_empty());
    assert_eq!(grouped.releases[0].release_group_id, Some(0));
    // The base without a parent exposes malformed IDs that have no inverse
    // membership to reject them. The connected base supplies a valid ID zero.
    let references = [
        ("release", "album_artist_id", &catalog, &catalog),
        ("track", "recording_id", &catalog, &catalog),
        ("release", "release_group_id", &catalog, &grouped),
        ("track", "release_id", &standalone, &catalog),
    ];
    let mut accepted = Vec::new();
    for (table, field, base, connected) in references {
        for invalid in [
            Json::from("invalid"),
            Json::Bool(true),
            Json::from(-1i64),
            Json::from(0.5f64),
            Json::from(u64::from(u32::MAX) + 1),
            Json::Arr(Vec::new()),
            Json::obj(),
        ] {
            let mut document = to_json(base);
            set_reference(&mut document, table, field, Some(invalid.clone()));
            if from_json(&document).is_ok() {
                accepted.push(format!("{table}.{field} accepted {invalid:?}"));
            }
        }
        if matches!(field, "release_group_id" | "release_id") {
            let mut document = to_json(connected);
            set_reference(&mut document, table, field, Some("invalid".into()));
            assert!(
                from_json(&document).is_err(),
                "existing inverse memberships already protect {table}.{field}"
            );
        }
        // A real zero is a reference. Missing/null retain their legacy meaning,
        // including pre-canonical documents without recording/group rows yet.
        for version in 1..=FORMAT_VERSION {
            for value in [Some(0u32.into()), Some(Json::Null), None] {
                let mut document = to_json(if value == Some(0u32.into()) {
                    connected
                } else {
                    base
                });
                document.set("format_version", version.into());
                set_reference(&mut document, table, field, value.clone());
                let restored = from_json(&document).unwrap();
                let encoded = to_json(&restored);
                assert_eq!(
                    rows(&encoded, table)[0].field_u32(field),
                    if field == "recording_id" || value == Some(0u32.into()) {
                        Some(0)
                    } else {
                        None
                    }
                );
                if field == "recording_id" && value != Some(0u32.into()) {
                    document.set("recording", Json::Arr(Vec::new()));
                    let legacy = from_json(&document).unwrap();
                    assert_eq!(legacy.recordings.len(), 1);
                    assert_eq!(legacy.recordings[0].track_ids, vec![0]);
                    assert_eq!(legacy.tracks[0].recording_id, 0);
                }
                if field == "release_group_id" && value != Some(0u32.into()) {
                    let mut legacy = to_json(connected);
                    legacy.set("format_version", version.into());
                    legacy.set("release_group", Json::Arr(Vec::new()));
                    set_reference(&mut legacy, table, field, value.clone());
                    let legacy = from_json(&legacy).unwrap();
                    assert_eq!(legacy.release_groups[0].release_ids, vec![0]);
                    assert_eq!(legacy.releases[0].release_group_id, Some(0));
                }
            }
        }
    }

    let directory = crate::store_lock::test_support::Directory::new("supplied_graph_refs");
    for sqlite in [false, true] {
        let path = directory.path().join(if sqlite {
            "catalog.sqlite3"
        } else {
            "catalog.json"
        });
        for (table, field, base, _) in references {
            let mut document = to_json(base);
            set_reference(&mut document, table, field, Some("invalid".into()));
            if sqlite {
                sqlite::legacy_tests::save_fixture(&path, base);
                let connection = rusqlite::Connection::open(&path).unwrap();
                connection
                    .execute(
                        "UPDATE catalog_row SET payload=? WHERE kind=? AND ordinal=0",
                        rusqlite::params![rows(&document, table)[0].to_string_compact(), table],
                    )
                    .unwrap();
                connection.close().unwrap();
            } else {
                std::fs::write(&path, document.to_string_compact()).unwrap();
            }
            let before = std::fs::read(&path).unwrap();
            let loaded = load(&path);
            assert_eq!(
                std::fs::read(&path).unwrap(),
                before,
                "loading is read-only"
            );
            match loaded {
                Err(_) => {}
                Ok(Some(_)) => {
                    accepted.push(format!("sqlite={sqlite} loaded malformed {table}.{field}"))
                }
                Ok(None) => accepted.push(format!(
                    "sqlite={sqlite} treated malformed {table}.{field} as a missing store"
                )),
            }
        }
    }
    assert!(
        accepted.is_empty(),
        "malformed supplied references must refuse admission before a later save: {accepted:#?}"
    );
}

#[cfg(unix)]
#[test]
fn m2_storage_paths_audit_native_store_readers_refuse_fifos_without_blocking() {
    use crate::{sources, user};
    use std::os::unix::fs::{FileTypeExt, symlink};

    const CHILD_PATH: &str = "AEDE_STORE_FIFO_TEST_PATH";
    const CHILD_READER: &str = "AEDE_STORE_FIFO_TEST_READER";
    if let Some(path) = std::env::var_os(CHILD_PATH) {
        let path = Path::new(&path);
        let _guard = crate::store_lock::StoreLock::acquire(path.parent().unwrap()).unwrap();
        let reader = std::env::var(CHILD_READER).unwrap();
        let refused = match reader.as_str() {
            "json-load" => load(path).is_err(),
            "json-catalogue-only" => load_catalog_only(path).is_err(),
            "conclusions" => conclusions::load(path).is_err(),
            "sources" => sources::load(path).is_err(),
            "sources-all" => sources::load_all(path).is_err(),
            "user" => user::load(path).is_err(),
            "accounts" => crate::accounts::load(path).is_err(),
            "sqlite-load" => load(path).is_err(),
            "sqlite-reader" => sqlite::browse::Reader::open(path).is_err(),
            "sqlite-prepare" => sqlite::browse::prepare(path).is_err(),
            _ => unreachable!(),
        };
        assert!(refused, "{reader} accepted a FIFO as a retained store");
        return;
    }

    let directory = persistence_test_support::Directory::new("store-fifo-readers");
    let data = directory.path();
    let regular_catalogue = data.join(CATALOG_FILE);
    let regular_conclusions = conclusions::conclusions_path(data);
    let regular_sqlite = data.join(sqlite::FILE);
    let regular_sources = sources::sources_path(data);
    let regular_user = user::user_path(data);
    {
        let _guard = crate::store_lock::StoreLock::acquire(data).unwrap();
        save_catalog_only(&Catalog::default(), &regular_catalogue).unwrap();
        conclusions::save(&Default::default(), &regular_conclusions).unwrap();
        sources::save(&Default::default(), &regular_sources).unwrap();
        user::save(&Default::default(), &regular_user).unwrap();
        save_catalog_only(&Catalog::default(), &regular_sqlite).unwrap();
    }
    let originals = [
        &regular_catalogue,
        &regular_conclusions,
        &regular_sqlite,
        &regular_sources,
        &regular_user,
    ]
    .map(|path| std::fs::read(path).unwrap());
    assert!(load(&regular_catalogue).unwrap().is_some());
    assert!(conclusions::load(&regular_conclusions).unwrap().is_some());
    assert!(sources::load(&regular_sources).unwrap().is_some());
    assert!(sources::load_all(&regular_sources).unwrap().is_some());
    assert!(user::load(&regular_user).unwrap().is_some());
    assert!(
        sqlite::browse::Reader::open(&regular_sqlite)
            .unwrap()
            .is_some()
    );
    let catalog_link = data.join("catalogue-link.json");
    let conclusions_link = data.join("conclusions-link.json");
    symlink(&regular_catalogue, &catalog_link).unwrap();
    symlink(&regular_conclusions, &conclusions_link).unwrap();
    assert!(load(&catalog_link).unwrap().is_some());
    assert!(conclusions::load(&conclusions_link).unwrap().is_some());
    let sources_link = data.join("sources-link.json");
    let user_link = data.join("user-link.json");
    symlink(&regular_sources, &sources_link).unwrap();
    symlink(&regular_user, &user_link).unwrap();
    assert!(sources::load_all(&sources_link).unwrap().is_some());
    assert!(user::load(&user_link).unwrap().is_some());
    let dangling = data.join("dangling.json");
    symlink(data.join("missing.json"), &dangling).unwrap();
    assert!(load(&dangling).unwrap().is_none());
    assert!(conclusions::load(&dangling).unwrap().is_none());
    assert!(sources::load_all(&dangling).unwrap().is_none());
    assert!(user::load(&dangling).unwrap().is_none());
    let absent_sqlite = data.join("absent").join(sqlite::FILE);
    std::fs::create_dir(absent_sqlite.parent().unwrap()).unwrap();
    assert!(load(&absent_sqlite).unwrap().is_none());
    assert!(sqlite::browse::Reader::open(&absent_sqlite).is_err());
    let linked = data.join("linked-storage");
    std::fs::create_dir(&linked).unwrap();
    std::fs::copy(&regular_catalogue, linked.join(CATALOG_FILE)).unwrap();
    let sqlite_link = linked.join(sqlite::FILE);
    symlink(&regular_sqlite, &sqlite_link).unwrap();
    assert_eq!(catalog_path(&linked), sqlite_link);
    assert!(load(&sqlite_link).is_err());
    assert!(sqlite::browse::Reader::open(&sqlite_link).is_err());
    std::fs::remove_file(&sqlite_link).unwrap();
    symlink(linked.join("missing.sqlite3"), &sqlite_link).unwrap();
    assert_eq!(catalog_path(&linked), sqlite_link);
    assert!(load(&sqlite_link).is_err());

    let mut results = Vec::new();
    for (reader, name) in [
        ("json-load", CATALOG_FILE),
        ("json-catalogue-only", CATALOG_FILE),
        ("conclusions", conclusions::CONCLUSIONS_FILE),
        ("sources", "sources.json"),
        ("sources-all", "sources.json"),
        ("user", "user.json"),
        ("accounts", crate::accounts::ACCOUNTS_FILE),
        ("sqlite-load", sqlite::FILE),
        ("sqlite-reader", sqlite::FILE),
        ("sqlite-prepare", sqlite::FILE),
    ] {
        let isolated = data.join(reader);
        std::fs::create_dir(&isolated).unwrap();
        let fifo = isolated.join(name);
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "store::tests::m2_storage_paths_audit_native_store_readers_refuse_fifos_without_blocking",
                "--nocapture",
            ])
            .env(CHILD_PATH, &fifo)
            .env(CHILD_READER, reader)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let blocked = loop {
            if child.try_wait().unwrap().is_some() {
                break false;
            }
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                break true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let output = child.wait_with_output().unwrap();
        results.push((
            reader,
            blocked,
            output.status.success(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
        assert!(
            std::fs::symlink_metadata(&fifo)
                .unwrap()
                .file_type()
                .is_fifo()
        );
    }
    assert_eq!(
        [
            &regular_catalogue,
            &regular_conclusions,
            &regular_sqlite,
            &regular_sources,
            &regular_user
        ]
        .map(|path| std::fs::read(path).unwrap()),
        originals
    );
    assert!(
        results
            .iter()
            .all(|(_, blocked, succeeded, _)| !blocked && *succeeded),
        "{results:?}"
    );
}

#[cfg(unix)]
#[test]
fn unreadable_stores_are_errors_rather_than_missing_personal_or_expensive_data() {
    let directory = persistence_test_support::Directory::new("unreadable_stores");
    let path = directory.path().join("loop.json");
    std::os::unix::fs::symlink("loop.json", &path).unwrap();
    assert!(load(&path).is_err(), "catalog must report the read failure");
    assert!(
        conclusions::load(&path).is_err(),
        "conclusions must report the read failure"
    );
    assert!(
        crate::user::load(&path).is_err(),
        "personal data must report the read failure"
    );
    assert!(
        crate::sources::load_all(&path).is_err(),
        "source claims must report the read failure"
    );

    let absent = directory.path().join("absent.json");
    assert!(load(&absent).unwrap().is_none());
    assert!(conclusions::load(&absent).unwrap().is_none());
    assert!(crate::user::load(&absent).unwrap().is_none());
    assert!(crate::sources::load_all(&absent).unwrap().is_none());
}

fn example_catalog() -> Catalog {
    let mut tags = RawTags::default();
    tags.insert("title", "So What");
    tags.insert("artist", "Miles Davis");
    tags.insert("album", "Kind of Blue");
    tags.insert("date", "1959");
    tags.insert("genre", "Jazz");
    tags.insert("label", "Columbia");
    tags.properties.codec = "flac".into();
    tags.properties.container = "flac".into();
    tags.properties.sample_rate = Some(44_100);
    tags.properties.bit_depth = Some(16);
    tags.properties.channels = Some(2);
    tags.properties.duration_ms = Some(545_000);
    tags.properties.lossless = true;

    model::build(
        vec![ScannedFile {
            path: "/music/Miles Davis/Kind of Blue/01 So What.flac".into(),
            size: 42_000_000,
            mtime: 1_700_000_000,
            tags,
            folder_cover: Some("/music/Miles Davis/Kind of Blue/cover.jpg".into()),
            sidecar: Some("/music/Miles Davis/Kind of Blue/01 So What.lrc".into()),
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".into()],
        1_700_000_100,
        &[],
    )
}

#[test]
fn windows_catalog_paths_round_trip_without_normalization() {
    for root in [
        r"C:\Music",
        r"\\?\C:\Music",
        r"\\nas\music",
        r"\\?\UNC\nas\music",
    ] {
        let mut original = example_catalog();
        original.roots = vec![root.into()];
        original.excluded = vec![format!("{root}\\Skip")];
        original.files[0].path = format!("{root}\\Kind of Blue\\01.flac");
        original.files[0].lyrics_path = Some(format!("{root}\\Kind of Blue\\01.lrc"));
        original.releases[0].folder = format!("{root}\\Kind of Blue");
        original.releases[0].cover_path = Some(format!("{root}\\Kind of Blue\\cover.jpg"));
        let decoded = from_json(&to_json(&original)).unwrap();
        assert_eq!(decoded.roots, original.roots);
        assert_eq!(decoded.excluded, original.excluded);
        assert_eq!(decoded.files[0].path, original.files[0].path);
        assert_eq!(decoded.files[0].lyrics_path, original.files[0].lyrics_path);
        assert_eq!(decoded.releases[0].folder, original.releases[0].folder);
        assert_eq!(
            decoded.releases[0].cover_path,
            original.releases[0].cover_path
        );
    }
}

#[test]
fn full_round_trip() {
    let original = example_catalog();
    let encoded = to_json(&original);
    let decoded = from_json(&encoded).expect("read back");

    assert_eq!(decoded.roots, original.roots);
    assert_eq!(decoded.scanned_at, original.scanned_at);
    assert_eq!(decoded.files.len(), original.files.len());
    assert_eq!(decoded.artists.len(), original.artists.len());
    assert_eq!(decoded.tracks.len(), original.tracks.len());
    assert_eq!(decoded.credits.len(), original.credits.len());

    let f = &decoded.files[0];
    assert_eq!(f.path, original.files[0].path);
    assert_eq!(f.properties.sample_rate, Some(44_100));
    assert_eq!(f.properties.bit_depth, Some(16));
    assert!(f.properties.lossless);
    assert_eq!(f.first_tag("artist"), Some("Miles Davis"));

    let (albums, _) = decoded.find_releases("Kind of Blue");
    let album = albums.first().expect("album");
    assert_eq!(album.year, Some(1959));
    assert!(album.cover_path.is_some());
    // The sidecar is a path the walk found, not a fact the file states, so
    // nothing recomputes it on load: it has to survive the round trip.
    assert_eq!(
        decoded.files[0].lyrics_path.as_deref(),
        Some("/music/Miles Davis/Kind of Blue/01 So What.lrc")
    );
}

#[test]
fn stored_audio_precision_and_channels_refuse_truncation_and_keep_legacy_absence() {
    let original = to_json(&example_catalog());
    let file = original.get("file").unwrap().as_arr().unwrap()[0].clone();
    for field in ["bit_depth", "channels"] {
        for invalid in [
            Json::from(65_536u32),
            Json::from(65_552u32),
            Json::from(u32::MAX),
            Json::from(u64::from(u32::MAX) + 1),
            Json::from(-1i64),
            Json::from(1.5f64),
            Json::from("16"),
            Json::Bool(true),
            Json::Arr(vec![]),
            Json::obj(),
        ] {
            let mut document = original.clone();
            let mut row = file.clone();
            row.set(field, invalid.clone());
            document.set("file", Json::Arr(vec![row]));
            assert!(
                from_json(&document).is_err(),
                "{field} must refuse {invalid:?} instead of narrowing or discarding it"
            );
        }
        for valid in [0u16, 2, 16, 24, u16::MAX] {
            let mut document = original.clone();
            let mut row = file.clone();
            row.set(field, u32::from(valid).into());
            document.set("file", Json::Arr(vec![row]));
            let loaded = from_json(&document).unwrap();
            let properties = &loaded.files[0].properties;
            let actual = if field == "bit_depth" {
                properties.bit_depth
            } else {
                properties.channels
            };
            assert_eq!(actual, Some(valid));
        }
    }
    for absent in [false, true] {
        let mut document = original.clone();
        let mut row = file.clone();
        if absent {
            let Json::Obj(fields) = &mut row else {
                unreachable!()
            };
            fields.remove("bit_depth");
            fields.remove("channels");
        } else {
            row.set("bit_depth", Json::Null);
            row.set("channels", Json::Null);
        }
        document.set("file", Json::Arr(vec![row]));
        let loaded = from_json(&document).unwrap();
        assert_eq!(loaded.files[0].properties.bit_depth, None);
        assert_eq!(loaded.files[0].properties.channels, None);
    }
}

#[test]
fn malformed_file_fields_are_refused_without_losing_legacy_defaults() {
    let original = to_json(&example_catalog());
    let file = original.get("file").unwrap().as_arr().unwrap()[0].clone();
    let mut cases = vec![
        ("path", "".into()),
        ("path", "/music/invalid\0.flac".into()),
    ];
    for field in [
        "size",
        "mtime",
        "duration_ms",
        "sample_rate",
        "bitrate_kbps",
    ] {
        for value in [
            Json::from("42"),
            Json::from(-1i64),
            Json::from(1.5f64),
            Json::Bool(true),
            Json::Arr(vec![]),
            Json::obj(),
        ] {
            cases.push((field, value));
        }
    }
    for field in ["sample_rate", "bitrate_kbps"] {
        cases.push((field, (u64::from(u32::MAX) + 1).into()));
    }
    for field in ["size", "mtime", "duration_ms"] {
        cases.push((field, Json::Num(u64::MAX as f64)));
    }
    for field in ["codec", "container", "lyrics_path"] {
        for value in [Json::from(42u32), Json::Bool(false), Json::Arr(vec![])] {
            cases.push((field, value));
        }
    }
    for field in ["lossless", "has_embedded_art"] {
        for value in [Json::from("true"), Json::from(1u32), Json::obj()] {
            cases.push((field, value));
        }
    }
    for value in [Json::from("tags"), Json::from(1u32), Json::Arr(vec![])] {
        cases.push(("tags", value));
    }
    for (field, invalid) in cases {
        let mut document = original.clone();
        let mut row = file.clone();
        row.set(field, invalid.clone());
        document.set("file", Json::Arr(vec![row]));
        assert!(
            from_json(&document).is_err(),
            "{field} must refuse {invalid:?} instead of replacing it with a default"
        );
    }
    let optional = [
        "size",
        "mtime",
        "duration_ms",
        "sample_rate",
        "bitrate_kbps",
        "codec",
        "container",
        "lyrics_path",
        "lossless",
        "has_embedded_art",
        "tags",
    ];
    for absent in [false, true] {
        let mut document = original.clone();
        let mut row = file.clone();
        for field in optional {
            if absent {
                let Json::Obj(fields) = &mut row else {
                    unreachable!()
                };
                fields.remove(field);
            } else {
                row.set(field, Json::Null);
            }
        }
        document.set("file", Json::Arr(vec![row]));
        let loaded = from_json(&document).unwrap();
        let file = &loaded.files[0];
        assert_eq!((file.size, file.mtime), (0, 0));
        assert!(file.properties.codec.is_empty());
        assert!(file.properties.container.is_empty());
        assert!(file.properties.sample_rate.is_none());
        assert!(file.properties.duration_ms.is_none());
        assert!(file.properties.bitrate_kbps.is_none());
        assert!(!file.properties.lossless);
        assert!(!file.has_embedded_art);
        assert!(file.lyrics_path.is_none());
        assert!(file.tags.is_empty());
    }
    let mut row = file;
    row.set("sample_rate", u32::MAX.into());
    row.set("bitrate_kbps", u32::MAX.into());
    row.set("size", 0u64.into());
    row.set("mtime", 0u64.into());
    row.set("duration_ms", 0u64.into());
    let mut document = original;
    document.set("file", Json::Arr(vec![row]));
    let loaded = from_json(&document).unwrap();
    assert_eq!(loaded.files[0].properties.sample_rate, Some(u32::MAX));
    assert_eq!(loaded.files[0].properties.bitrate_kbps, Some(u32::MAX));
    assert_eq!(loaded.files[0].properties.duration_ms, Some(0));
}

#[test]
fn duplicate_file_paths_are_refused_before_their_identity_maps_can_collide() {
    let mut value = to_json(&example_catalog());
    let first = value.get("file").unwrap().as_arr().unwrap()[0].clone();
    let mut second = first.clone();
    second.set("id", 1u32.into());
    value.set("file", Json::Arr(vec![first, second]));
    assert!(matches!(
        from_json(&value),
        Err(StoreError::Invalid("duplicate file path"))
    ));
}

#[test]
fn malformed_catalog_tables_are_refused_instead_of_loaded_as_empty() {
    for table in [
        "roots",
        "excluded",
        "file",
        "artist",
        "release",
        "release_group",
        "track",
        "recording",
        "work",
        "label",
        "genre",
        "credit",
        "relation",
        "genre_link",
        "analysis",
    ] {
        let mut value = to_json(&example_catalog());
        value.set(table, Json::obj());
        assert!(
            from_json(&value).is_err(),
            "{table} must be an array when present"
        );
    }
}

#[test]
fn legacy_json_refuses_invalid_root_and_exclusion_paths() {
    let sandbox = StoreSandbox::new();
    let path = sandbox.0.join(CATALOG_FILE);
    for field in ["roots", "excluded"] {
        for invalid in ["", "/music/invalid\0folder"] {
            let mut document = to_json(&example_catalog());
            document.set(
                field,
                Json::Arr(vec!["/music/Archive".into(), invalid.into()]),
            );
            let bytes = document.to_string_compact();
            std::fs::write(&path, &bytes).unwrap();
            assert!(matches!(
                load_catalog_only(&path),
                Err(StoreError::Invalid(
                    "invalid catalogue root or exclusion path"
                ))
            ));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
        }
    }
}

#[test]
fn invalid_graph_identifiers_and_foreign_references_cannot_be_published() {
    let corruptions: &[fn(&mut Catalog)] = &[
        |catalog| catalog.labels[0].id = 99,
        |catalog| catalog.genres[0].id = 99,
        |catalog| catalog.releases[0].album_artist_id = Some(99),
        |catalog| catalog.releases[0].label_ids = vec![99],
        |catalog| catalog.releases[0].track_ids = vec![99],
        |catalog| catalog.tracks[0].release_id = Some(99),
        |catalog| catalog.credits[0].artist_id = 99,
        |catalog| catalog.credits[0].entity_id = 99,
        |catalog| catalog.relations[0].source_id = 99,
        |catalog| catalog.relations[0].target_id = 99,
        |catalog| catalog.genre_links[0].genre_id = 99,
        |catalog| catalog.genre_links[0].entity_id = 99,
    ];
    for (index, corrupt) in corruptions.iter().enumerate() {
        let mut catalog = example_catalog();
        corrupt(&mut catalog);
        assert!(
            from_json(&to_json(&catalog)).is_err(),
            "corruption {index} must be refused"
        );
    }
}

#[test]
fn persisted_forward_links_require_their_inverse_membership() {
    let original = model::build(
        vec![model::tests::track(
            "/music/Album/01.flac",
            &[
                ("title", "Song"),
                ("artist", "Artist"),
                ("album", "Album"),
                ("musicbrainz_releasegroupid", "release-group-id"),
            ],
            1000,
        )],
        vec!["/music".into()],
        1,
        &[],
    );
    let directory = crate::store_lock::test_support::Directory::new("inverse_membership");
    let path = catalog_path(directory.path());
    let mut accepted = Vec::new();
    for (table, field) in [
        ("release", "track_ids"),
        ("recording", "track_ids"),
        ("release_group", "release_ids"),
    ] {
        let mut document = to_json(&original);
        let mut entries = rows(&document, table).to_vec();
        entries[0].set(field, Json::Arr(Vec::new()));
        document.set(table, Json::Arr(entries));
        let bytes = document.to_string_compact();
        std::fs::write(&path, &bytes).unwrap();
        accepted.push((table, load(&path).is_ok()));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
    }
    assert_eq!(
        accepted,
        vec![
            ("release", false),
            ("recording", false),
            ("release_group", false)
        ],
        "a stored forward reference must not describe a child absent from its parent"
    );

    assert!(from_json(&to_json(&original)).is_ok());
    assert!(from_json(&to_json(&Catalog::default())).is_ok());
    let albumless = model::build(
        vec![model::tests::track(
            "/music/standalone.flac",
            &[("title", "Standalone"), ("artist", "Artist")],
            1000,
        )],
        vec!["/music".into()],
        1,
        &[],
    );
    assert!(albumless.releases.is_empty());
    assert!(from_json(&to_json(&albumless)).is_ok());

    let mut legacy = to_json(&original);
    legacy.set("release_group", Json::Arr(Vec::new()));
    legacy.set("recording", Json::Arr(Vec::new()));
    let bytes = legacy.to_string_compact();
    std::fs::write(&path, &bytes).unwrap();
    let migrated = load(&path).unwrap().unwrap();
    assert_eq!(migrated.releases[0].track_ids, vec![0]);
    assert_eq!(migrated.recordings[0].track_ids, vec![0]);
    assert_eq!(migrated.release_groups[0].release_ids, vec![0]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
}

#[test]
fn malformed_polymorphic_rows_cannot_silently_disappear_or_attach_to_entity_zero() {
    for (table, field) in [
        ("credit", "entity_kind"),
        ("credit", "artist_id"),
        ("credit", "entity_id"),
        ("relation", "source_kind"),
        ("relation", "source_id"),
        ("relation", "target_kind"),
        ("relation", "target_id"),
        ("genre_link", "entity_kind"),
        ("genre_link", "entity_id"),
        ("genre_link", "genre_id"),
    ] {
        let mut value = to_json(&example_catalog());
        let mut rows = value.get(table).unwrap().as_arr().unwrap().to_vec();
        rows[0].set(field, "invalid".into());
        value.set(table, Json::Arr(rows));
        assert!(from_json(&value).is_err(), "{table}.{field} must be valid");
    }
}

#[test]
fn malformed_catalog_lists_cannot_silently_drop_paths_or_graph_references() {
    for table in ["roots", "excluded"] {
        let mut value = to_json(&example_catalog());
        value.set(table, Json::Arr(vec![1_u32.into()]));
        assert!(
            from_json(&value).is_err(),
            "{table} must contain only paths"
        );
    }
    for (table, field) in [
        ("artist", "aliases"),
        ("release", "label_ids"),
        ("release", "track_ids"),
        ("release_group", "release_ids"),
        ("recording", "track_ids"),
        ("recording", "work_ids"),
        ("work", "recording_ids"),
    ] {
        let mut value = to_json(&example_catalog());
        let mut rows = value.get(table).unwrap().as_arr().unwrap().to_vec();
        if rows.is_empty() {
            let mut row = Json::obj();
            row.set("id", 0_u32.into());
            row.set("mbid", "test-explicit-identity".into());
            rows.push(row);
        }
        rows[0].set(field, Json::Arr(vec![Json::obj()]));
        value.set(table, Json::Arr(rows));
        assert!(
            from_json(&value).is_err(),
            "{table}.{field} must refuse malformed items"
        );
    }
    let mut value = to_json(&example_catalog());
    let mut files = value.get("file").unwrap().as_arr().unwrap().to_vec();
    let mut tags = Json::obj();
    tags.set("artist", Json::Arr(vec![1_u32.into()]));
    files[0].set("tags", tags);
    value.set("file", Json::Arr(files));
    assert!(
        from_json(&value).is_err(),
        "tag values must be preserved as strings"
    );
}

#[test]
fn an_unavailable_catalogue_destination_does_not_change_conclusions() {
    let folder = StoreSandbox::new();
    let path = catalog_path(&folder.0);
    let mut saved = example_catalog();
    saved.files[0].fingerprint = Some(crate::fingerprint::Fingerprint {
        data: "retained bytes".into(),
        seconds: 1,
    });
    let conclusions = conclusions::Conclusions::from_catalog(&saved);
    let evidence = conclusions::conclusions_path(&folder.0);
    conclusions::save(&conclusions, &evidence).unwrap();
    let before = std::fs::read(&evidence).unwrap();
    std::fs::create_dir(&path).unwrap();
    saved.files[0].fingerprint = None;

    assert!(save(&saved, &path).is_err());
    assert_eq!(std::fs::read(&evidence).unwrap(), before);
    std::fs::remove_dir(&path).unwrap();
    save(&saved, &path).unwrap();
    assert!(
        conclusions::load(&evidence)
            .unwrap()
            .unwrap()
            .files
            .is_empty()
    );
}

#[test]
fn a_wal_reader_that_blocks_publication_does_not_change_conclusions() {
    let folder = StoreSandbox::new();
    sqlite::migrate(&folder.0).unwrap();
    let path = catalog_path(&folder.0);
    let mut current = example_catalog();
    current.files[0].fingerprint = Some(crate::fingerprint::Fingerprint {
        data: "retained bytes".into(),
        seconds: 1,
    });
    save(&current, &path).unwrap();
    let evidence = conclusions::conclusions_path(&folder.0);
    let before = std::fs::read(&evidence).unwrap();
    let reader = rusqlite::Connection::open(&path).unwrap();
    reader
        .execute_batch("PRAGMA journal_mode=WAL; BEGIN;")
        .unwrap();
    reader
        .query_row("SELECT scanned_at FROM catalog_header", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap();

    let mut next = current.clone();
    next.files[0].fingerprint = None;
    assert!(save(&next, &path).is_err());
    assert_eq!(std::fs::read(&evidence).unwrap(), before);
    drop(reader);
    save(&next, &path).unwrap();
    assert!(
        conclusions::load(&evidence)
            .unwrap()
            .unwrap()
            .files
            .is_empty()
    );
}

#[test]
fn sidecar_staging_accepts_a_long_legal_final_name() {
    let folder = StoreSandbox::new();
    let path = folder.0.join(format!("{}.lrc", "a".repeat(238)));
    assert!(write_new_atomic(&path, b"complete lyrics").unwrap());
    assert!(!write_new_atomic(&path, b"replacement").unwrap());
    assert_eq!(std::fs::read(&path).unwrap(), b"complete lyrics");
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1);
}

#[test]
fn sidecar_write_is_new_only_and_publishes_complete_content() {
    let folder = StoreSandbox::new();
    let path = folder.0.join("cover.jpg");
    assert!(write_new_atomic(&path, b"complete image").expect("write sidecar"));
    assert_eq!(std::fs::read(&path).expect("sidecar"), b"complete image");
    assert!(!write_new_atomic(&path, b"replacement").expect("preserve sidecar"));
    assert_eq!(std::fs::read(&path).expect("sidecar"), b"complete image");
    std::fs::remove_file(path).expect("remove sidecar");
}

#[cfg(unix)]
#[test]
fn sidecar_write_preserves_a_dangling_destination_symlink() {
    let sandbox = StoreSandbox::new();
    let path = sandbox.0.join("cover.jpg");
    std::os::unix::fs::symlink("missing.jpg", &path).unwrap();
    assert!(!write_new_atomic(&path, b"replacement").unwrap());
    assert_eq!(std::fs::read_link(&path).unwrap(), Path::new("missing.jpg"));
    assert_eq!(std::fs::read_dir(&sandbox.0).unwrap().count(), 1);
}

struct StoreSandbox(PathBuf);

impl StoreSandbox {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "aede_store_safety_{}_{nonce}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for StoreSandbox {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn catalog_save_cannot_follow_a_preexisting_temporary_symlink() {
    let sandbox = StoreSandbox::new();
    let path = catalog_path(&sandbox.0);
    let protected = sandbox.0.join("protected.txt");
    std::fs::write(&protected, b"keep these bytes").unwrap();
    let temporary = path.with_extension("json.tmp");
    std::os::unix::fs::symlink(&protected, &temporary).unwrap();
    save_catalog_only(&Catalog::default(), &path).unwrap();
    assert_eq!(std::fs::read(&protected).unwrap(), b"keep these bytes");
    assert!(
        !std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(load_catalog_only(&path).unwrap().is_some());
    assert_eq!(std::fs::read_link(temporary).unwrap(), protected);
}

fn legacy_catalog_with_conclusions() -> Json {
    let mut legacy = to_json(&example_catalog());
    let mut file = legacy.get("file").unwrap().as_arr().unwrap()[0].clone();
    let mut verdict = Json::obj();
    verdict.set("state", "intact".into());
    verdict.set("method", "flac-frame-crc".into());
    verdict.set("checked_at", 1_700_000_500u64.into());
    file.set("integrity", verdict);
    legacy.set("file", Json::Arr(vec![file]));
    legacy
}

#[test]
fn a_failed_json_migration_preserves_legacy_conclusions_until_a_retry() {
    let sandbox = StoreSandbox::new();
    let legacy = sandbox.0.join(CATALOG_FILE);
    let mut document = legacy_catalog_with_conclusions();
    document.set("scanned_at", u64::MAX.into());
    let original = document.to_string_compact();
    std::fs::write(&legacy, &original).unwrap();
    let evidence = conclusions::conclusions_path(&sandbox.0);

    assert!(matches!(
        sqlite::migrate(&sandbox.0),
        Err(StoreError::Invalid("catalog date exceeds SQLite range"))
    ));
    assert!(!sandbox.0.join(sqlite::FILE).exists());
    assert!(!evidence.exists());
    assert_eq!(std::fs::read_to_string(&legacy).unwrap(), original);

    document.set("scanned_at", 10u64.into());
    std::fs::write(&legacy, document.to_string_compact()).unwrap();
    assert!(sqlite::migrate(&sandbox.0).unwrap());
    assert!(evidence.exists());
    let loaded = load(&catalog_path(&sandbox.0)).unwrap().unwrap();
    assert!(loaded.files[0].integrity.is_some());
}

#[cfg(unix)]
#[test]
fn json_migration_reads_a_catalogue_link_when_its_target_becomes_available() {
    let sandbox = StoreSandbox::new();
    let legacy = sandbox.0.join(CATALOG_FILE);
    let target = sandbox.0.join("library.json");
    let sqlite_path = sandbox.0.join(sqlite::FILE);
    let evidence = conclusions::conclusions_path(&sandbox.0);
    std::os::unix::fs::symlink("library.json", &legacy).unwrap();

    assert!(sqlite::migrate(&sandbox.0).is_err());
    assert!(!sqlite_path.exists());
    assert!(!evidence.exists());
    assert_eq!(
        std::fs::read_link(&legacy).unwrap(),
        PathBuf::from("library.json")
    );

    let original = legacy_catalog_with_conclusions().to_string_compact();
    std::fs::write(&target, &original).unwrap();
    let before = load_catalog_only(&legacy).unwrap().unwrap();
    assert!(sqlite::migrate(&sandbox.0).unwrap());
    let after = load(&sqlite_path).unwrap().unwrap();

    assert_eq!(to_json(&after), to_json(&before));
    assert!(after.files[0].integrity.is_some());
    assert!(evidence.exists());
    assert_eq!(
        std::fs::read_link(&legacy).unwrap(),
        PathBuf::from("library.json")
    );
    assert_eq!(std::fs::read_to_string(target).unwrap(), original);
}

#[test]
fn an_orphaned_sqlite_journal_prevents_fallback_to_the_legacy_catalogue() {
    let sandbox = StoreSandbox::new();
    let legacy = sandbox.0.join(CATALOG_FILE);
    save_catalog_only(&example_catalog(), &legacy).unwrap();
    let original = std::fs::read(&legacy).unwrap();
    for suffix in ["-wal", "-shm", "-journal"] {
        let journal = sandbox.0.join(format!("{}{suffix}", sqlite::FILE));
        std::fs::write(&journal, b"retained recovery evidence").unwrap();
        let selected = catalog_path(&sandbox.0);
        assert_eq!(selected, sandbox.0.join(sqlite::FILE));
        let failure = load(&selected).unwrap_err();
        assert!(failure.to_string().contains("pending journal"), "{failure}");
        assert_eq!(std::fs::read(&legacy).unwrap(), original);
        assert_eq!(
            std::fs::read(&journal).unwrap(),
            b"retained recovery evidence"
        );
        std::fs::remove_file(journal).unwrap();
    }
    assert_eq!(catalog_path(&sandbox.0), legacy);
    assert!(load(&legacy).unwrap().is_some());
}

#[test]
fn a_json_document_rewritten_or_removed_before_open_is_refused() {
    let sandbox = StoreSandbox::new();
    let path = sandbox.0.join("rules.json");
    std::fs::write(&path, br#"{"rule":"jazz"}"#).unwrap();
    assert_eq!(read_text(&path).unwrap(), r#"{"rule":"jazz"}"#);

    let error = read_text_with_open(&path, u64::MAX, |path| {
        std::fs::write(path, br#"{"rule":"rock"}"#)?;
        let writer = std::fs::OpenOptions::new().write(true).open(path)?;
        writer
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))?;
        std::fs::File::open(path)
    })
    .unwrap_err();
    assert!(
        error.to_string().contains("changed while reading"),
        "{error}"
    );

    let error = read_text_with_open(&path, u64::MAX, |path| {
        std::fs::remove_file(path)?;
        std::fs::File::open(path)
    })
    .unwrap_err();
    assert_ne!(error.kind(), io::ErrorKind::NotFound);
    assert!(
        error.to_string().contains("changed while reading"),
        "{error}"
    );
}

#[test]
fn a_bounded_document_refuses_oversize_or_replacement_before_parsing() {
    let sandbox = StoreSandbox::new();
    let path = sandbox.0.join("user.json");
    let original = br#"{"rule":"jazz"}"#;
    let size = original.len() as u64;
    std::fs::write(&path, original).unwrap();
    let error =
        read_text_with_open(&path, size - 1, |_| panic!("oversized file was opened")).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
    assert_eq!(read_text_bounded(&path, size).unwrap().as_bytes(), original);

    let error = read_text_with_open(&path, size, |path| {
        let file = std::fs::File::open(path)?;
        std::fs::rename(path, path.with_extension("old"))?;
        std::fs::write(path, b"{}")?;
        Ok(file)
    })
    .unwrap_err();
    assert!(
        error.to_string().contains("changed while reading"),
        "{error}"
    );
    assert_eq!(read_text_bounded(&path, size).unwrap(), "{}");
}

#[test]
fn a_text_document_truncated_after_open_does_not_return_its_remaining_prefix() {
    let sandbox = StoreSandbox::new();
    let path = sandbox.0.join("note.md");
    let text = "# Heading\n\nThe full note.\n";
    std::fs::write(&path, text).unwrap();

    let error = read_text_with_open(&path, text.len() as u64, |path| {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)?;
        file.set_len("# Heading\n".len() as u64)?;
        Ok(file)
    })
    .unwrap_err();
    assert!(
        error.to_string().contains("changed while reading"),
        "{error}"
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), "# Heading\n");
}

#[test]
fn concurrent_legacy_reads_do_not_write_or_wait_for_the_writer_lock() {
    let sandbox = StoreSandbox::new();
    let path = catalog_path(&sandbox.0);
    let original = legacy_catalog_with_conclusions().to_string_compact();
    std::fs::write(&path, &original).unwrap();
    let _writer = crate::store_lock::StoreLock::acquire(&sandbox.0).unwrap();
    std::thread::scope(|scope| {
        let readers: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| load(&path).unwrap().unwrap()))
            .collect();
        for reader in readers {
            assert!(reader.join().unwrap().files[0].integrity.is_some());
        }
    });
    assert!(!conclusions::conclusions_path(&sandbox.0).exists());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn a_new_sidecar_cannot_replace_a_file_created_before_publication() {
    let sandbox = StoreSandbox::new();
    let path = sandbox.0.join("cover.jpg");
    let temporary = sandbox.0.join(".complete-download");
    std::fs::write(&temporary, b"downloaded image").unwrap();
    // A separate creator wins after the download, before publication.
    std::fs::write(&path, b"user image").unwrap();
    assert!(!publish_new(&temporary, &path).unwrap());
    assert_eq!(std::fs::read(&path).unwrap(), b"user image");
    assert!(!temporary.exists());
}

#[test]
fn competing_sidecar_writers_publish_exactly_one_complete_file() {
    let sandbox = StoreSandbox::new();
    let path = sandbox.0.join("cover.jpg");
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        let writers: Vec<_> = (0..8)
            .map(|id| {
                let path = &path;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    write_new_atomic(path, &[id; 4096]).unwrap()
                })
            })
            .collect();
        let published = writers
            .into_iter()
            .map(|writer| writer.join().unwrap())
            .filter(|published| *published)
            .count();
        assert_eq!(published, 1);
    });
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes.len(), 4096);
    assert!(bytes.iter().all(|byte| *byte == bytes[0]));
    assert_eq!(std::fs::read_dir(&sandbox.0).unwrap().count(), 1);
}

#[test]
fn a_policy_save_keeps_legacy_inline_conclusions_without_replacing_an_independent_store() {
    let sandbox = StoreSandbox::new();
    let path = catalog_path(&sandbox.0);
    std::fs::write(&path, legacy_catalog_with_conclusions().to_string_compact()).unwrap();
    let _writer = crate::store_lock::StoreLock::acquire(&sandbox.0).unwrap();
    let mut catalog = load_catalog_only(&path).unwrap().unwrap();
    let old_verdict = catalog.files[0].integrity.clone();
    assert!(old_verdict.is_some());
    catalog.roots.clear();
    save_catalog_preserving_conclusions(&catalog, &path).unwrap();

    let independent = conclusions::conclusions_path(&sandbox.0);
    let retained = conclusions::load(&independent).unwrap().unwrap();
    assert_eq!(
        retained.files[&catalog.files[0].path].integrity,
        old_verdict
    );
    let saved = load_catalog_only(&path).unwrap().unwrap();
    assert!(saved.roots.is_empty());
    assert!(saved.files[0].integrity.is_none());

    let before = std::fs::read(&independent).unwrap();
    catalog.excluded.push("/other/music".into());
    save_catalog_preserving_conclusions(&catalog, &path).unwrap();
    assert_eq!(std::fs::read(independent).unwrap(), before);
}

#[test]
fn first_save_preserves_legacy_conclusions_for_files_absent_from_the_new_scan() {
    let sandbox = StoreSandbox::new();
    let path = catalog_path(&sandbox.0);
    std::fs::write(&path, legacy_catalog_with_conclusions().to_string_compact()).unwrap();
    let _writer = crate::store_lock::StoreLock::acquire(&sandbox.0).unwrap();
    save(&Catalog::default(), &path).unwrap();
    let gathered = conclusions::load(&conclusions::conclusions_path(&sandbox.0))
        .unwrap()
        .unwrap();
    assert_eq!(gathered.files.len(), 1);
    assert!(gathered.files.values().next().unwrap().integrity.is_some());
}

#[test]
fn rich_local_credit_details_survive_the_round_trip() {
    let mut original = example_catalog();
    let credit = original.credits.first_mut().expect("one local credit");
    credit.credited_as = Some("Miles".into());
    credit.attributes = vec![model::CreditAttribute {
        id: Some("instrument-type".into()),
        name: "instrument".into(),
        value: Some("electric piano".into()),
        credited_as: Some("Fender Rhodes".into()),
    }];
    credit.began = Some("1959-03-02".into());
    credit.ended = Some("1959-04-22".into());
    credit.order = Some(1);
    credit.source = "booklet".into();
    credit.source_id = Some("credit-row-1".into());

    let decoded = from_json(&to_json(&original)).expect("read back");
    let credit = decoded.credits.first().expect("one decoded credit");
    assert_eq!(credit.credited_as.as_deref(), Some("Miles"));
    assert_eq!(credit.attributes, original.credits[0].attributes);
    assert_eq!(credit.began.as_deref(), Some("1959-03-02"));
    assert_eq!(credit.ended.as_deref(), Some("1959-04-22"));
    assert_eq!(credit.order, Some(1));
    assert_eq!(credit.source, "booklet");
    assert_eq!(credit.source_id.as_deref(), Some("credit-row-1"));
}

#[test]
fn round_trip_through_json_text() {
    let original = example_catalog();
    let text = to_json(&original).to_string_compact();
    let read_back = from_json(&json::parse(&text).unwrap()).unwrap();
    assert_eq!(read_back.tracks[0].title, "So What");
}

#[test]
fn works_and_their_recording_links_survive_the_round_trip() {
    let mut original = example_catalog();
    original.works.push(Work {
        id: 0,
        title: "So What".into(),
        key: "so what".into(),
        mbid: "composition-so-what".into(),
        recording_ids: vec![0],
    });
    original.recordings[0].work_ids.push(0);

    let decoded = from_json(&to_json(&original)).expect("read back");
    assert_eq!(decoded.works.len(), 1);
    assert_eq!(decoded.works[0].mbid, "composition-so-what");
    assert_eq!(decoded.works[0].recording_ids, vec![0]);
    assert_eq!(decoded.recordings[0].work_ids, vec![0]);
}

#[test]
fn a_catalog_written_before_recordings_gains_them_without_title_matching() {
    let original = example_catalog();
    let mut encoded = to_json(&original);
    // An empty table is how a pre-canonical document is represented in this
    // fixture; old documents simply have no `recording` key, which the
    // reader treats the same way.
    encoded.set("recording", Json::Arr(Vec::new()));

    let migrated = from_json(&encoded).expect("legacy catalog migrates");
    assert_eq!(migrated.recordings.len(), migrated.tracks.len());
    let placement = &migrated.tracks[0];
    let recording = migrated
        .recording(placement.recording_id)
        .expect("recording");
    assert_eq!(recording.track_ids, vec![placement.id]);
    assert_eq!(recording.title, placement.title);
}

#[test]
fn legacy_recordings_group_uuid_case_variants_and_keep_opaque_ids_literal() {
    let identifiers = [
        "abcdefab-1234-5678-9876-123456789abc",
        "ABCDEFAB-1234-5678-9876-123456789ABC",
        "legacy-recording",
        "Legacy-recording",
    ];
    let catalog = model::build(
        identifiers
            .iter()
            .copied()
            .enumerate()
            .map(|(index, id)| {
                model::tests::track(
                    &format!("/music/{index}.flac"),
                    &[("title", "The title"), ("musicbrainz_recordingid", id)],
                    1000,
                )
            })
            .collect(),
        vec!["/music".into()],
        1,
        &[],
    );
    let mut legacy = to_json(&catalog);
    legacy.set("recording", Json::Arr(Vec::new()));

    let restored = from_json(&legacy).unwrap();
    assert_eq!(restored.recordings.len(), 3);
    assert_eq!(restored.recordings[0].track_ids, [0, 1]);
    assert_eq!(restored.recordings[1].track_ids, [2]);
    assert_eq!(restored.recordings[2].track_ids, [3]);
    let identifiers_after: Vec<_> = restored
        .tracks
        .iter()
        .map(|track| track.mbid.as_deref().unwrap())
        .collect();
    assert_eq!(identifiers_after, identifiers);
}

#[test]
fn reconstructing_a_legacy_recording_uses_its_first_known_isrc() {
    let mut catalog = model::build(
        [" \t\0", "USABC2600002", "USABC2600003"]
            .into_iter()
            .enumerate()
            .map(|(index, isrc)| {
                model::tests::track(
                    &format!("/music/{index}.flac"),
                    &[
                        ("title", "Recording"),
                        (
                            "musicbrainz_recordingid",
                            "abcdefab-1234-5678-9876-123456789abc",
                        ),
                        ("isrc", isrc),
                    ],
                    1000,
                )
            })
            .collect(),
        vec!["/music".into()],
        1,
        &[],
    );
    catalog.tracks[0].isrc = Some(" \t\0".into());
    let mut legacy = to_json(&catalog);
    legacy.set("recording", Json::Arr(Vec::new()));

    let migrated = from_json(&legacy).unwrap();
    assert_eq!(migrated.recordings.len(), 1);
    assert_eq!(migrated.recordings[0].isrc.as_deref(), Some("USABC2600002"));
    assert_eq!(migrated.recordings[0].track_ids, [0, 1, 2]);
    assert_eq!(migrated.tracks[0].isrc, catalog.tracks[0].isrc);
    assert_eq!(migrated.tracks[2].isrc, catalog.tracks[2].isrc);
}

#[test]
fn an_integrity_verdict_survives_the_round_trip() {
    let mut original = example_catalog();
    original.files[0].integrity = Some(IntegrityRecord {
        verdict: audit::integrity::Verdict::Damaged {
            detail: "frame 12: audio checksum mismatch".into(),
        },
        method: audit::integrity::FLAC_METHOD.into(),
        checked_at: 1_700_000_500,
    });
    let dir = std::env::temp_dir().join(format!("aede_verdict_store_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = catalog_path(&dir);
    save(&original, &path).unwrap();
    let read_back = load(&path).unwrap().unwrap();
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(crate::conclusions::conclusions_path(&dir));
    let record = read_back.files[0]
        .integrity
        .as_ref()
        .expect("the verdict is kept");
    assert_eq!(record.method, audit::integrity::FLAC_METHOD);
    assert_eq!(record.checked_at, 1_700_000_500);
    match &record.verdict {
        audit::integrity::Verdict::Damaged { detail } => {
            assert!(detail.contains("frame 12"), "detail kept: {detail}")
        }
        other => panic!("wrong verdict: {other:?}"),
    }
}

#[test]
fn legacy_verdicts_validate_provenance_before_migration() {
    let mut legacy = to_json(&example_catalog());
    let file = legacy.get("file").unwrap().as_arr().unwrap()[0].clone();
    let directory = crate::store_lock::test_support::Directory::new("inline_integrity");
    let path = catalog_path(directory.path());
    for verdict in [
        r#"{"state":"intact","method":12}"#,
        r#"{"state":"damaged","detail":[]}"#,
        r#"{"state":"intact","checked_at":"12"}"#,
    ] {
        let mut row = file.clone();
        row.set("integrity", json::parse(verdict).unwrap());
        legacy.set("file", Json::Arr(vec![row]));
        let original = legacy.to_string_compact();
        std::fs::write(&path, &original).unwrap();
        assert!(matches!(
            sqlite::migrate(directory.path()),
            Err(StoreError::Invalid("unreadable integrity verdict"))
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(!directory.path().join(sqlite::FILE).exists());
        assert!(!crate::conclusions::conclusions_path(directory.path()).exists());
    }

    for verdict in [
        r#"{"state":"intact"}"#,
        r#"{"state":"intact","method":null,"detail":null,"checked_at":null}"#,
        r#"{"state":"intact","method":"","detail":"","checked_at":0}"#,
    ] {
        let mut row = file.clone();
        row.set("integrity", json::parse(verdict).unwrap());
        let restored = file_from_json(&row).unwrap().integrity.unwrap();
        assert!(matches!(
            restored.verdict,
            audit::integrity::Verdict::Intact
        ));
        assert_eq!(restored.checked_at, 0);
        assert!(restored.method.is_empty());
    }
    let mut row = file;
    row.set(
        "integrity",
        json::parse(r#"{"state":"future verdict"}"#).unwrap(),
    );
    assert!(file_from_json(&row).unwrap().integrity.is_none());
}

#[test]
fn legacy_conclusions_are_migrated_before_catalog_is_rewritten() {
    let original = example_catalog();
    let mut legacy = to_json(&original);
    let mut file = legacy.get("file").unwrap().as_arr().unwrap()[0].clone();
    let mut verdict = Json::obj();
    verdict.set("state", "intact".into());
    verdict.set("method", "flac-frame-crc".into());
    verdict.set("checked_at", 1_700_000_500u64.into());
    file.set("integrity", verdict);
    legacy.set("file", Json::Arr(vec![file]));
    let mut analysis = Json::obj();
    analysis.set("path", "/music/waiting.flac".into());
    analysis.set("source", "flaccompagnon".into());
    legacy.set("analysis", Json::Arr(vec![analysis]));

    let dir = std::env::temp_dir().join(format!("aede_legacy_migration_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = catalog_path(&dir);
    std::fs::write(&path, legacy.to_string_compact()).unwrap();
    let migrated = load(&path).unwrap().unwrap();
    let conclusions_path = crate::conclusions::conclusions_path(&dir);
    assert!(
        !conclusions_path.exists(),
        "reading must not migrate on disk"
    );
    assert!(migrated.files[0].integrity.is_some());
    assert_eq!(migrated.analyses.len(), 1);
    save(&migrated, &path).unwrap();
    assert!(conclusions_path.exists(), "expensive data survives rewrite");
    let compact = std::fs::read_to_string(&path).unwrap();
    assert!(!compact.contains("integrity"));
    assert!(!compact.contains("\"analysis\""));
    let reloaded = load(&path).unwrap().unwrap();
    assert!(reloaded.files[0].integrity.is_some());
    assert_eq!(reloaded.analyses.len(), 1);
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(conclusions_path);
}

#[test]
fn an_unreadable_conclusions_store_does_not_rewrite_a_legacy_catalog() {
    let mut legacy = to_json(&example_catalog());
    let mut file = legacy.get("file").unwrap().as_arr().unwrap()[0].clone();
    let mut verdict = Json::obj();
    verdict.set("state", "intact".into());
    verdict.set("method", "flac-frame-crc".into());
    file.set("integrity", verdict);
    legacy.set("file", Json::Arr(vec![file]));
    let original = legacy.to_string_compact();

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "aede_failed_legacy_migration_{}_{}",
        std::process::id(),
        nonce
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = catalog_path(&dir);
    let conclusions_path = crate::conclusions::conclusions_path(&dir);
    std::fs::write(&path, &original).unwrap();
    std::fs::write(&conclusions_path, "not-json").unwrap();

    assert!(load(&path).is_err());
    assert!(save(&example_catalog(), &path).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    assert_eq!(
        std::fs::read_to_string(&conclusions_path).unwrap(),
        "not-json"
    );

    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(conclusions_path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn a_file_never_checked_stores_nothing() {
    // Absent, not "false": a file that was never looked at must not be
    // confused with one that carries no checksum.
    let text = to_json(&example_catalog()).to_string_compact();
    assert!(!text.contains("integrity"), "nothing is written");
    let read_back = from_json(&json::parse(&text).unwrap()).unwrap();
    assert!(read_back.files[0].integrity.is_none());
}

#[test]
fn relations_inferred_under_older_rules_are_rebuilt_on_load() {
    // Upgrading Aède must not require a rescan to get the benefit of a new
    // inference, and must not cost the integrity verdicts a rebuilt
    // catalog would lose.
    // Two performers on one track, which is what a relation is made of.
    let mut tags = RawTags::default();
    tags.insert("title", "Sous le vent");
    tags.insert("artist", "Garou feat. Céline Dion");
    tags.insert("album", "Duos");
    tags.properties.duration_ms = Some(200_000);
    let original = model::build(
        vec![ScannedFile {
            path: "/music/Duos/01.flac".into(),
            size: 1_000,
            mtime: 0,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".into()],
        0,
        &[],
    );
    assert!(!original.relations.is_empty(), "the fixture has relations");

    let mut encoded = to_json(&original);
    encoded.set("relation_rules", 0u32.into());
    encoded.set("relation", Json::Arr(Vec::new()));

    let read_back = from_json(&encoded).expect("an older catalog still loads");
    assert_eq!(
        read_back.relations.len(),
        original.relations.len(),
        "the relations were recomputed from the credits"
    );

    // A catalog written by this version is left exactly as it is.
    let current = to_json(&read_back);
    assert_eq!(
        current.field_u32("relation_rules"),
        Some(model::RELATION_RULES)
    );
}

#[test]
fn incompatible_version_is_refused() {
    let mut encoded = to_json(&example_catalog());
    encoded.set("format_version", 999u32.into());
    assert!(matches!(
        from_json(&encoded),
        Err(StoreError::Version { .. })
    ));
}

#[test]
fn inconsistent_identifiers_are_refused() {
    let mut encoded = to_json(&example_catalog());
    if let Some(Json::Arr(files)) = encoded.get("file").cloned().as_mut() {
        files[0].set("id", 7u32.into());
        encoded.set("file", Json::Arr(files.clone()));
    }
    assert!(matches!(from_json(&encoded), Err(StoreError::Invalid(_))));
}

#[test]
fn atomic_save() {
    let folder = std::env::temp_dir().join("aede_test_store");
    let _ = std::fs::remove_dir_all(&folder);
    let path = catalog_path(&folder);

    assert!(load(&path).unwrap().is_none(), "no catalog to begin with");
    save(&example_catalog(), &path).expect("write");
    let read_back = load(&path).expect("read").expect("present");
    assert_eq!(read_back.tracks.len(), 1);
    // No temporary file must remain.
    assert!(!path.with_extension("json.tmp").exists());
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn catalog_entry_dates_are_optional_but_reject_malformed_values() {
    let mut original = example_catalog();
    let path = original.files[0].path.clone();
    original.file_added_at.insert(path.clone(), 123);
    let mut value = to_json(&original);
    assert_eq!(
        from_json(&value).unwrap().file_added_at.get(&path),
        Some(&123)
    );
    let mut files = value.get("file").unwrap().as_arr().unwrap().to_vec();
    files[0].set("added_at", "unknown".into());
    value.set("file", Json::Arr(files));
    assert!(from_json(&value).is_err());
    assert!(
        from_json(&to_json(&example_catalog()))
            .unwrap()
            .file_added_at
            .is_empty()
    );
}

#[test]
fn per_file_metadata_revisions_round_trip_without_inventing_legacy_admission() {
    let mut catalog = example_catalog();
    let path = catalog.files[0].path.clone();
    catalog.file_metadata_revisions.insert(path, 1);
    let encoded = to_json(&catalog).to_string_pretty();
    assert_eq!(
        from_json(&crate::json::parse(&encoded).unwrap())
            .unwrap()
            .file_metadata_revisions,
        catalog.file_metadata_revisions
    );
    let legacy = encoded.replace("\"metadata_revision\": 1,", "");
    assert_ne!(legacy, encoded);
    assert!(
        from_json(&crate::json::parse(&legacy).unwrap())
            .unwrap()
            .file_metadata_revisions
            .is_empty()
    );
    for value in ["null", "true", "-1", "1.5", "\"1\"", "4294967296"] {
        let invalid = encoded.replace(
            "\"metadata_revision\": 1",
            &format!("\"metadata_revision\": {value}"),
        );
        assert!(from_json(&crate::json::parse(&invalid).unwrap()).is_err());
    }
}

#[test]
fn m0_audit_supplied_catalogue_properties_cannot_silently_change_on_load() {
    fn set(document: &mut Json, table: &str, field: &str, value: Option<Json>) {
        if table == "catalog" {
            let Json::Obj(fields) = document else {
                panic!("a catalogue is an object")
            };
            match value {
                Some(value) => {
                    fields.insert(field.into(), value);
                }
                None => {
                    fields.remove(field);
                }
            }
        } else {
            let mut table_rows = rows(document, table).to_vec();
            let Json::Obj(fields) = &mut table_rows[0] else {
                panic!("a stored row is an object")
            };
            match value {
                Some(value) => {
                    fields.insert(field.into(), value);
                }
                None => {
                    fields.remove(field);
                }
            }
            document.set(table, Json::Arr(table_rows));
        }
    }
    fn get<'a>(document: &'a Json, table: &str, field: &str) -> Option<&'a Json> {
        if table == "catalog" {
            document.get(field)
        } else {
            rows(document, table)[0].get(field)
        }
    }

    let mut catalog = example_catalog();
    catalog.releases[0].is_compilation = true;
    catalog.releases[0].album_artist_id = None;
    catalog.releases[0].release_group_id = Some(0);
    catalog.releases[0].release_group_mbid = Some("11111111-1111-4111-8111-111111111111".into());
    catalog.release_groups.push(model::ReleaseGroup {
        id: 0,
        title: "Kind of Blue".into(),
        key: "kind of blue".into(),
        mbid: catalog.releases[0].release_group_mbid.clone().unwrap(),
        release_ids: vec![0],
    });
    catalog.works.push(model::Work {
        id: 0,
        title: "So What".into(),
        key: "so what".into(),
        mbid: "22222222-2222-4222-8222-222222222222".into(),
        recording_ids: vec![0],
    });
    catalog.recordings[0].work_ids.push(0);
    catalog.credits[0].attributes.push(model::CreditAttribute {
        id: Some("instrument".into()),
        name: "guitar".into(),
        value: Some("electric".into()),
        credited_as: Some("lead guitar".into()),
    });
    model::rebuild_relations(&mut catalog);
    let original = to_json(&catalog);
    let restored = from_json(&original).expect("the control catalogue is valid");
    assert_eq!(to_json(&restored), original);
    let data = crate::user::UserData::default();
    let context = crate::query::Context::new(&restored, &data, crate::user::LOCAL_USER);
    for expression in ["compilation:true", "year:1959", "duration:545"] {
        assert_eq!(
            crate::query::run(&crate::query::parse(expression).unwrap(), &context),
            [0],
            "{expression}"
        );
    }

    // (table, field, scalar type, historical encoded default). Required IDs/kinds,
    // strict file properties and required work MBIDs already have their own guards.
    let mut fields = Vec::new();
    for (table, names) in [
        ("artist", &["name", "sort_name", "key"][..]),
        ("release", &["title", "key", "folder"][..]),
        ("release_group", &["title", "key", "mbid"][..]),
        ("track", &["title"][..]),
        ("recording", &["title", "key"][..]),
        ("work", &["title", "key"][..]),
        ("label", &["name", "key"][..]),
        ("genre", &["name", "key"][..]),
        ("credit", &["role"][..]),
        ("relation", &["kind", "source"][..]),
    ] {
        fields.extend(
            names
                .iter()
                .map(|&field| (table, field, 's', Json::from(""))),
        );
    }
    for (table, names) in [
        ("artist", &["mbid"][..]),
        (
            "release",
            &[
                "date",
                "catalog_number",
                "barcode",
                "media",
                "mbid",
                "release_group_mbid",
                "cover_path",
            ][..],
        ),
        ("track", &["isrc", "mbid"][..]),
        ("recording", &["isrc", "mbid"][..]),
        ("label", &["mbid"][..]),
        (
            "credit",
            &["credited_as", "began", "ended", "source_id"][..],
        ),
    ] {
        fields.extend(names.iter().map(|&field| (table, field, 's', Json::Null)));
    }
    for (table, field) in [
        ("release", "year"),
        ("track", "disc_no"),
        ("track", "track_no"),
        ("credit", "order"),
    ] {
        fields.push((table, field, 'u', Json::Null));
    }
    fields.extend([
        ("track", "duration_ms", 'l', Json::Null),
        ("release", "is_compilation", 'b', Json::Bool(false)),
        ("credit", "source", 's', Json::from("tags")),
        ("relation", "weight", 'u', Json::from(1u32)),
        ("catalog", "scanned_at", 'l', Json::from(0u64)),
        (
            "catalog",
            "relation_rules",
            'u',
            Json::from(model::RELATION_RULES),
        ),
    ]);
    let mut invalid = Vec::new();
    for (table, field, kind, _) in &fields {
        let values = match kind {
            's' => vec![
                42u32.into(),
                Json::Bool(false),
                Json::Arr(vec![]),
                Json::obj(),
            ],
            'b' => vec!["true".into(), 1u32.into(), Json::Arr(vec![]), Json::obj()],
            _ => vec![
                "1959".into(),
                (-1i64).into(),
                1.5f64.into(),
                Json::Bool(true),
                Json::Arr(vec![]),
                Json::obj(),
                if *kind == 'l' {
                    Json::Num(u64::MAX as f64)
                } else {
                    (u64::from(u32::MAX) + 1).into()
                },
            ],
        };
        invalid.extend(values.into_iter().map(|value| (*table, *field, value)));
    }
    // Attribute arrays and their known scalar fields cannot silently lose rows or values.
    let attribute = rows(&original, "credit")[0]
        .get("attributes")
        .unwrap()
        .as_arr()
        .unwrap()[0]
        .clone();
    let mut malformed_attributes = vec![
        Json::Bool(false),
        42u32.into(),
        "attributes".into(),
        Json::obj(),
    ];
    for value in [
        Json::Null,
        Json::Bool(true),
        42u32.into(),
        "row".into(),
        Json::Arr(vec![]),
        Json::obj(),
    ] {
        malformed_attributes.push(Json::Arr(vec![value]));
    }
    for field in ["id", "name", "value", "credited_as"] {
        for value in [
            Json::Bool(true),
            42u32.into(),
            Json::Arr(vec![]),
            Json::obj(),
        ] {
            let mut row = attribute.clone();
            row.set(field, value);
            malformed_attributes.push(Json::Arr(vec![row]));
        }
    }
    let mut unnamed = attribute.clone();
    unnamed.set("name", Json::Null);
    malformed_attributes.push(Json::Arr(vec![unnamed]));
    invalid.extend(
        malformed_attributes
            .into_iter()
            .map(|value| ("credit", "attributes", value)),
    );

    let mut accepted = 0;
    let mut samples = Vec::new();
    for version in 1..=FORMAT_VERSION {
        for (table, field, value) in &invalid {
            let mut document = original.clone();
            document.set("format_version", version.into());
            set(&mut document, table, field, Some(value.clone()));
            if let Ok(loaded) = from_json(&document) {
                accepted += 1;
                if samples.len() < 12 {
                    samples.push(format!(
                        "v{version} accepted {table}.{field}={value:?}, rewritten as {:?}",
                        get(&to_json(&loaded), table, field)
                    ));
                }
            }
        }
        for (table, field, _, default) in &fields {
            for value in [None, Some(Json::Null)] {
                let mut document = original.clone();
                document.set("format_version", version.into());
                set(&mut document, table, field, value);
                let encoded = to_json(&from_json(&document).unwrap());
                assert_eq!(
                    get(&encoded, table, field),
                    Some(default),
                    "v{version} {table}.{field} historical default"
                );
            }
        }
    }
    for (table, field, kind, _) in &fields {
        for upper in [false, true] {
            let value = match kind {
                's' => Json::from(if upper { "retained literal text" } else { "" }),
                'b' => Json::Bool(upper),
                'l' => Json::from(if upper { 1u64 << 53 } else { 0 }),
                _ => Json::from(if upper { u32::MAX } else { 0 }),
            };
            let mut document = original.clone();
            set(&mut document, table, field, Some(value.clone()));
            let encoded = to_json(&from_json(&document).unwrap());
            let expected = if *field == "relation_rules" {
                Json::from(model::RELATION_RULES)
            } else {
                value
            };
            assert_eq!(
                get(&encoded, table, field),
                Some(&expected),
                "valid {table}.{field}"
            );
        }
    }
    for value in [None, Some(Json::Null), Some(Json::Arr(vec![]))] {
        let mut document = original.clone();
        set(&mut document, "credit", "attributes", value);
        assert!(
            from_json(&document).unwrap().credits[0]
                .attributes
                .is_empty()
        );
    }
    for field in ["id", "value", "credited_as"] {
        for value in [None, Some(Json::Null)] {
            let mut row = attribute.clone();
            let Json::Obj(map) = &mut row else {
                unreachable!()
            };
            match value {
                Some(value) => {
                    map.insert(field.into(), value);
                }
                None => {
                    map.remove(field);
                }
            }
            let mut document = original.clone();
            set(
                &mut document,
                "credit",
                "attributes",
                Some(Json::Arr(vec![row])),
            );
            assert_eq!(
                to_json(&from_json(&document).unwrap())
                    .get("credit")
                    .unwrap()
                    .as_arr()
                    .unwrap()[0]
                    .get("attributes")
                    .unwrap()
                    .as_arr()
                    .unwrap()[0]
                    .get(field),
                Some(&Json::Null)
            );
        }
    }

    let directory =
        crate::store_lock::test_support::Directory::new("supplied_catalogue_properties");
    let mut persisted: Vec<_> = fields
        .iter()
        .map(|(table, field, _, _)| (*table, *field, Json::obj()))
        .collect();
    persisted.push(("credit", "attributes", Json::Bool(false)));
    for sqlite in [false, true] {
        let path = directory
            .path()
            .join(if sqlite { sqlite::FILE } else { CATALOG_FILE });
        for (table, field, value) in &persisted {
            let mut document = original.clone();
            set(&mut document, table, field, Some(value.clone()));
            if sqlite {
                sqlite::legacy_tests::save_fixture(&path, &catalog);
                let connection = rusqlite::Connection::open(&path).unwrap();
                if *table == "catalog" {
                    let payload: String = connection
                        .query_row("SELECT payload FROM catalog_header", [], |row| row.get(0))
                        .unwrap();
                    let mut header = crate::json::parse(&payload).unwrap();
                    header.set(field, value.clone());
                    connection
                        .execute(
                            "UPDATE catalog_header SET payload=?",
                            [header.to_string_compact()],
                        )
                        .unwrap();
                } else {
                    connection
                        .execute(
                            "UPDATE catalog_row SET payload=? WHERE kind=? AND ordinal=0",
                            rusqlite::params![rows(&document, table)[0].to_string_compact(), table],
                        )
                        .unwrap();
                }
                connection.close().unwrap();
            } else {
                std::fs::write(&path, document.to_string_compact()).unwrap();
            }
            let before = std::fs::read(&path).unwrap();
            let loaded = load(&path);
            assert_eq!(
                std::fs::read(&path).unwrap(),
                before,
                "admission is read-only"
            );
            if !matches!(loaded, Err(StoreError::Invalid(_))) {
                accepted += 1;
                if samples.len() < 16 {
                    samples.push(format!(
                        "sqlite={sqlite} did not refuse malformed {table}.{field}"
                    ));
                }
            }
        }
    }
    assert_eq!(
        accepted,
        0,
        "malformed known properties changed on admission:\n{}",
        samples.join("\n")
    );
}
