//! Tests for [`super`], split out of `backup.rs`.
//!
//! What is worth pinning here is not that JSON round-trips — three modules
//! already prove that about themselves — but the two decisions this envelope
//! makes: that the stores are nested **unchanged**, and that each of them is
//! refused **on its own**.

use super::*;
use crate::model::builder::{ScannedFile, build};
use crate::sources::{ArtistFacts, Confidence, Facts, SourceRecord};
use crate::tags::RawTags;

#[test]
fn backup_read_refuses_duplicate_store_and_nested_keys() {
    let dir = crate::store_lock::test_support::Directory::new("backup-duplicate-keys");
    let path = dir.path().join("duplicate.aede");
    let personal = crate::user::to_json(&user()).to_string_compact();
    let duplicate_top = format!(
        r#"{{"format_version":{BACKUP_FORMAT_VERSION},"user":{personal},"\u0075ser":null}}"#
    );
    let duplicate_nested = format!(
        r#"{{"format_version":{BACKUP_FORMAT_VERSION},"user":{{"format_version":{},"annotations":[],"annotations":[]}}}}"#,
        crate::user::USER_FORMAT_VERSION
    );
    for document in [duplicate_top, duplicate_nested] {
        std::fs::write(&path, &document).unwrap();
        let Err(StoreError::BackupParse(error)) = read(&path) else {
            panic!("archive with duplicate keys was not refused: {document}");
        };
        assert!(error.to_string().contains("duplicate object key"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), document);
    }
    let unique = format!(r#"{{"format_version":{BACKUP_FORMAT_VERSION},"user":{personal}}}"#);
    std::fs::write(&path, unique).unwrap();
    assert!(read(&path).unwrap().user.held().is_some());
}

#[test]
fn m2_storage_audit_explicit_restore_repairs_a_corrupt_catalogue_without_changing_storage_choice() {
    let mut minimal = whole();
    minimal.conclusions = Part::Empty;
    minimal.user = Part::Empty;
    minimal.sources = Part::Empty;
    let bundle = from_json(&to_json(&minimal)).unwrap();
    let expected = crate::store::to_json(bundle.catalog.held().unwrap());
    for corruption in ["sqlite-bytes", "sqlite-header", "json-bytes"] {
        let target = temporary_directory("restore_corrupt_catalogue");
        let sqlite = corruption.starts_with("sqlite");
        if sqlite {
            crate::store::sqlite::migrate(&target).unwrap();
        }
        let selected = crate::store::catalog_path(&target);
        crate::store::save_catalog_only(bundle.catalog.held().unwrap(), &selected).unwrap();
        if corruption == "sqlite-header" {
            rusqlite::Connection::open(&selected)
                .unwrap()
                .execute_batch("DROP TABLE catalog_header;")
                .unwrap();
        } else {
            std::fs::write(&selected, b"unreadable catalogue bytes").unwrap();
        }
        let legacy = target.join(crate::store::CATALOG_FILE);
        if sqlite {
            std::fs::write(&legacy, b"retained pre-migration snapshot").unwrap();
        }
        crate::user::save(&user(), &crate::user::user_path(&target)).unwrap();
        crate::sources::save(&sources(), &crate::sources::sources_path(&target)).unwrap();
        std::fs::write(
            crate::conclusions::conclusions_path(&target),
            b"retained unreadable independent conclusions",
        )
        .unwrap();
        let retained = || {
            [
                crate::user::user_path(&target),
                crate::sources::sources_path(&target),
                crate::conclusions::conclusions_path(&target),
            ]
            .map(|path| std::fs::read(path).unwrap())
        };
        let before = retained();
        let corrupt_bytes = std::fs::read(&selected).unwrap();
        if sqlite {
            assert!(
                crate::store::save_catalog_only(bundle.catalog.held().unwrap(), &selected).is_err(),
                "an ordinary publication must still refuse an unreadable prior database"
            );
            assert_eq!(std::fs::read(&selected).unwrap(), corrupt_bytes);
        }
        let restored = restore_to(&bundle, &target);
        assert!(
            restored.is_ok(),
            "a valid explicitly restored catalogue must replace {corruption}: {restored:?}"
        );
        assert_eq!(restored.unwrap(), 1);
        let active = crate::store::catalog_path(&target);
        assert_eq!(crate::store::sqlite::is_catalog(&active), sqlite);
        assert_eq!(
            crate::store::to_json(&crate::store::load_catalog_only(&active).unwrap().unwrap()),
            expected
        );
        assert_eq!(retained(), before, "absent backup parts stay untouched");
        if sqlite {
            assert_eq!(
                std::fs::read(legacy).unwrap(),
                b"retained pre-migration snapshot"
            );
        }
        std::fs::remove_dir_all(target).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn capture_records_dangling_store_links_as_unreadable_parts() {
    use std::os::unix::fs::symlink;

    let directory = crate::store_lock::test_support::Directory::new("backup-offline-links");
    let data = directory.path();
    let missing = data.join("offline");
    let catalog_path = data.join(crate::store::CATALOG_FILE);
    let conclusions_path = crate::conclusions::conclusions_path(data);
    let sources_path = crate::sources::sources_path(data);
    let user_path = crate::user::user_path(data);
    for path in [&catalog_path, &conclusions_path, &sources_path] {
        symlink(&missing, path).unwrap();
    }
    crate::user::save(&user(), &user_path).unwrap();

    let captured = capture(data);
    assert!(matches!(captured.catalog, Part::Unreadable(_)));
    assert!(matches!(captured.conclusions, Part::Unreadable(_)));
    assert!(matches!(captured.sources, Part::Unreadable(_)));
    assert!(matches!(captured.accounts, Part::Empty));
    let saved = data.join("backup.json");
    write(&captured, &saved).unwrap();
    let reopened = read(&saved).unwrap();
    assert!(matches!(reopened.catalog, Part::Unreadable(_)));
    assert!(matches!(reopened.conclusions, Part::Unreadable(_)));
    assert!(matches!(reopened.sources, Part::Unreadable(_)));
    assert!(reopened.user.held().is_some());

    std::fs::remove_file(&user_path).unwrap();
    symlink(&missing, &user_path).unwrap();
    assert!(matches!(capture(data).user, Part::Unreadable(_)));
    for path in [&catalog_path, &conclusions_path, &sources_path, &user_path] {
        assert_eq!(std::fs::read_link(path).unwrap(), missing);
    }
    assert!(!missing.exists());
}

#[test]
fn backup_keeps_legacy_eac_baselines_even_without_a_catalogue() {
    let directory = temporary_directory("rip_references");
    std::fs::create_dir(directory.join("eac")).unwrap();
    let digest =
        serde_json::json!({"md5":"0".repeat(32),"crc32":"0".repeat(8),"sha256":"a".repeat(64)});
    let report = serde_json::json!({"version":1,"stamps":[],"report":{
        "reference":"release:example","checked_at":12,"current":false,"logs":[{
        "id":"1111111111111111","name":"rip.log","error":null,
        "log":{"version":1,"encoding":"UTF-8","text":"","sessions":[]},
        "checks":[{"session":0,"track":1,"id":"track:example","audio_crc":"unknown","actual_crc":null,
        "file_digest":digest,"reference_digest":digest,"baseline":"unknown","flac_md5":null,"reason":null}]}]}});
    std::fs::write(
        directory
            .join("eac")
            .join(format!("{}.json", "1".repeat(32))),
        report.to_string(),
    )
    .unwrap();
    let made = capture(&directory);
    assert!(
        !made.is_empty(),
        "the only irreplaceable reference was omitted"
    );
    let restored = from_json(&to_json(&made)).unwrap();
    let target = temporary_directory("restored_rip_references");
    restore_to(&restored, &target).unwrap();
    assert!(
        to_json(&capture(&target))
            .to_string_compact()
            .contains(&"a".repeat(64))
    );
    // Before migration has retained every legacy reference, a conflicting cache must still refuse capture.
    let mut conflict = crate::integrity_store::load(&target).unwrap().unwrap();
    conflict.legacy_captured = false;
    conflict
        .rip_references
        .get_mut("release:example")
        .unwrap()
        .get_mut("track:example")
        .unwrap()
        .sha256 = "b".repeat(64);
    crate::integrity_store::save(&conflict, &directory).unwrap();
    assert!(matches!(capture(&directory).integrity, Part::Unreadable(_)));
    assert_eq!(
        crate::integrity_store::load(&directory)
            .unwrap()
            .unwrap()
            .rip_references["release:example"]["track:example"]
            .sha256,
        "b".repeat(64)
    );
    std::fs::remove_dir_all(directory).unwrap();
    std::fs::remove_dir_all(target).unwrap();
}

#[cfg(unix)]
#[test]
fn credential_archives_recheck_the_permissions_of_the_opened_source() {
    use std::os::unix::fs::PermissionsExt;
    let directory = temporary_directory("changed_read_permissions");
    let path = directory.join("backup.json");
    let mut backup = whole();
    backup.accounts = Part::Held(
        crate::accounts::Accounts::bootstrap("operator", "a long test passphrase", 10).unwrap(),
    );
    write(&backup, &path).unwrap();
    let result = read_with_open(&path, |path| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))?;
        let file = std::fs::File::open(path)?;
        // A private pathname after opening must not legitimize the different,
        // public descriptor that actually supplied the credential bytes.
        let replacement = path.with_extension("replacement");
        write(&backup, &replacement).unwrap();
        std::fs::rename(replacement, path)?;
        Ok(file)
    });
    std::fs::remove_dir_all(directory).unwrap();
    assert!(
        result.is_err(),
        "credentials must be protected on the descriptor read"
    );
}

#[test]
fn backup_read_refuses_a_source_replaced_before_it_is_opened() {
    let directory = temporary_directory("replaced_read_source");
    let path = directory.join("backup.json");
    write(&whole(), &path).unwrap();
    let result = read_with_open(&path, |path| {
        let replacement = path.with_extension("replacement");
        let mut other = whole();
        other.made_by = "a different source".into();
        write(&other, &replacement).unwrap();
        std::fs::rename(replacement, path)?;
        std::fs::File::open(path)
    });
    std::fs::remove_dir_all(directory).unwrap();
    assert!(result.is_err(), "replaced archives require a fresh read");
}

#[cfg(unix)]
#[test]
fn reading_an_archive_refuses_an_in_place_update_with_the_same_length_and_mtime() {
    let directory = crate::store_lock::test_support::Directory::new("edited_backup");
    let path = directory.path().join("backup.json");
    let mut archive = whole();
    let original = to_json(&archive).to_string_compact();
    archive.made_at += 1;
    let replacement = to_json(&archive).to_string_compact();
    assert_eq!(original.len(), replacement.len());
    std::fs::write(&path, &original).unwrap();
    let before = std::fs::metadata(&path).unwrap();
    let time = std::fs::FileTimes::new().set_modified(before.modified().unwrap());
    let result = read_with_open(&path, |path| {
        for _ in 0..=100 {
            std::fs::write(path, &replacement)?;
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)?
                .set_times(time)?;
            if !crate::scan::same_file_snapshot(&before, &std::fs::metadata(path)?) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let opened = std::fs::File::open(path)?;
        let changed = opened.metadata()?;
        assert_eq!(before.modified()?, changed.modified()?);
        assert!(!crate::scan::same_file_snapshot(&before, &changed));
        Ok(opened)
    });
    assert!(
        matches!(result, Err(StoreError::Io(error)) if error.to_string().contains("changed while reading"))
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), replacement);
    assert_eq!(read(&path).unwrap().made_at, archive.made_at);
}

#[test]
fn a_growing_backup_read_stops_at_the_inspected_length_and_refuses_short_reads() {
    let mut grown = std::io::Cursor::new(vec![b' '; 1024]);
    assert!(read_document(&mut grown, 4).is_err());
    assert_eq!(
        grown.position(),
        5,
        "an extending source cannot grow the allocation without bound"
    );
    let mut truncated = std::io::Cursor::new(vec![b' '; 3]);
    assert!(read_document(&mut truncated, 4).is_err());
    let mut complete = std::io::Cursor::new(vec![b' '; 4]);
    assert_eq!(read_document(&mut complete, 4).unwrap(), "    ");
}

fn temporary_directory(name: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let directory = std::env::temp_dir().join(format!(
        "aede_backup_{name}_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir(&directory).unwrap();
    directory
}

#[cfg(unix)]
#[test]
fn a_linked_backup_destination_cannot_overwrite_another_file() {
    let directory = temporary_directory("linked_output");
    let victim = directory.join("original");
    let output = directory.join("backup.json");
    std::fs::write(&victim, b"original bytes").unwrap();
    std::os::unix::fs::symlink(&victim, &output).unwrap();
    assert!(write(&whole(), &output).is_err());
    assert_eq!(std::fs::read(&victim).unwrap(), b"original bytes");
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn writing_a_backup_separates_a_destination_hard_link_from_its_original() {
    let directory = temporary_directory("hardlinked_output");
    let original = directory.join("original");
    let output = directory.join("backup.json");
    std::fs::write(&original, b"original bytes").unwrap();
    std::fs::hard_link(&original, &output).unwrap();
    write(&whole(), &output).unwrap();
    assert_eq!(std::fs::read(&original).unwrap(), b"original bytes");
    assert!(read(&output).unwrap().user.held().is_some());
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
    std::fs::remove_dir_all(directory).unwrap();
}

#[cfg(unix)]
#[test]
fn newly_written_backups_keep_personal_data_private() {
    use std::os::unix::fs::PermissionsExt;
    let directory = temporary_directory("private_output");
    let output = directory.join("backup.json");
    write(&whole(), &output).unwrap();
    let mode = std::fs::metadata(&output).unwrap().permissions().mode();
    assert_eq!(
        mode & 0o077,
        0,
        "other users must not read personal backup data"
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_missing_backup_parent_is_refused_without_creating_a_new_folder() {
    let directory = temporary_directory("missing_parent");
    let parent = directory.join("unmounted-player");
    assert!(write(&whole(), &parent.join("backup.json")).is_err());
    assert!(!parent.exists());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_new_backup_preserves_a_file_that_appears_at_its_destination() {
    let directory = crate::store_lock::test_support::Directory::new("backup-no-replace");
    let destination = directory.path().join("archive.aede");
    let backup = whole();
    assert!(!destination.exists());
    std::fs::write(&destination, b"saved by another writer").unwrap();

    assert!(write_new(&backup, &destination).is_err());
    assert_eq!(
        std::fs::read(&destination).unwrap(),
        b"saved by another writer"
    );
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    std::fs::remove_file(&destination).unwrap();
    write_new(&backup, &destination).unwrap();
    assert!(read(&destination).unwrap().catalog.held().is_some());
}

#[cfg(unix)]
#[test]
fn replacement_keeps_existing_backup_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let directory = temporary_directory("existing_permissions");
    let output = directory.join("backup.json");
    std::fs::write(&output, b"old archive").unwrap();
    std::fs::set_permissions(&output, std::fs::Permissions::from_mode(0o640)).unwrap();
    write(&whole(), &output).unwrap();
    assert_eq!(
        std::fs::metadata(&output).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert!(read(&output).unwrap().user.held().is_some());
    std::fs::remove_dir_all(directory).unwrap();
}

/// A catalog of one track.
fn catalog() -> Catalog {
    let mut tags = RawTags::default();
    tags.insert("artist", "Miles Davis");
    tags.insert("albumartist", "Miles Davis");
    tags.insert("album", "Kind of Blue");
    tags.insert("title", "So What");
    build(
        vec![ScannedFile {
            path: "/music/Miles Davis/Kind of Blue/01.flac".to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".to_string()],
        1,
        &[],
    )
}

fn user() -> UserData {
    UserData {
        set_aside: vec![crate::user::SetAside {
            owner: crate::user::LOCAL_USER.to_string(),
            release_group: "g2".to_string(),
            title: "Bitches Brew".to_string(),
            created_at: 1,
        }],
        ..Default::default()
    }
}

fn sources() -> Sources {
    let mut held = Sources::default();
    held.set(SourceRecord {
        key: "miles davis".to_string(),
        source: crate::sources::MUSICBRAINZ.to_string(),
        source_id: Some("561d854a".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            area: Some("United States".to_string()),
            country_code: Some("US".to_string()),
            ..Default::default()
        }),
    });
    held.set_review(crate::sources::SourceReview {
        entity: crate::user::EntityRef::new(crate::model::EntityKind::Artist, "miles davis"),
        source: crate::sources::MUSICBRAINZ.to_string(),
        source_id: Some("561d854a".to_string()),
        decision: crate::sources::ReviewDecision::Accepted,
        reviewed_at: 2,
    });
    held
}

fn whole() -> Backup {
    Backup {
        physical_photos: crate::backup::Part::Empty,
        integrity: Default::default(),
        made_at: 1_700_000_000,
        made_by: "0.3.0".to_string(),
        catalog: Part::Held(catalog()),
        conclusions: Part::Held(Conclusions::default()),
        user: Part::Held(user()),
        sources: Part::Held(sources()),
        accounts: Part::Empty,
        parental: Part::Empty,
    }
}

#[test]
fn credentials_are_independently_versioned_and_old_envelopes_hold_none() {
    let accounts =
        crate::accounts::Accounts::bootstrap("operator", "a long test passphrase", 10).unwrap();
    let mut backup = whole();
    backup.accounts = Part::Held(accounts.clone());
    let mut document = to_json(&backup);
    assert_eq!(
        document.get("accounts"),
        Some(&crate::accounts::to_json(&accounts))
    );
    assert_eq!(
        from_json(&document).unwrap().accounts.held(),
        Some(&accounts)
    );
    document.set("accounts", Json::obj());
    let readable = from_json(&document).unwrap();
    assert!(matches!(readable.accounts, Part::Unreadable(_)));
    assert!(readable.user.held().is_some());
    for version in [1_u32, 2] {
        document.set("format_version", version.into());
        assert!(matches!(
            from_json(&document).unwrap().accounts,
            Part::Empty
        ));
    }
}

#[test]
fn older_backup_envelopes_do_not_admit_physical_photo_parts() {
    let mut document = to_json(&whole());
    document.set("physical_photos", Json::obj());
    assert!(matches!(
        from_json(&document).unwrap().physical_photos,
        Part::Unreadable(_)
    ));
    for version in 1u32..=5 {
        document.set("format_version", version.into());
        let legacy = from_json(&document).unwrap();
        assert!(matches!(legacy.physical_photos, Part::Empty));
        assert!(legacy.user.held().is_some());
    }
}

#[test]
fn only_photographs_referenced_by_the_archived_inventory_can_be_written_or_restored() {
    use crate::physical::{Item, Photo, assets, put};
    use crate::store_lock::test_support::Directory;

    let folder = Directory::new("backup_photos_must_match_inventory");
    let owner = crate::user::LOCAL_USER;
    let item = "1".repeat(64);
    let mut personal = user();
    put(
        &mut personal,
        owner,
        &item,
        0,
        Item {
            title: "Test copy".into(),
            format: "cd".into(),
            status: "owned".into(),
            ..Default::default()
        },
        10,
    )
    .unwrap();
    let photo = Photo {
        id: "2".repeat(64),
        kind: "cover".into(),
        caption: "Original".into(),
        extension: "png".into(),
        source: None,
        credit: String::new(),
    };
    personal.physical_items[0].photos.push(photo.clone());
    let bytes = include_bytes!("../tests/fixtures/images/rgba.png");
    let mut bundle = whole();
    bundle.user = Part::Held(personal);
    bundle.physical_photos = Part::Held(vec![assets::Asset {
        owner: owner.into(),
        item: item.clone(),
        photo: photo.clone(),
        hex: assets::encode(bytes),
    }]);
    let archive = folder.path().join("backup.aede");
    write(&bundle, &archive).unwrap();
    let original = std::fs::read(&archive).unwrap();

    let mut orphaned = bundle.clone();
    orphaned.user = Part::Held(user());
    assert!(write(&orphaned, &archive).is_err());
    assert_eq!(std::fs::read(&archive).unwrap(), original);
    let target = Directory::new("restore_photos_must_match_inventory");
    let forged = from_json(&to_json(&orphaned)).unwrap();
    assert!(restore_to(&forged, target.path()).is_err());
    assert!(!target.path().join(assets::DIRECTORY).exists());
    assert!(!crate::store::catalog_path(target.path()).exists());

    restore_to(&read(&archive).unwrap(), target.path()).unwrap();
    assert_eq!(
        assets::read(target.path(), owner, &item, &photo).unwrap(),
        bytes
    );
}

#[test]
fn the_three_stores_are_nested_exactly_as_they_write_themselves() {
    // The decision this file rests on. Nothing here re-encodes a catalog, so a
    // field added to the catalog tomorrow is in the backup tomorrow with no
    // second writer to forget it — a fault that would only be discovered by
    // somebody restoring one.
    let document = to_json(&whole());
    for (key, theirs) in [
        ("catalog", crate::store::to_json(&catalog())),
        ("user", crate::user::to_json(&user())),
        ("sources", crate::sources::to_json(&sources())),
    ] {
        assert_eq!(
            document.get(key).map(Json::to_string_pretty),
            Some(theirs.to_string_pretty()),
            "{key} is nested byte for byte as its own module writes it"
        );
    }

    // And it comes back the same way.
    let back = from_json(&document).expect("a backup");
    assert_eq!(back.made_at, 1_700_000_000);
    assert_eq!(back.made_by, "0.3.0");
    assert_eq!(back.catalog.held().map(|c| c.tracks.len()), Some(1));
    assert_eq!(back.user.held().map(|u| u.set_aside.len()), Some(1));
    assert_eq!(back.sources.held().map(|s| s.records.len()), Some(1));
    assert_eq!(back.sources.held().map(|s| s.reviews.len()), Some(1));
}

#[test]
fn a_partial_archive_distinguishes_unreadable_stores_from_absent_ones() {
    let directory = crate::store_lock::test_support::Directory::new("backup-unreadable-parts");
    let source = directory.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let catalogue = crate::store::catalog_path(&source);
    crate::store::save_catalog_only(&catalog(), &catalogue).unwrap();
    let personal = crate::user::user_path(&source);
    let conclusions = crate::conclusions::conclusions_path(&source);
    for path in [&personal, &conclusions] {
        std::fs::write(path, b"unreadable store bytes").unwrap();
    }
    let captured = capture(&source);
    assert!(matches!(captured.user, Part::Unreadable(_)));
    assert!(matches!(captured.conclusions, Part::Unreadable(_)));

    let archive = directory.path().join("archive.json");
    write(&captured, &archive).unwrap();
    let held = read(&archive).unwrap();
    assert!(matches!(held.user, Part::Unreadable(_)));
    assert!(matches!(held.conclusions, Part::Unreadable(_)));
    assert!(matches!(held.sources, Part::Empty));
    assert!(held.catalog.held().is_some());

    let destination = directory.path().join("destination");
    std::fs::create_dir(&destination).unwrap();
    let restored_user = crate::user::user_path(&destination);
    crate::user::save(&user(), &restored_user).unwrap();
    let before = std::fs::read(&restored_user).unwrap();
    assert_eq!(restore_to(&held, &destination).unwrap(), 1);
    assert_eq!(std::fs::read(restored_user).unwrap(), before);
    for path in [personal, conclusions] {
        assert_eq!(std::fs::read(path).unwrap(), b"unreadable store bytes");
    }
}

#[test]
fn a_store_this_build_refuses_does_not_take_the_other_two_with_it() {
    // The reason the version check is not at the top. A backup written by an
    // Aède whose *catalog* format has since moved still holds the notes, which
    // nothing on earth can rebuild, and the fetched layer, which costs twenty
    // minutes of polite requests. Refusing the file outright would throw away
    // the irreplaceable third in order to protect the rebuildable one.
    let mut document = to_json(&whole());
    let mut ancient = crate::store::to_json(&catalog());
    ancient.set("format_version", (crate::store::FORMAT_VERSION + 1).into());
    document.set("catalog", ancient);

    let back = from_json(&document).expect("the envelope is still readable");
    match &back.catalog {
        Part::Unreadable(why) => assert!(
            why.contains("catalog"),
            "and it says so in the catalog's own words: {why}"
        ),
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(back.user.held().is_some(), "the notes are still there");
    assert!(back.sources.held().is_some(), "and so is the layer");
}

#[test]
fn an_envelope_of_another_version_is_refused_outright() {
    // The one check that *is* fatal, and the difference is worth stating: a
    // store this build cannot read sits inside a shape it understands, so the
    // rest can be reached. A shape it does not understand is not a shape to
    // guess at.
    let mut document = to_json(&whole());
    document.set("format_version", (BACKUP_FORMAT_VERSION + 1).into());
    assert!(from_json(&document).is_err());
    assert!(
        from_json(&Json::obj()).is_err(),
        "and a document that is not a backup at all is refused too"
    );
}

#[test]
fn a_store_that_did_not_exist_is_written_as_null_and_read_as_nothing() {
    // The distinction the whole `Part` enum exists for. "There was no
    // sources.json" and "there is one this build refuses" call for opposite
    // things to be done, and a restore that treated the second as the first
    // would silently drop a layer nobody agreed to lose.
    let thin = Backup {
        physical_photos: crate::backup::Part::Empty,
        integrity: Default::default(),
        made_at: 1,
        made_by: "0.3.0".to_string(),
        catalog: Part::Empty,
        conclusions: Part::Empty,
        user: Part::Held(user()),
        sources: Part::Empty,
        accounts: Part::Empty,
        parental: Part::Empty,
    };
    let document = to_json(&thin);
    // Written rather than left out: a key that is simply absent cannot be told
    // from a file that was cut short.
    assert_eq!(document.get("catalog"), Some(&Json::Null));
    assert_eq!(document.get("sources"), Some(&Json::Null));

    let back = from_json(&document).expect("a backup");
    assert!(matches!(back.catalog, Part::Empty));
    assert!(matches!(back.sources, Part::Empty));
    assert!(back.user.held().is_some());
    assert!(!back.is_empty(), "one store is worth backing up");
}

#[test]
fn a_backup_of_nothing_at_all_says_so() {
    // Writing an empty document and reporting success would teach a reader that
    // the command works — which is exactly the belief that costs them the
    // library later.
    let nothing = Backup {
        physical_photos: crate::backup::Part::Empty,
        integrity: Default::default(),
        made_at: 1,
        made_by: "0.3.0".to_string(),
        catalog: Part::Empty,
        conclusions: Part::Empty,
        user: Part::Empty,
        sources: Part::Empty,
        accounts: Part::Empty,
        parental: Part::Empty,
    };
    assert!(nothing.is_empty());
    assert!(!whole().is_empty());

    let mut document = to_json(&nothing);
    document.set("physical_photos", Json::Arr(Vec::new()));
    let decoded = from_json(&document).unwrap();
    assert!(decoded.is_empty());
    let target = crate::store_lock::test_support::Directory::new("backup-no-photos");
    assert!(restore_to(&decoded, target.path()).is_err());
    assert!(
        !target
            .path()
            .join(crate::physical::assets::DIRECTORY)
            .exists()
    );
}

#[test]
fn version_one_backup_recovers_embedded_conclusions() {
    let mut document = to_json(&whole());
    document.set("format_version", 1u32.into());
    let mut catalog = crate::store::to_json(&catalog());
    let mut file = catalog.get("file").unwrap().as_arr().unwrap()[0].clone();
    let mut verdict = Json::obj();
    verdict.set("state", "intact".into());
    verdict.set("method", "flac-frame-crc".into());
    file.set("integrity", verdict);
    catalog.set("file", Json::Arr(vec![file]));
    document.set("catalog", catalog);
    let restored = from_json(&document).unwrap();
    assert_eq!(restored.conclusions.held().unwrap().files.len(), 1);
    assert!(restored.user.held().is_some());
}

#[test]
fn it_goes_to_disk_and_comes_back() {
    let dir = std::env::temp_dir().join(format!(
        "aede_backup_{}",
        std::thread::current()
            .name()
            .unwrap_or("main")
            .replace("::", "_")
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let path = dir.join("backup.json");

    write(&whole(), &path).expect("written");
    let text = std::fs::read_to_string(&path).expect("readable");
    assert!(
        text.contains('\n'),
        "pretty rather than compact: this file exists to be opened by a worried \
         person, and half of what it is for is that they can see their notes in it"
    );

    let back = read(&path).expect("read back");
    assert_eq!(back.user.held().map(|u| u.set_aside.len()), Some(1));

    // A file that is not JSON at all is an error, not an empty backup.
    std::fs::write(&path, "not a backup").expect("written");
    assert!(read(&path).is_err());
    assert!(read(&dir.join("nothing here.json")).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parental_part_roundtrips_privately_without_turning_legacy_absence_into_reset() {
    let mut document = whole();
    let mut parental = crate::parental::ParentalStore::default();
    parental
        .set_policy(
            "listener",
            crate::parental::Policy {
                enabled: true,
                ..crate::parental::Policy::default()
            },
            0,
        )
        .unwrap();
    document.parental = Part::Held(parental);
    let serialized = to_json(&document);
    let restored = from_json(&serialized).unwrap();
    assert!(
        restored
            .parental
            .held()
            .unwrap()
            .policy("listener")
            .policy
            .enabled
    );
    let mut legacy = serialized.clone();
    legacy.set("format_version", 3_u32.into());
    assert!(matches!(from_json(&legacy).unwrap().parental, Part::Empty));
    let mut corrupt = serialized;
    corrupt.set("parental", Json::obj());
    let restored = from_json(&corrupt).unwrap();
    assert!(matches!(restored.parental, Part::Unreadable(_)));
    assert!(restored.user.held().is_some());
}

#[test]
fn credential_only_restore_can_repair_a_corrupt_account_store_without_parental_data() {
    let directory = temporary_directory("repair_credentials");
    let accounts = Accounts::bootstrap("operator", "a long test passphrase", 10).unwrap();
    let path = crate::accounts::accounts_path(&directory);
    crate::accounts::save(&accounts, &path).unwrap();
    std::fs::write(&path, b"unreadable credential document").unwrap();
    let mut backup = whole();
    backup.accounts = Part::Held(accounts);
    restore_to(&backup, &directory).unwrap();
    assert!(
        crate::accounts::load(&path)
            .unwrap()
            .unwrap()
            .authenticate("operator", "a long test passphrase")
            .is_some()
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn credential_only_restore_can_repair_accounts_with_an_empty_parental_store() {
    let directory =
        crate::store_lock::test_support::Directory::new("repair-credentials-empty-policy");
    let accounts = Accounts::bootstrap("operator", "a long test passphrase", 10).unwrap();
    let path = crate::accounts::accounts_path(directory.path());
    crate::accounts::save(&accounts, &path).unwrap();
    std::fs::write(&path, b"unreadable credential document").unwrap();
    let parental = crate::parental::path(directory.path());
    crate::parental::ParentalStore::default()
        .save(&parental)
        .unwrap();
    let previous_parental = std::fs::read(&parental).unwrap();

    let mut document = Json::obj();
    document.set("format_version", BACKUP_FORMAT_VERSION.into());
    document.set("accounts", crate::accounts::to_json(&accounts));
    let prior = from_json(&document).unwrap();

    assert_eq!(restore_to(&prior, directory.path()).unwrap(), 1);
    assert_eq!(std::fs::read(&parental).unwrap(), previous_parental);
    assert!(
        crate::accounts::load(&path)
            .unwrap()
            .unwrap()
            .authenticate("operator", "a long test passphrase")
            .is_some()
    );
}

#[test]
fn promotion_backups_capture_effective_rules_and_refuse_incompatible_policy_only_restores() {
    use crate::parental::{ParentalStore, Policy};
    let directory = temporary_directory("promoted_policy");
    let mut accounts = Accounts::bootstrap("operator", "a long test passphrase", 10).unwrap();
    accounts
        .create(
            "listener",
            "another long test passphrase",
            crate::accounts::Role::User,
            11,
        )
        .unwrap();
    let owner = accounts.find("listener").unwrap().id.clone();
    let mut policies = ParentalStore::default();
    let restricted = policies
        .set_policy_by(
            &owner,
            Some("local"),
            Policy {
                enabled: true,
                radio_allowed: false,
                ..Policy::default()
            },
            0,
        )
        .unwrap();
    policies.save(&crate::parental::path(&directory)).unwrap();
    let previous_accounts = accounts.clone();
    let previous_policies = policies.clone();
    accounts
        .promote_unrestricted("listener", restricted.revision, 12)
        .unwrap();
    crate::accounts::save(&accounts, &crate::accounts::accounts_path(&directory)).unwrap();
    let original_policy = std::fs::read(crate::parental::path(&directory)).unwrap();
    let captured = capture(&directory);
    let effective = captured.parental.held().unwrap().policy(&owner);
    assert_eq!(effective.policy, Policy::default());
    assert!(effective.locked_by.is_none());
    assert_eq!(effective.revision, restricted.revision + 1);
    assert_eq!(
        std::fs::read(crate::parental::path(&directory)).unwrap(),
        original_policy
    );

    let original_accounts = std::fs::read(crate::accounts::accounts_path(&directory)).unwrap();
    let mut old_rules = whole();
    old_rules.parental = Part::Held(policies.clone());
    assert!(restore_to(&old_rules, &directory).is_err());
    assert!(
        !crate::store::catalog_path(&directory).exists(),
        "refusal must precede every store write"
    );
    assert_eq!(
        std::fs::read(crate::parental::path(&directory)).unwrap(),
        original_policy
    );
    assert_eq!(
        std::fs::read(crate::accounts::accounts_path(&directory)).unwrap(),
        original_accounts
    );

    // Restoring credentials alone must not resurrect rules retained only as raw evidence.
    let mut credentials_only = whole();
    credentials_only.accounts = Part::Held(previous_accounts.clone());
    assert!(restore_to(&credentials_only, &directory).is_err());
    assert!(!crate::store::catalog_path(&directory).exists());
    assert_eq!(
        std::fs::read(crate::accounts::accounts_path(&directory)).unwrap(),
        original_accounts
    );

    // A normalized snapshot restores normally, with or without its credentials.
    let normalized = from_json(&to_json(&captured)).unwrap();
    restore_to(&normalized, &directory).unwrap();
    let mut policy_only = normalized;
    policy_only.accounts = Part::Empty;
    restore_to(&policy_only, &directory).unwrap();
    assert_eq!(
        ParentalStore::load(&crate::parental::path(&directory))
            .unwrap()
            .policy(&owner)
            .policy,
        Policy::default()
    );

    // Newer rules deliberately configured after promotion are still independently restorable.
    policies
        .apply_account_reset(&owner, restricted.revision + 1)
        .unwrap();
    policies
        .set_policy(&owner, restricted.policy, restricted.revision + 1)
        .unwrap();
    old_rules.parental = Part::Held(policies);
    restore_to(&old_rules, &directory).unwrap();
    assert!(
        ParentalStore::load(&crate::parental::path(&directory))
            .unwrap()
            .policy(&owner)
            .policy
            .enabled
    );

    // Explicitly restoring matching older credentials and rules remains supported.
    old_rules.accounts = Part::Held(previous_accounts);
    old_rules.parental = Part::Held(previous_policies);
    restore_to(&old_rules, &directory).unwrap();
    assert!(
        capture(&directory)
            .parental
            .held()
            .unwrap()
            .policy(&owner)
            .policy
            .enabled
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn restore_refuses_active_integrity_work_before_replacing_any_store() {
    let directory = temporary_directory("active_integrity");
    let work =
        crate::store_lock::StoreLock::try_acquire(&directory.join(".integrity-work")).unwrap();
    assert!(restore_to(&whole(), &directory).is_err());
    assert!(!crate::store::catalog_path(&directory).exists());
    drop(work);
    assert!(restore_to(&whole(), &directory).is_ok());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn refused_catalogue_replacement_leaves_the_current_integrity_evidence_intact() {
    use crate::{integrity_store, store};

    let directory = crate::store_lock::test_support::Directory::new("busy_restore");
    let data = directory.path();
    store::sqlite::migrate(data).unwrap();
    let database = store::catalog_path(data);
    let mut current = catalog();
    current.scanned_at = 17;
    store::save_catalog_only(&current, &database).unwrap();
    integrity_store::save(&Default::default(), data).unwrap();
    let integrity = integrity_store::path(data);
    let original_integrity = std::fs::read(&integrity).unwrap();
    let mut archive = whole();
    archive.integrity = Part::Held(
        integrity_store::to_json(&integrity_store::Store {
            legacy_captured: true,
            ..Default::default()
        })
        .unwrap(),
    );

    let reader = rusqlite::Connection::open(&database).unwrap();
    reader
        .execute_batch("PRAGMA journal_mode=WAL; BEGIN;")
        .unwrap();
    let read_scan = || {
        reader
            .query_row("SELECT scanned_at FROM catalog_header", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
    };
    assert_eq!(read_scan(), 17);
    let result = restore_to(&archive, data);
    assert!(
        result.is_err(),
        "an active WAL reader is still holding the catalogue"
    );
    assert_eq!(read_scan(), 17);
    assert_eq!(std::fs::read(&integrity).unwrap(), original_integrity);
    assert!(!crate::conclusions::conclusions_path(data).exists());
    drop(reader);
    assert!(restore_to(&archive, data).is_ok());
    assert!(
        integrity_store::Store::capture(data)
            .unwrap()
            .unwrap()
            .legacy_captured
    );
    assert_eq!(
        store::load_catalog_only(&database)
            .unwrap()
            .unwrap()
            .scanned_at,
        archive.catalog.held().unwrap().scanned_at
    );
}

#[test]
fn sqlite_backup_uses_the_current_database_and_retains_both_owners_personal_data() {
    let source = temporary_directory("sqlite_current_backup");
    restore_to(&whole(), &source).unwrap();
    crate::store::sqlite::migrate(&source).unwrap();
    let database = crate::store::catalog_path(&source);
    let mut current = crate::store::load_catalog_only(&database).unwrap().unwrap();
    current.tracks[0].title = "Updated after migration".into();
    current.scanned_at += 1;
    crate::store::save_catalog_only(&current, &database).unwrap();
    // A retained legacy file must never replace the authoritative migrated catalogue.
    std::fs::write(source.join(crate::store::CATALOG_FILE), b"obsolete JSON").unwrap();
    let mut personal = user();
    for (owner, rating) in [("alice", 5), ("bob", 2)] {
        personal.annotations.push(crate::user::Annotation {
            owner: owner.into(),
            target: crate::user::EntityRef::new(crate::model::EntityKind::Release, "example"),
            loved: rating == 5,
            rating: Some(rating),
            note: Some(format!("Private note for {owner}")),
            ..Default::default()
        });
        personal
            .client_preferences
            .push(crate::user::ClientPreference {
                owner: owner.into(),
                key: "phemios.home.v1".into(),
                value: format!(r#"{{"owner_label":"{owner}"}}"#),
            });
    }
    crate::user::save(&personal, &crate::user::user_path(&source)).unwrap();
    let captured = capture(&source);
    assert_eq!(
        crate::store::to_json(captured.catalog.held().unwrap()),
        crate::store::to_json(&current)
    );
    let file = source.join("complete.aede");
    write(&captured, &file).unwrap();
    let document = read(&file).unwrap();
    for sqlite in [false, true] {
        let target = temporary_directory("sqlite_current_restore");
        if sqlite {
            crate::store::sqlite::migrate(&target).unwrap();
        }
        restore_to(&document, &target).unwrap();
        let restored = to_json(&capture(&target));
        let expected = to_json(&captured);
        for part in [
            "catalog",
            "conclusions",
            "user",
            "sources",
            "accounts",
            "parental",
            "integrity",
            "physical_photos",
        ] {
            assert_eq!(
                restored.get(part),
                expected.get(part),
                "{part}, SQLite={sqlite}"
            );
        }
        assert_eq!(
            crate::store::sqlite::is_catalog(&crate::store::catalog_path(&target)),
            sqlite
        );
        std::fs::remove_dir_all(target).unwrap();
    }
    std::fs::remove_dir_all(source).unwrap();
}

#[test]
fn portable_backups_round_trip_between_json_and_sqlite_without_changing_storage_choice() {
    for source_sqlite in [false, true] {
        for target_sqlite in [false, true] {
            let source = temporary_directory("portable_source");
            let target = temporary_directory("portable_target");
            if source_sqlite {
                crate::store::sqlite::migrate(&source).unwrap();
            }
            restore_to(&whole(), &source).unwrap();
            let captured = capture(&source);
            let portable = from_json(&to_json(&captured)).unwrap();
            if target_sqlite {
                crate::store::sqlite::migrate(&target).unwrap();
            }
            restore_to(&portable, &target).unwrap();
            let restored = capture(&target);
            assert_eq!(
                crate::store::to_json(restored.catalog.held().unwrap()),
                crate::store::to_json(captured.catalog.held().unwrap())
            );
            assert_eq!(
                crate::user::to_json(restored.user.held().unwrap()),
                crate::user::to_json(captured.user.held().unwrap())
            );
            assert_eq!(
                crate::sources::to_json(restored.sources.held().unwrap()),
                crate::sources::to_json(captured.sources.held().unwrap())
            );
            assert_eq!(
                crate::store::sqlite::is_catalog(&crate::store::catalog_path(&source)),
                source_sqlite
            );
            assert_eq!(
                crate::store::sqlite::is_catalog(&crate::store::catalog_path(&target)),
                target_sqlite
            );
            std::fs::remove_dir_all(source).unwrap();
            std::fs::remove_dir_all(target).unwrap();
        }
    }
}

#[test]
fn restore_skips_integrity_evidence_that_would_exceed_the_store_budget() {
    use crate::{integrity_store, store};

    let mut digest = Json::obj();
    digest.set("md5", "a".repeat(32).into());
    digest.set("sha256", "b".repeat(64).into());
    digest.set("crc32", "c".repeat(8).into());
    // Escaping these valid coordinates alone takes 64 MiB in the stored JSON.
    let coordinate = "\\".repeat(16_384);
    let tracks = Json::Obj(
        (0..2048)
            .map(|index| (format!("{index:04}{coordinate}"), digest.clone()))
            .collect(),
    );
    let mut references = Json::obj();
    references.set("release:long-paths", tracks);
    let mut integrity = integrity_store::to_json(&Default::default()).unwrap();
    integrity.set("rip_references", references);
    let mut envelope = Json::obj();
    envelope.set("format_version", BACKUP_FORMAT_VERSION.into());
    envelope.set("catalog", store::to_json(&catalog()));
    envelope.set("integrity", integrity);

    let target = crate::store_lock::test_support::Directory::new("restore_integrity_budget");
    integrity_store::save(&Default::default(), target.path()).unwrap();
    let current_integrity = integrity_store::path(target.path());
    let original = std::fs::read(&current_integrity).unwrap();

    let restored = from_json(&envelope).unwrap();
    assert!(matches!(&restored.integrity, Part::Unreadable(reason) if reason.contains("64 MiB")));
    assert_eq!(restore_to(&restored, target.path()).unwrap(), 1);
    assert_eq!(std::fs::read(&current_integrity).unwrap(), original);
    assert_eq!(
        store::load_catalog_only(&store::catalog_path(target.path()))
            .unwrap()
            .unwrap()
            .roots,
        ["/music"]
    );
}

#[test]
fn m0_audit_legacy_personal_budget_checks_normalized_output_before_restoring_other_parts() {
    use crate::{json::Json, model::EntityKind, user::EntityRef};

    fn legacy_note(length: usize) -> Json {
        let mut row = Json::obj();
        row.set("target", "track:/music/legacy.flac".into());
        row.set("note", "x".repeat(length).into());
        let mut document = Json::obj();
        document.set("format_version", 1u32.into());
        document.set("annotations", Json::Arr(vec![row]));
        document
    }

    // A native legacy document can fit its incoming limit exactly while
    // missing ownership, timestamps and tables add bytes on normalization.
    let overhead = legacy_note(0).to_string_pretty().len();
    let length = crate::user::USER_MAX_BYTES - overhead;
    let legacy = legacy_note(length);
    assert!(
        legacy
            .check_pretty_size(crate::user::USER_MAX_BYTES)
            .is_ok()
    );
    assert!(
        legacy
            .check_pretty_size(crate::user::USER_MAX_BYTES - 1)
            .is_err()
    );
    let scratch = temporary_directory("legacy_personal_budget");
    let personal_path = crate::user::user_path(&scratch);
    crate::user::save(&user(), &personal_path).unwrap();
    let old_personal = std::fs::read(&personal_path).unwrap();
    {
        let mut normalized = UserData::default();
        normalized
            .entry(
                crate::user::LOCAL_USER,
                &EntityRef::new(EntityKind::Track, "/music/legacy.flac"),
                0,
            )
            .note = Some("x".repeat(length));
        assert!(
            crate::user::to_json(&normalized)
                .check_pretty_size(crate::user::USER_MAX_BYTES)
                .is_err()
        );
        assert!(matches!(
            crate::user::save(&normalized, &personal_path),
            Err(StoreError::Invalid("personal store byte limit exceeded"))
        ));
        assert_eq!(std::fs::read(&personal_path).unwrap(), old_personal);
    }
    let mut failures = Vec::new();
    if crate::user::from_json(&legacy).is_ok() {
        failures.push("user::from_json admitted legacy data whose persistent representation exceeds the budget".to_owned());
    }
    // Legacy defaults remain recoverable when both byte representations fit.
    for version in 1..=crate::user::USER_FORMAT_VERSION {
        let mut small = legacy_note(4096);
        small.set("format_version", version.into());
        let restored = crate::user::from_json(&small).unwrap();
        assert_eq!(restored.annotations.len(), 1);
        assert_eq!(restored.annotations[0].owner, crate::user::LOCAL_USER);
        assert_eq!(
            restored.annotations[0].note.as_deref(),
            Some("x".repeat(4096).as_str())
        );
        crate::user::save(&restored, &personal_path).unwrap();
        let read_back = crate::user::load(&personal_path).unwrap().unwrap();
        assert_eq!(
            crate::user::to_json(&read_back),
            crate::user::to_json(&restored)
        );
    }
    std::fs::remove_dir_all(&scratch).unwrap();

    let expected = catalog();
    let expected_json = crate::store::to_json(&expected);
    let mut envelope = Json::obj();
    envelope.set("format_version", BACKUP_FORMAT_VERSION.into());
    envelope.set("catalog", expected_json.clone());
    envelope.set("user", legacy);
    for sqlite in [false, true] {
        let target = temporary_directory("restore_legacy_personal_budget");
        let path = target.join(if sqlite {
            crate::store::sqlite::FILE
        } else {
            crate::store::CATALOG_FILE
        });
        let previous = Catalog {
            roots: vec!["/retained-before-restore".into()],
            ..Default::default()
        };
        crate::store::save_catalog_only(&previous, &path).unwrap();
        crate::user::save(&user(), &crate::user::user_path(&target)).unwrap();
        crate::conclusions::save(
            &Conclusions::default(),
            &crate::conclusions::conclusions_path(&target),
        )
        .unwrap();
        crate::sources::save(&sources(), &crate::sources::sources_path(&target)).unwrap();
        let retained_paths = [
            crate::user::user_path(&target),
            crate::conclusions::conclusions_path(&target),
            crate::sources::sources_path(&target),
        ];
        let retained = retained_paths
            .each_ref()
            .map(|path| std::fs::read(path).unwrap());
        let before_catalog = std::fs::read(&path).unwrap();
        let restored = from_json(&envelope).unwrap();
        assert!(
            restored.catalog.held().is_some(),
            "a refused personal part must not hide the readable graph"
        );
        if !matches!(&restored.user, Part::Unreadable(why) if why.contains("byte limit")) {
            failures.push(format!(
                "sqlite={sqlite}: backup admitted an unpersistable user part"
            ));
        }
        let result = restore_to(&restored, &target);
        match result {
            Ok(count) => assert_eq!(count, 1, "only the readable catalogue is restored"),
            Err(error) => {
                failures.push(format!(
                    "sqlite={sqlite}: known-invalid personal data failed the restore: {error}"
                ));
                if std::fs::read(&path).unwrap() != before_catalog {
                    failures.push(format!("sqlite={sqlite}: catalogue was already published before the deterministic user refusal"));
                }
            }
        }
        assert_eq!(
            crate::store::to_json(&crate::store::load_catalog_only(&path).unwrap().unwrap()),
            expected_json
        );
        for (path, before) in retained_paths.iter().zip(&retained) {
            assert_eq!(
                std::fs::read(path).unwrap(),
                *before,
                "a refused or absent part must remain unchanged"
            );
        }
        std::fs::remove_dir_all(target).unwrap();
    }
    assert!(
        failures.is_empty(),
        "legacy byte admission must agree with persistence and preserve independent archive recovery: {failures:#?}"
    );
}
