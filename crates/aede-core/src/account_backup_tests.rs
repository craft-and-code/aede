use super::*;
use crate::{
    model::EntityKind,
    store_lock::test_support::Directory,
    user::{self, EntityRef},
};

fn seed(data: &Path) -> UserData {
    let mut personal = UserData::default();
    for (owner, digit) in [("alice", '1'), ("bob", '2')] {
        let annotation = personal.entry(owner, &EntityRef::new(EntityKind::Release, "album"), 1);
        annotation.loved = true;
        annotation.note = Some(format!("Private {owner}"));
        crate::physical::put(
            &mut personal,
            owner,
            &digit.to_string().repeat(64),
            0,
            crate::physical::Item {
                title: format!("Copy {owner}"),
                format: "cd".into(),
                status: "owned".into(),
                ..Default::default()
            },
            1,
        )
        .unwrap();
    }
    user::save(&personal, &user::user_path(data)).unwrap();
    personal
}

#[test]
fn m2_transitions_audit_personal_transfer_preserves_reattachment_history_and_undo_for_the_new_owner()
 {
    use crate::model::{AudioFile, Catalog, Track};

    let source = Directory::new("account_relink_source");
    let target = Directory::new("account_relink_target");
    let catalog = Catalog {
        files: vec![AudioFile {
            id: 0,
            path: "/music/current.flac".into(),
            ..Default::default()
        }],
        tracks: vec![Track {
            id: 0,
            file_id: 0,
            ..Default::default()
        }],
        ..Default::default()
    };
    let from = EntityRef::new(EntityKind::Track, "/old/moved.flac");
    let to = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let mut personal = seed(source.path());
    personal.entry("alice", &from, 2).note = Some("Keep this reversible decision".into());
    let id = personal.relink("alice", &from, &to, &catalog, 3).unwrap();
    personal.entry("bob", &from, 2).note = Some("Another owner's reversible decision".into());
    personal.relink("bob", &from, &to, &catalog, 4).unwrap();
    user::save(&personal, &user::user_path(source.path())).unwrap();
    let source_before = std::fs::read(user::user_path(source.path())).unwrap();
    let retained = user::load(&user::user_path(source.path()))
        .unwrap()
        .unwrap();
    assert!(retained.preview_undo_relink("alice", id).is_ok());
    let archive = capture(source.path(), "alice").unwrap();
    assert_eq!(archive.personal().relinks.len(), 1);
    let document = to_json(&archive);
    let parsed = from_json(&document).unwrap();
    assert_eq!(
        parsed.personal().relinks.len(),
        1,
        "portable parsing lost the decision"
    );
    let mut invalid = capture(source.path(), "alice").unwrap();
    invalid.personal.relinks[0].from = EntityRef::new(EntityKind::Track, "/unknown.flac");
    assert!(
        from_json(&to_json(&invalid)).is_err(),
        "an unreadable undo snapshot must refuse the archive"
    );
    let mut invalid = capture(source.path(), "alice").unwrap();
    invalid.personal.relinks[0]
        .before
        .save_collection("foreign", "Unrelated", "played:>=0", 1)
        .unwrap();
    assert!(
        from_json(&to_json(&invalid)).is_err(),
        "foreign records inside an undo snapshot must refuse the archive"
    );
    let mut invalid = capture(source.path(), "alice").unwrap();
    invalid.personal.relinks[0]
        .before
        .same_artist
        .push(user::SameArtist {
            owner: OWNER.into(),
            spelling: "old spelling".into(),
            filed_as: "current spelling".into(),
            created_at: 1,
        });
    assert!(
        from_json(&to_json(&invalid)).is_err(),
        "installation state inside an undo snapshot must refuse the archive"
    );

    let mut current = for_owner(&retained, "bob");
    current.entry("recipient", &from, 4).note = Some("Old recipient snapshot".into());
    let bob = user::to_json(&for_owner(&current, "bob"));
    let (prepared, photos) = prepare(&current, parsed, "recipient", target.path()).unwrap();
    assets::restore(target.path(), &photos).unwrap();
    user::save(&prepared, &user::user_path(target.path())).unwrap();
    let mut restored = user::load(&user::user_path(target.path()))
        .unwrap()
        .unwrap();
    assert_eq!(user::to_json(&for_owner(&restored, "bob")), bob);
    assert!(restored.annotations.iter().all(|row| row.owner != "alice"));
    assert_eq!(
        restored
            .relinks
            .iter()
            .filter(|row| row.owner == "recipient")
            .count(),
        1,
        "destination rebinding lost the decision"
    );
    assert!(restored.find("recipient", &from).is_none());
    assert_eq!(
        restored.find("recipient", &to).unwrap().note.as_deref(),
        Some("Keep this reversible decision")
    );
    let preview = restored.preview_undo_relink("recipient", id).unwrap();
    assert_eq!(preview.annotations, 1);
    restored.undo_relink("recipient", id, 5).unwrap();
    user::save(&restored, &user::user_path(target.path())).unwrap();
    let restored = user::load(&user::user_path(target.path()))
        .unwrap()
        .unwrap();
    assert_eq!(
        restored.find("recipient", &from).unwrap().note.as_deref(),
        Some("Keep this reversible decision")
    );
    assert!(restored.find("recipient", &to).is_none());
    assert_eq!(user::to_json(&for_owner(&restored, "bob")), bob);
    assert_eq!(
        restored
            .relinks
            .iter()
            .find(|row| row.owner == "recipient")
            .unwrap()
            .undone_at,
        Some(5)
    );
    assert_eq!(
        std::fs::read(user::user_path(source.path())).unwrap(),
        source_before
    );
}

#[test]
fn replacing_an_account_keeps_both_relinks_when_their_local_ids_collide() {
    use crate::model::{AudioFile, Catalog, Track};

    let target = Directory::new("account-relink-collision");
    let catalog = Catalog {
        files: vec![AudioFile {
            id: 0,
            path: "/music/current.flac".into(),
            ..Default::default()
        }],
        tracks: vec![Track {
            id: 0,
            file_id: 0,
            ..Default::default()
        }],
        ..Default::default()
    };
    let from = EntityRef::new(EntityKind::Track, "/old/moved.flac");
    let to = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let make = |owner: &str| {
        let mut data = UserData::default();
        data.entry(owner, &from, 1).note = Some(owner.into());
        data.relink(owner, &from, &to, &catalog, 2).unwrap();
        data
    };
    let current = make("bob");
    let original = current.relinks[0].id;
    let archive = Archive {
        personal: make(OWNER),
        photos: Vec::new(),
        made_at: 3,
    };
    assert_eq!(archive.personal.relinks[0].id, original);

    let (mut restored, _) = prepare(&current, archive, "alice", target.path()).unwrap();
    assert_eq!(restored.relinks.len(), 2);
    assert_eq!(restored.relinks[0].id, original);
    let imported = restored.relinks[1].id;
    assert_ne!(imported, original);
    let restored_document = user::to_json(&restored);
    let rows = restored_document.get("relinks").unwrap().as_arr().unwrap();
    assert_eq!(rows[1].field_u64("origin_id"), Some(original));
    restored.undo_relink("alice", imported, 4).unwrap();
    assert!(restored.find("alice", &from).is_some());
    assert_eq!(
        user::to_json(&for_owner(&restored, "bob")),
        user::to_json(&for_owner(&current, "bob"))
    );
    assert_eq!(restored.track_identities, current.track_identities);
}

#[test]
fn restoring_a_copy_of_an_account_keeps_collection_and_playlist_ids_distinct() {
    use crate::model::{AudioFile, Catalog, Track};

    let target = Directory::new("account-selection-id-collision");
    let catalog = Catalog {
        files: vec![AudioFile {
            id: 0,
            path: "/music/current.flac".into(),
            ..Default::default()
        }],
        tracks: vec![Track {
            id: 0,
            file_id: 0,
            ..Default::default()
        }],
        ..Default::default()
    };
    let from = EntityRef::new(EntityKind::Track, "/old/moved.flac");
    let to = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let mut current = UserData::default();
    let playlist = current
        .create_playlist("bob", "Tracks", vec![from.clone(), from.clone()], 1)
        .unwrap();
    current
        .save_collection("bob", "Jazz", "genre:Jazz", 1)
        .unwrap();
    let collection = current.collections[0].id.clone();
    let mut personal = current.clone();
    personal.relink("bob", &from, &to, &catalog, 2).unwrap();
    select(&mut personal, &|owner| owner == "bob", Some(OWNER));
    let available_id = personal.create_playlist(OWNER, "Other", vec![], 3).unwrap();
    let restore = |held: &UserData| {
        let archive = Archive {
            personal: personal.clone(),
            photos: Vec::new(),
            made_at: 4,
        };
        let archive = from_json(&to_json(&archive)).unwrap();
        prepare(held, archive, "alice", target.path()).unwrap().0
    };

    let first = restore(&current);
    let restored = for_owner(&first, "alice");
    assert_ne!(restored.collections[0].id, collection);
    assert_ne!(restored.playlists[0].id, playlist);
    assert_eq!(restored.collections[0].expression, "genre:Jazz");
    assert_eq!(restored.playlists[0].tracks, [to.clone(), to]);
    assert_eq!(restored.playlists[1].id, available_id);
    assert_eq!(
        user::to_json(&for_owner(&first, "bob")),
        user::to_json(&current)
    );
    let mut second = restore(&first);
    assert_eq!(user::to_json(&second), user::to_json(&first));
    second
        .undo_relink("alice", restored.relinks[0].id, 5)
        .unwrap();
    assert_eq!(
        second
            .playlist("alice", &restored.playlists[0].id)
            .unwrap()
            .tracks,
        [from.clone(), from]
    );
}

#[test]
fn snapshot_and_restore_preserve_other_accounts_and_never_carry_credentials() {
    let folder = Directory::new("private_account_backup");
    let original = seed(folder.path());
    let backup = to_json(&capture(folder.path(), "alice").unwrap());
    let text = backup.to_string_compact();
    assert!(text.contains("Private alice"));
    assert!(!text.contains("Private bob"));
    assert!(!text.contains("Copy bob"));
    for field in [
        "catalog", "accounts", "parental", "sources", "password", "keys",
    ] {
        assert!(backup.get(field).is_none(), "{field}");
    }
    let bob = user::to_json(&for_owner(&original, "bob"));
    let mut changed = original.clone();
    changed
        .annotations
        .iter_mut()
        .find(|row| row.owner == "alice")
        .unwrap()
        .note = Some("New note".into());
    let (restored, _) = prepare(
        &changed,
        from_json(&backup).unwrap(),
        "alice",
        folder.path(),
    )
    .unwrap();
    assert_eq!(user::to_json(&for_owner(&restored, "bob")), bob);
    assert_eq!(
        user::to_json(&for_owner(&restored, "alice")),
        user::to_json(&for_owner(&original, "alice"))
    );
    assert_eq!(restored.annotations.len(), original.annotations.len());
    assert_eq!(restored.physical_items.len(), original.physical_items.len());
}

#[test]
fn foreign_owners_full_backups_and_extra_credential_fields_are_refused() {
    let folder = Directory::new("private_account_refusal");
    seed(folder.path());
    let mut backup = to_json(&capture(folder.path(), "alice").unwrap());
    backup.set("accounts", Json::obj());
    assert!(from_json(&backup).is_err());
    let mut archive = capture(folder.path(), "alice").unwrap();
    archive.personal.annotations[0].owner = "bob".into();
    assert!(from_json(&to_json(&archive)).is_err());
    assert!(
        from_json(&crate::backup::to_json(&crate::backup::capture(
            folder.path()
        )))
        .is_err()
    );
}

#[test]
fn account_replacement_refuses_rows_that_the_legacy_reader_would_drop() {
    let archive = Archive {
        personal: UserData::default(),
        photos: Vec::new(),
        made_at: 4,
    };
    let valid = to_json(&archive);
    assert!(from_json(&valid).is_ok());
    for (field, row) in [
        (
            "set_aside",
            r#"{"owner":"backup","title":"Missing identity"}"#,
        ),
        (
            "relation_annotations",
            r#"{"owner":"backup","source":"artist:one","target":"artist:two","relation":"member","provenance":"local"}"#,
        ),
        (
            "same_artist",
            r#"{"owner":"backup","spelling":"Incomplete filing"}"#,
        ),
    ] {
        let mut malformed = valid.clone();
        let mut personal = malformed.get("personal").unwrap().clone();
        personal.set(field, Json::Arr(vec![crate::json::parse(row).unwrap()]));
        assert!(
            user::from_json(&personal).is_ok(),
            "the legacy document parser accepts {field}"
        );
        malformed.set("personal", personal);
        assert!(from_json(&malformed).is_err(), "discarded {field} row");
    }
}

#[test]
fn physical_originals_are_scoped_and_missing_originals_refuse_the_snapshot() {
    let folder = Directory::new("private_account_photos");
    let mut personal = seed(folder.path());
    let photo = crate::physical::Photo {
        id: "3".repeat(64),
        kind: "cover".into(),
        caption: "My copy".into(),
        extension: "png".into(),
        source: None,
        credit: String::new(),
    };
    personal.physical_items[0].photos.push(photo.clone());
    user::save(&personal, &user::user_path(folder.path())).unwrap();
    assert!(capture(folder.path(), "alice").is_err());
    assert!(capture(folder.path(), "bob").is_ok());
    assets::save(
        folder.path(),
        "alice",
        &"1".repeat(64),
        &photo,
        include_bytes!("../tests/fixtures/images/rgba.png"),
    )
    .unwrap();
    let archive = capture(folder.path(), "alice").unwrap();
    assert_eq!(archive.photos.len(), 1);
    let target = Directory::new("private_account_photo_restore");
    let (restored, photos) = prepare(
        &UserData::default(),
        from_json(&to_json(&archive)).unwrap(),
        "new-owner",
        target.path(),
    )
    .unwrap();
    assert_eq!(restored.physical_items[0].owner, "new-owner");
    assets::restore(target.path(), &photos).unwrap();
    assert_eq!(
        assets::read(target.path(), "new-owner", &"1".repeat(64), &photo).unwrap(),
        include_bytes!("../tests/fixtures/images/rgba.png")
    );
    let mut archive = archive;
    archive.photos.clear();
    assert!(from_json(&to_json(&archive)).is_err());
}

#[test]
fn personal_sqlite_stages_private_account_restore_with_physical_records() {
    let dir = Directory::new("sqlite_account_backup");
    let original = seed(dir.path());
    user::sqlite::migrate(dir.path()).unwrap();
    let document = to_json(&capture(dir.path(), "alice").unwrap());
    assert!(!document.to_string_compact().contains("Copy bob"));
    let mut changed = original.clone();
    changed.annotations[0].note = Some("changed".into());
    changed.annotations[1].note = Some("keep".into());
    user::save(&changed, &user::user_path(dir.path())).unwrap();
    let (prepared, _) =
        prepare(&changed, from_json(&document).unwrap(), "alice", dir.path()).unwrap();
    stage_replacement(dir.path(), &prepared)
        .unwrap()
        .publish()
        .unwrap();
    let saved = user::load(&user::user_path(dir.path())).unwrap().unwrap();
    assert_eq!(
        user::to_json(&for_owner(&saved, "alice")),
        user::to_json(&for_owner(&original, "alice"))
    );
    assert_eq!(
        user::to_json(&for_owner(&saved, "bob")),
        user::to_json(&for_owner(&changed, "bob"))
    );
}
