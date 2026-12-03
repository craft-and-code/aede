use super::*;
use crate::{account_backup, model::EntityKind, store_lock::test_support::Directory, user};

fn state(owner: &str) -> ClientQueue {
    let first = EntityRef::new(EntityKind::Track, "/music/first.flac");
    let second = EntityRef::new(EntityKind::Track, "/offline/second.flac");
    ClientQueue {
        owner: owner.into(),
        tracks: vec![first.clone(), second.clone(), first],
        current: Some(second),
        position_ms: 1234,
        changed_by: "Example & Client".into(),
        updated_at: 1_700_000_000,
    }
}

#[test]
fn client_queues_roundtrip_repeated_and_missing_references_without_listening_evidence() {
    let mut data = UserData::default();
    data.set_client_queue(state("alice")).unwrap();
    data.set_client_queue(state("bob")).unwrap();
    let document = user::to_json(&data);
    let loaded = user::from_json(&document).unwrap();
    assert_eq!(loaded.client_queues, data.client_queues);
    assert!(loaded.playlists.is_empty() && loaded.playback_states.is_empty());
    assert!(loaded.plays.is_empty() && loaded.counts.is_empty() && loaded.scrobbles.is_empty());
    let before = data.client_queues.clone();
    let mut invalid = state("alice");
    invalid.current = Some(EntityRef::new(EntityKind::Track, "/not-in-queue.flac"));
    assert!(data.set_client_queue(invalid).is_err());
    assert_eq!(data.client_queues, before);
    let mut cleared = state("alice");
    cleared.tracks.clear();
    cleared.current = None;
    cleared.position_ms = 0;
    data.set_client_queue(cleared.clone()).unwrap();
    assert_eq!(data.client_queue("alice"), Some(&cleared));
    assert_eq!(data.client_queue("bob"), Some(&state("bob")));
    assert!(
        user::from_json(&user::to_json(&UserData::default()))
            .unwrap()
            .client_queues
            .is_empty()
    );
    let mut legacy = user::to_json(&UserData::default());
    legacy.set("format_version", 4_u32.into());
    assert!(user::from_json(&legacy).unwrap().client_queues.is_empty());
}

#[test]
fn client_queue_corruption_and_limits_refuse_without_replacing_retained_state() {
    let mut data = UserData::default();
    data.set_client_queue(state("alice")).unwrap();
    let before = data.client_queues.clone();
    for variant in 0..5 {
        let mut invalid = state("alice");
        match variant {
            0 => {
                invalid.current = Some(invalid.tracks[0].clone());
                invalid.tracks = vec![invalid.tracks[0].clone(); CLIENT_QUEUE_TRACK_LIMIT + 1];
            }
            1 => invalid.position_ms = MAX_EXACT_INTEGER + 1,
            2 => invalid.changed_by.clear(),
            3 => invalid.updated_at = MAX_DATE + 1,
            _ => {
                invalid.tracks.clear();
                invalid.current = None;
            }
        }
        assert!(data.set_client_queue(invalid).is_err());
        assert_eq!(data.client_queues, before);
    }
    let document = user::to_json(&data);
    let row = document.get("client_queues").unwrap().as_arr().unwrap()[0].clone();
    for invalid in [Json::Null, Json::Arr(vec![row.clone(), row.clone()])] {
        let mut broken = document.clone();
        broken.set("client_queues", invalid);
        assert!(user::from_json(&broken).is_err());
    }
    for (field, invalid) in [
        ("current", Json::Null),
        ("tracks", Json::Null),
        ("position_ms", "bad".into()),
    ] {
        let mut broken_row = row.clone();
        broken_row.set(field, invalid);
        let mut broken = document.clone();
        broken.set("client_queues", Json::Arr(vec![broken_row]));
        assert!(user::from_json(&broken).is_err());
    }
    let mut full = UserData::default();
    for id in 0..CLIENT_QUEUE_LIMIT {
        full.set_client_queue(state(&format!("owner-{id}")))
            .unwrap();
    }
    let before = full.client_queues.clone();
    assert!(full.set_client_queue(state("additional")).is_err());
    assert_eq!(full.client_queues, before);
    full.set_client_queue(state("owner-0")).unwrap();
}

#[test]
fn client_queue_personal_backups_rebind_only_the_selected_owner_and_imports_keep_current_state() {
    let source = Directory::new("client_queue_source");
    let destination = Directory::new("client_queue_destination");
    let mut data = UserData::default();
    data.set_client_queue(state("alice")).unwrap();
    data.set_client_queue(state("bob")).unwrap();
    user::save(&data, &user::user_path(source.path())).unwrap();
    let original = std::fs::read(user::user_path(source.path())).unwrap();
    let archive = account_backup::capture(source.path(), "alice").unwrap();
    assert_eq!(archive.personal().client_queues.len(), 1);
    assert_eq!(archive.personal().client_queues[0].owner, "backup");
    let archive = account_backup::from_json(&account_backup::to_json(&archive)).unwrap();
    let mut current = UserData::default();
    current.set_client_queue(state("bob")).unwrap();
    let (restored, photos) =
        account_backup::prepare(&current, archive, "carol", destination.path()).unwrap();
    assert!(photos.is_empty());
    assert_eq!(restored.client_queue("bob"), Some(&state("bob")));
    assert_eq!(restored.client_queue("carol"), Some(&state("carol")));
    assert!(restored.client_queue("alice").is_none());
    assert_eq!(
        std::fs::read(user::user_path(source.path())).unwrap(),
        original
    );
    let mut incoming = UserData::default();
    let mut older = state("bob");
    older.position_ms = 10;
    incoming.set_client_queue(older).unwrap();
    incoming.set_client_queue(state("carol")).unwrap();
    user::merge(&mut current, incoming);
    assert_eq!(current.client_queue("bob"), Some(&state("bob")));
    assert_eq!(current.client_queue("carol"), Some(&state("carol")));
    let mut incoming = UserData::default();
    let mut newer = state("bob");
    newer.updated_at += 1;
    newer.position_ms = 55;
    incoming.set_client_queue(newer.clone()).unwrap();
    user::merge(&mut current, incoming);
    assert_eq!(current.client_queue("bob"), Some(&newer));
}

#[test]
fn client_queue_references_support_reconciliation_undo_and_explicit_forget_without_listens() {
    use crate::model::{AudioFile, Catalog, Track};
    let source = Directory::new("client_queue_reattach");
    let catalog = Catalog {
        files: vec![
            AudioFile {
                id: 0,
                path: "/music/first.flac".into(),
                ..Default::default()
            },
            AudioFile {
                id: 1,
                path: "/music/second.flac".into(),
                ..Default::default()
            },
        ],
        tracks: vec![
            Track {
                id: 0,
                file_id: 0,
                ..Default::default()
            },
            Track {
                id: 1,
                file_id: 1,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut data = UserData::default();
    data.set_client_queue(state("alice")).unwrap();
    data.set_client_queue(state("bob")).unwrap();
    let from = state("alice").current.unwrap();
    let to = EntityRef::of(&catalog, EntityKind::Track, 1).unwrap();
    let waiting = user::waiting_references(&catalog, &data, "alice", None);
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].client_queues, 1);
    let id = data
        .relink("alice", &from, &to, &catalog, 1_700_000_010)
        .unwrap();
    assert_eq!(
        data.client_queue("alice").unwrap().current,
        Some(to.clone())
    );
    assert_eq!(data.client_queue("bob"), Some(&state("bob")));
    user::save(&data, &user::user_path(source.path())).unwrap();
    let archive = account_backup::capture(source.path(), "alice").unwrap();
    let archive = account_backup::from_json(&account_backup::to_json(&archive)).unwrap();
    let (mut restored, _) =
        account_backup::prepare(&UserData::default(), archive, "carol", source.path()).unwrap();
    assert_eq!(
        restored
            .preview_undo_relink("carol", id)
            .unwrap()
            .client_queues,
        1
    );
    restored.undo_relink("carol", id, 1_700_000_011).unwrap();
    assert_eq!(restored.client_queue("carol"), Some(&state("carol")));
    let mut decoded = user::from_json(&user::to_json(&data)).unwrap();
    decoded.undo_relink("alice", id, 1_700_000_012).unwrap();
    assert_eq!(decoded.client_queue("alice"), Some(&state("alice")));
    decoded.forget_waiting("alice", &from, &catalog).unwrap();
    let queue = decoded.client_queue("alice").unwrap();
    assert_eq!(queue.tracks, vec![state("alice").tracks[0].clone(); 2]);
    assert_eq!(queue.current, Some(queue.tracks[0].clone()));
    assert_eq!(queue.position_ms, 0);
    assert_eq!(decoded.client_queue("bob"), Some(&state("bob")));
    assert!(decoded.plays.is_empty() && decoded.counts.is_empty());
    assert!(user::from_json(&user::to_json(&decoded)).is_ok());
    // Queue-only references capture relocation evidence just like playlist entries.
    let mut relocatable = UserData::default();
    relocatable.set_client_queue(state("alice")).unwrap();
    let mut old = catalog.clone();
    old.files[1].path = from.key.clone();
    user::reconcile(&mut relocatable, &old);
    user::reconcile(&mut relocatable, &catalog);
    assert_eq!(relocatable.client_queue("alice").unwrap().current, Some(to));
    assert_eq!(relocatable.client_queue("alice").unwrap().tracks.len(), 3);
}
