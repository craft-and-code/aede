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
