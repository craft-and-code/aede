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
