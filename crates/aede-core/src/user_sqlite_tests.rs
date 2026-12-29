use super::*;
use crate::{
    model::EntityKind,
    store_lock::test_support::Directory,
    user::{EntityRef, UserData},
};

#[test]
fn personal_sqlite_switch_refuses_duplicate_json_keys_before_creating_a_snapshot() {
    let dir = Directory::new("personal_ambiguous_migration");
    let selector = super::super::user_path(dir.path());
    let ambiguous = format!(
        r#"{{"format_version":{},"annotations":[{{"target":"track:/m/a.flac","note":"Keep me"}}],"\u0061nnotations":[]}}"#,
        super::super::USER_FORMAT_VERSION
    );
    fs::write(&selector, &ambiguous).unwrap();

    for switch in [migrate, revert] {
        let Err(StoreError::Parse(error)) = switch(dir.path()) else {
            panic!("a switch did not refuse ambiguous personal JSON");
        };
        assert!(error.to_string().contains("duplicate object key"));
        assert_eq!(fs::read_to_string(&selector).unwrap(), ambiguous);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[test]
fn restore_preview_preserves_pending_personal_recovery_files() {
    let dir = Directory::new("personal_restore_read_only_preview");
    let selector = super::super::user_path(dir.path());
    super::super::save(&UserData::default(), &selector).unwrap();
    assert!(migrate(dir.path()).unwrap());

    let path = dir.path().join(FILE);
    let journal = dir.path().join(JOURNAL);
    let original = fs::read(&path).unwrap();
    fs::write(&journal, b"retained recovery evidence").unwrap();
    assert_eq!(preflight_restore(dir.path()).unwrap(), path);
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read(&journal).unwrap(), b"retained recovery evidence");

    let mut unrelated = original;
    unrelated[68..72].fill(0);
    fs::write(&path, &unrelated).unwrap();
    assert!(preflight_restore(dir.path()).is_err());
    assert!(stage(&path, to_json(&UserData::default())).is_err());
    assert_eq!(fs::read(&path).unwrap(), unrelated);
    assert_eq!(fs::read(&journal).unwrap(), b"retained recovery evidence");
}

#[test]
fn migration_preserves_owners_duplicates_and_latest_data_after_revert() {
    let dir = Directory::new("personal_switch");
    let path = super::super::user_path(dir.path());
    let mut data = UserData::default();
    let track = EntityRef::new(EntityKind::Track, "/album/1.flac");
    data.entry("alice", &track, 9).loved = true;
    data.entry("bob", &track, 10).rating = Some(4);
    let mut conflict = data.annotations[0].clone();
    conflict.note = Some("never discard".into());
    data.annotations.push(conflict);
    super::super::save(&data, &path).unwrap();
    let original = fs::read(&path).unwrap();
    assert!(migrate(dir.path()).unwrap());
    assert!(!migrate(dir.path()).unwrap());
    assert_eq!(
        fs::read(dir.path().join("personal-before-000.json.bak")).unwrap(),
        original
    );
    assert_eq!(
        to_json(&super::super::load(&path).unwrap().unwrap()),
        to_json(&data)
    );
    assert_eq!(
        annotations(dir.path(), "alice", None)
            .unwrap()
            .unwrap()
            .annotations
            .len(),
        2
    );
    assert_eq!(
        annotations(dir.path(), "bob", None)
            .unwrap()
            .unwrap()
            .annotations
            .len(),
        1
    );
    data.annotations[0].updated_at = u64::MAX;
    data.annotations[0].note = Some("new".into());
    super::super::save(&data, &path).unwrap();
    let exact = annotations(dir.path(), "alice", Some(&track))
        .unwrap()
        .unwrap();
    assert_eq!(exact.annotations, data.annotations[..1]);
    assert!(revert(dir.path()).unwrap());
    assert!(!revert(dir.path()).unwrap());
    assert_eq!(
        to_json(&super::super::load(&path).unwrap().unwrap()),
        to_json(&data)
    );
}

#[test]
fn history_and_portable_backup_round_trip_without_merging_equal_timestamps() {
    use crate::{
        backup,
        user::{Play, Scrobble},
    };
    let dir = Directory::new("personal_backup");
    let path = super::super::user_path(dir.path());
    let mut data = UserData::default();
    let track = EntityRef::new(EntityKind::Track, "/album/waiting.flac");
    data.create_playlist("alice", "Encore", vec![track.clone(), track.clone()], 1)
        .unwrap();
    for owner in ["alice", "bob", "alice"] {
        data.record_play(Play {
            owner: owner.into(),
            track: track.clone(),
            at: 42,
            ms_played: 1000,
            position_ms: Some(999),
            completed: true,
        });
    }
    data.record_scrobble(Scrobble {
        owner: "bob".into(),
        track: track.clone(),
        at_ms: 42_000,
    })
    .unwrap();
    data.counts[0].native_ms = Some((1u64 << 53) - 1);
    data.counts[1].native_ms = None;
    data.counts[1].native_count = None;
    super::super::save(&data, &path).unwrap();
    let canonical = to_json(&super::super::load(&path).unwrap().unwrap());
    migrate(dir.path()).unwrap();
    let archive = backup::to_json(&backup::capture(dir.path()));
    let backup = backup::from_json(&archive).unwrap();
    assert_eq!(to_json(backup.user.held().unwrap()), canonical);
    let restored = Directory::new("personal_restored");
    backup::restore_to(&backup, restored.path()).unwrap();
    let restored_path = super::super::user_path(restored.path());
    assert_eq!(
        to_json(&super::super::load(&restored_path).unwrap().unwrap()),
        canonical
    );
    super::super::save(&UserData::default(), &path).unwrap();
    backup::restore_to(&backup, dir.path()).unwrap();
    assert!(marker(&path).unwrap());
    assert_eq!(
        to_json(&super::super::load(&path).unwrap().unwrap()),
        canonical
    );
}

#[test]
fn an_interrupted_activation_never_silently_switches_back_to_json() {
    let dir = Directory::new("personal_interrupted");
    let path = super::super::user_path(dir.path());
    let db = dir.path().join(FILE);
    let mut data = UserData::default();
    super::super::save(&data, &path).unwrap();
    stage(&db, to_json(&data)).unwrap().publish_new().unwrap();
    assert!(super::super::load(&path).is_err());
    assert!(super::super::save(&data, &path).is_err());
    assert!(migrate(dir.path()).unwrap());
    data.entry("alice", &EntityRef::new(EntityKind::Track, "gone"), 1)
        .loved = true;
    let pending = super::super::stage(&data, &path).unwrap();
    assert!(
        super::super::load(&path)
            .unwrap()
            .unwrap()
            .annotations
            .is_empty()
    );
    pending.publish().unwrap();
    assert_eq!(
        super::super::load(&path)
            .unwrap()
            .unwrap()
            .annotations
            .len(),
        1
    );
    fs::remove_file(db).unwrap();
    assert!(super::super::load(&path).is_err());
    assert!(super::super::save(&data, &path).is_err());
    assert!(marker(&path).unwrap());
}

#[test]
fn failed_later_table_rolls_back_annotation_changes() {
    let dir = Directory::new("personal_transaction");
    let path = super::super::user_path(dir.path());
    let mut data = UserData::default();
    super::super::save(&data, &path).unwrap();
    migrate(dir.path()).unwrap();
    let db = dir.path().join(FILE);
    open(&db,true).unwrap().execute_batch("CREATE TRIGGER fail_later BEFORE INSERT ON playlists BEGIN SELECT RAISE(ABORT,'interrupted'); END;").unwrap();
    let track = EntityRef::new(EntityKind::Track, "/track");
    data.entry("alice", &track, 1).loved = true;
    data.create_playlist("alice", "test", vec![track], 1)
        .unwrap();
    assert!(super::super::save(&data, &path).is_err());
    assert_eq!(
        super::super::load(&path)
            .unwrap()
            .unwrap()
            .annotations
            .len(),
        0
    );
}

#[test]
fn restore_replaces_a_damaged_personal_table_from_the_portable_archive() {
    use crate::backup;
    let dir = Directory::new("restore_damaged_personal");
    let path = super::super::user_path(dir.path());
    let mut data = UserData::default();
    data.entry("alice", &EntityRef::new(EntityKind::Track, "/track"), 9)
        .loved = true;
    super::super::save(&data, &path).unwrap();
    let archive = backup::capture(dir.path());
    migrate(dir.path()).unwrap();
    open(&dir.path().join(FILE), true)
        .unwrap()
        .execute("DROP TABLE annotations", [])
        .unwrap();
    assert!(super::super::load(&path).is_err());
    backup::restore_to(&archive, dir.path()).unwrap();
    assert_eq!(
        to_json(&super::super::load(&path).unwrap().unwrap()),
        to_json(&data)
    );
}

#[test]
fn migration_leaves_occupied_backup_names_alone_in_both_directions() {
    let dir = Directory::new("occupied_personal_backup");
    let path = super::super::user_path(dir.path());
    let json_backup = dir.path().join("personal-before-000.json.bak");
    let sqlite_backup = dir.path().join("personal-before-000.sqlite3.bak");
    fs::create_dir(&json_backup).unwrap();
    fs::create_dir(&sqlite_backup).unwrap();
    super::super::save(&UserData::default(), &path).unwrap();
    let before = fs::read(&path).unwrap();

    assert!(migrate(dir.path()).unwrap());
    assert_eq!(
        fs::read(dir.path().join("personal-before-001.json.bak")).unwrap(),
        before
    );
    assert!(json_backup.is_dir());

    assert!(revert(dir.path()).unwrap());
    assert!(dir.path().join("personal-before-001.sqlite3.bak").is_file());
    assert!(sqlite_backup.is_dir());
}
