use super::*;
use md5::{Digest, Md5};
fn id(n: u8) -> String {
    format!("{n:064x}")
}
fn item() -> Item {
    Item {
        artist: "Example Artist".into(),
        title: "Example Album".into(),
        format: "vinyl".into(),
        status: "owned".into(),
        ..Item::default()
    }
}
#[test]
fn copies_remain_independent_and_stale_edits_cannot_mutate_them() {
    let mut data = UserData::default();
    put(&mut data, "alice", &id(1), 0, item(), 1).unwrap();
    put(&mut data, "alice", &id(2), 0, item(), 1).unwrap();
    let mut changed = item();
    changed.condition.media = "VG+".into();
    changed.notes = "Personal copy".into();
    put(&mut data, "alice", &id(1), 1, changed.clone(), 2).unwrap();
    assert!(put(&mut data, "alice", &id(1), 1, item(), 3).is_err());
    assert_eq!(find(&data, "alice", &id(1)).unwrap().item, changed);
    assert_eq!(find(&data, "alice", &id(2)).unwrap().item, item());
    assert!(find(&data, "bob", &id(1)).is_none());
}
#[test]
fn cycles_cross_owner_parents_and_unsafe_fields_are_refused_atomically() {
    let mut data = UserData::default();
    put(&mut data, "alice", &id(1), 0, item(), 1).unwrap();
    let mut child = item();
    child.parent = Some(id(1));
    put(&mut data, "alice", &id(2), 0, child, 1).unwrap();
    let mut cycle = item();
    cycle.parent = Some(id(2));
    assert!(put(&mut data, "alice", &id(1), 1, cycle, 2).is_err());
    let mut foreign = item();
    foreign.parent = Some(id(1));
    assert!(put(&mut data, "bob", &id(3), 0, foreign, 2).is_err());
    assert!(remove(&mut data, "alice", &id(1), 1).is_err());
    let mut bad = item();
    bad.wear.edges = 101;
    assert!(put(&mut data, "alice", &id(4), 0, bad, 2).is_err());
    assert_eq!(data.physical_items.len(), 2);
}
#[test]
fn loans_have_durable_history_and_block_overlapping_box_lending() {
    let mut data = UserData::default();
    put(&mut data, "alice", &id(1), 0, item(), 1).unwrap();
    let mut child = item();
    child.parent = Some(id(1));
    put(&mut data, "alice", &id(2), 0, child, 1).unwrap();
    let loan = Loan {
        group: String::new(),
        borrower: "Morgan".into(),
        contact: String::new(),
        started: "2026-11-26".into(),
        due: "2026-12-10".into(),
        returned: None,
        notes: String::new(),
    };
    lend(&mut data, "alice", &id(2), 1, loan.clone(), 2).unwrap();
    assert!(lend(&mut data, "alice", &id(1), 1, loan, 2).is_err());
    assert!(remove(&mut data, "alice", &id(2), 2).is_err());
    give_back(&mut data, "alice", &id(2), 2, "2026-12-01".into(), 3).unwrap();
    assert_eq!(
        find(&data, "alice", &id(2)).unwrap().loans[0]
            .returned
            .as_deref(),
        Some("2026-12-01")
    );
}
#[test]
fn version_four_preserves_physical_data_and_reads_old_personal_stores() {
    let mut data = UserData::default();
    put(&mut data, "alice", &id(1), 0, item(), 1).unwrap();
    let json = crate::user::to_json(&data);
    assert_eq!(
        json.field_u32("format_version"),
        Some(crate::user::USER_FORMAT_VERSION)
    );
    let restored = crate::user::from_json(&json).unwrap();
    assert_eq!(restored.physical_items, data.physical_items);
    let mut version_four = json.clone();
    version_four.set("format_version", 4_u32.into());
    assert_eq!(
        crate::user::from_json(&version_four)
            .unwrap()
            .physical_items,
        data.physical_items
    );
    for version in 1u32..=3 {
        let mut old = Json::obj();
        old.set("format_version", version.into());
        assert!(
            crate::user::from_json(&old)
                .unwrap()
                .physical_items
                .is_empty()
        );
    }
    let mut bad = json.clone();
    bad.set("physical_items", Json::Str("damaged".into()));
    assert!(crate::user::from_json(&bad).is_err());
}
#[test]
fn gtin_checks_preserve_leading_zeroes_and_reject_malformed_scans() {
    assert!(barcode("036000291452"));
    assert!(barcode("4006381333931"));
    for value in ["036000291453", "123", "400638133393x", " 4006381333931"] {
        assert!(!barcode(value), "{value}");
    }
}
#[test]
fn merging_keeps_local_copy_history_on_conflict() {
    let mut data = UserData::default();
    put(&mut data, "alice", &id(1), 0, item(), 1).unwrap();
    let mut incoming = data.physical_items.clone();
    incoming[0].item.notes = "Different copy history".into();
    merge(&mut data.physical_items, incoming);
    assert!(data.physical_items[0].item.notes.is_empty());
}

#[test]
fn a_box_can_be_returned_one_component_at_a_time_without_rewriting_other_loans() {
    let mut data = UserData::default();
    put(&mut data, "alice", &id(1), 0, item(), 1).unwrap();
    for n in 2..=3 {
        let mut child = item();
        child.parent = Some(id(1));
        put(&mut data, "alice", &id(n), 0, child, 1).unwrap();
    }
    let loan = Loan {
        group: String::new(),
        borrower: "Morgan".into(),
        contact: String::new(),
        started: "2026-11-26".into(),
        due: String::new(),
        returned: None,
        notes: String::new(),
    };
    lend(&mut data, "alice", &id(1), 1, loan, 2).unwrap();
    assert!(
        data.physical_items
            .iter()
            .all(|r| r.loans[0].returned.is_none())
    );
    give_back(&mut data, "alice", &id(2), 2, "2026-11-27".into(), 3).unwrap();
    assert!(
        find(&data, "alice", &id(2)).unwrap().loans[0]
            .returned
            .is_some()
    );
    assert!(
        find(&data, "alice", &id(1)).unwrap().loans[0]
            .returned
            .is_none()
    );
    assert!(
        find(&data, "alice", &id(3)).unwrap().loans[0]
            .returned
            .is_none()
    );
    let mut moved = item();
    moved.parent = None;
    assert!(put(&mut data, "alice", &id(2), 3, moved, 4).is_err());
    give_back(&mut data, "alice", &id(3), 2, "2026-11-28".into(), 4).unwrap();
    assert!(
        data.physical_items
            .iter()
            .all(|r| r.loans[0].returned.is_some())
    );
}

#[test]
fn managed_photographs_survive_a_self_contained_full_backup_and_restore() {
    let folder = std::env::temp_dir().join(format!(
        "aede-physical-photo-{}",
        aede_accounts::random_token().unwrap()
    ));
    std::fs::create_dir_all(&folder).unwrap();
    let restored = folder.join("restored");
    std::fs::create_dir(&restored).unwrap();
    let photo = Photo {
        id: id(9),
        kind: "cover".into(),
        caption: "The actual copy".into(),
        extension: "png".into(),
        source: None,
        credit: String::new(),
    };
    let bytes = include_bytes!("../tests/fixtures/images/rgba.png");
    let mut data = UserData::default();
    let mut row = put(&mut data, "alice", &id(1), 0, item(), 1).unwrap();
    row.photos.push(photo.clone());
    replace(&mut data, row).unwrap();
    assets::save(&folder, "alice", &id(1), &photo, bytes).unwrap();
    assert!(assets::save(&folder, "alice", &id(1), &photo, b"not an image").is_err());
    crate::user::save(&data, &crate::user::user_path(&folder)).unwrap();
    let backup = crate::backup::capture(&folder);
    assert_eq!(backup.physical_photos.held().unwrap().len(), 1);
    let path = folder.join("complete.json");
    crate::backup::write(&backup, &path).unwrap();
    let decoded = crate::backup::read(&path).unwrap();
    crate::backup::restore_to(&decoded, &restored).unwrap();
    let reloaded = crate::user::load(&crate::user::user_path(&restored))
        .unwrap()
        .unwrap();
    assert_eq!(reloaded.physical_items, data.physical_items);
    assert_eq!(
        assets::read(&restored, "alice", &id(1), &photo).unwrap(),
        bytes
    );
    assert!(assets::read(&restored, "bob", &id(1), &photo).is_err());
    // A different valid original with the same identity must fail before user metadata changes.
    let mut conflict = crate::backup::capture(&restored);
    if let crate::backup::Part::Held(rows) = &mut conflict.physical_photos {
        rows[0].hex = assets::encode(include_bytes!("../tests/fixtures/images/interlaced.png"));
    }
    let before = std::fs::read(crate::user::user_path(&restored)).unwrap();
    assert!(crate::backup::preflight(&conflict, &restored).is_err());
    assert_eq!(
        std::fs::read(crate::user::user_path(&restored)).unwrap(),
        before
    );

    let original = folder
        .join(assets::DIRECTORY)
        .join(format!("{:x}", Md5::digest(b"alice")))
        .join(id(1))
        .join(format!("{}.png", photo.id));
    let previous_backup = std::fs::read(&path).unwrap();
    std::fs::write(original, b"corrupted photo").unwrap();
    let invalid_backup = crate::backup::capture(&folder);
    assert!(matches!(
        &invalid_backup.physical_photos,
        crate::backup::Part::Unreadable(reason) if reason.contains("invalid physical photo original")
    ));
    assert!(crate::backup::write(&invalid_backup, &path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), previous_backup);
    assert!(matches!(
        crate::account_backup::capture(&folder, "alice"),
        Err(StoreError::Invalid("invalid physical photo original"))
    ));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn acquired_covers_keep_exact_edition_or_album_fallback_provenance() {
    let mbid = "11111111-1111-4111-8111-111111111111";
    let mut data = UserData::default();
    let row = put(&mut data, "alice", &id(1), 0, item(), 1).unwrap();
    for kind in ["release", "release-group"] {
        let mut updated = row.clone();
        updated.photos.push(Photo {
            id: id(2),
            kind: "cover".into(),
            caption: "Cover Art Archive".into(),
            extension: "jpg".into(),
            source: Some(format!("https://coverartarchive.org/{kind}/{mbid}")),
            credit: "Original rights holders".into(),
        });
        replace(&mut data, updated.clone()).unwrap();
        assert_eq!(find(&data, "alice", &id(1)).unwrap().photos, updated.photos);
    }
    for source in [
        format!("https://example.org/release/{mbid}"),
        format!("https://coverartarchive.org/release-group/{mbid}/extra"),
    ] {
        let mut updated = row.clone();
        updated.photos.push(Photo {
            id: id(2),
            kind: "cover".into(),
            caption: "Cover Art Archive".into(),
            extension: "jpg".into(),
            source: Some(source),
            credit: "Original rights holders".into(),
        });
        assert!(replace(&mut data, updated).is_err());
    }
}

#[test]
fn the_music_relationship_api_accepts_an_empty_inventory_without_type_hints() {
    assert!(!related(&[], "owner", &id(1), &id(2)));
}

#[test]
fn invalid_music_observations_keep_the_personal_api_error_order() {
    let mut invalid = item();
    invalid.tags.push(String::new());
    invalid.condition.media = "invalid".into();
    invalid.asking = Some(Money {
        minor: 45,
        currency: "xx".into(),
    });
    invalid.discogs = Some(0);
    let mut data = UserData::default();
    let mut check = |item: &Item, message: &str| {
        let err = put(&mut data, "owner", &id(1), 0, item.clone(), 1).unwrap_err();
        assert!(
            matches!(err, StoreError::Invalid(reason) if reason==message),
            "{err}"
        );
    };
    check(&invalid, "physical copy fields exceed their limits");
    invalid.tags.clear();
    check(&invalid, "invalid physical condition or wear");
    invalid.condition.media.clear();
    check(&invalid, "invalid physical acquisition or amount");
    invalid.asking = None;
    check(&invalid, "invalid physical edition link");
    assert!(data.physical_items.is_empty());
}
