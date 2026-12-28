use super::*;
fn event(owner: &str, id: &str, at: u64, duration: u64) -> ExternalListen {
    ExternalListen {
        owner: owner.into(),
        kind: "radio".into(),
        event_id: id.into(),
        key: "station-one".into(),
        title: "Example radio".into(),
        started_at: at,
        updated_at: at,
        duration_ms: duration,
        broadcasts: Vec::new(),
        artist: None,
        album: None,
    }
}
#[test]
fn retries_and_old_cumulative_updates_do_not_inflate_owner_totals() {
    let mut data = UserData::default();
    for ms in [1000, 3000, 1000, 3000] {
        record(&mut data, event("alice", "first", 100, ms), 104).unwrap();
    }
    record(&mut data, event("bob", "first", 100, 2000), 104).unwrap();
    assert_eq!(top(&data, "alice", "radio", 5)[0].duration_ms, 3000);
    assert_eq!(top(&data, "alice", "radio", 5)[0].listens, 1);
    assert_eq!(top(&data, "bob", "radio", 5)[0].duration_ms, 2000);
    let mut changed = event("alice", "first", 100, 5000);
    changed.key = "other".into();
    assert!(record(&mut data, changed, 106).is_err());
    assert_eq!(top(&data, "alice", "radio", 5)[0].duration_ms, 3000);
}
#[test]
fn expired_sessions_are_pruned_but_late_retries_cannot_replay_them() {
    let mut data = UserData::default();
    record(&mut data, event("alice", "old", 100, 5000), 106).unwrap();
    record(&mut data, event("alice", "new", DAY + 101, 1000), DAY + 102).unwrap();
    assert_eq!(data.external_listens.len(), 1);
    assert!(record(&mut data, event("alice", "old", 100, 6000), DAY + 102).is_err());
    assert_eq!(top(&data, "alice", "radio", 5)[0].duration_ms, 6000);
    assert_eq!(top(&data, "alice", "radio", 5)[0].listens, 2);
}

#[test]
fn expired_sessions_from_inactive_owners_do_not_fill_the_shared_journal() {
    let mut data = UserData::default();
    record(&mut data, event("alice", "retired", 100, 5000), 106).unwrap();
    data.external_listens.extend(
        (0..8)
            .flat_map(|owner| {
                (0..4096)
                    .map(move |id| event(&format!("old-owner-{owner}"), &id.to_string(), 100, 1000))
            })
            .take(32_766),
    );
    data.external_listens
        .push(event("bob", "current", DAY + 100, 2000));
    assert_eq!(data.external_listens.len(), 32_768);

    record(
        &mut data,
        event("carol", "first", DAY + 101, 1000),
        DAY + 102,
    )
    .unwrap();
    assert_eq!(data.external_listens.len(), 2);
    assert_eq!(data.external_listens[0].owner, "bob");
    assert_eq!(data.external_listens[1].owner, "carol");
    assert_eq!(top(&data, "alice", "radio", 5)[0].duration_ms, 5000);
    assert_eq!(data.radio_history[0].event_id, "retired");
    assert!(record(&mut data, event("alice", "retired", 100, 6000), DAY + 102).is_err());
}

#[test]
fn late_labels_fill_only_missing_details_of_retained_visits() {
    for kind in ["radio", "podcast", "video"] {
        let mut data = UserData::default();
        let mut incoming = event("alice", "one", 100, 4000);
        incoming.kind = kind.into();
        if kind == "video" {
            incoming.key = "a".repeat(64);
        }
        assert!(record_update(&mut data, incoming.clone(), 103).unwrap());
        incoming.duration_ms = 3000;
        if kind == "video" {
            incoming.artist = Some("Example artist".into());
            incoming.album = Some("Example release".into());
        } else {
            incoming.broadcasts = vec!["Example programme".into()];
        }
        assert!(record_update(&mut data, incoming.clone(), 104).unwrap());
        if kind == "video" {
            incoming.artist = Some("Stale artist".into());
        } else {
            incoming.broadcasts = vec!["Stale programme".into()];
        }
        assert!(!record_update(&mut data, incoming.clone(), 105).unwrap());
        let visit = match kind {
            "radio" => &data.radio_history[0],
            "podcast" => &data.podcast_history[0],
            _ => &data.video_history[0],
        };
        assert_eq!(visit.duration_ms, 4000);
        assert_eq!(visit.updated_at, 103);
        if kind == "video" {
            assert_eq!(visit.artist.as_deref(), Some("Example artist"));
            assert_eq!(visit.album.as_deref(), Some("Example release"));
        } else {
            assert_eq!(visit.broadcasts, ["Example programme"]);
            let total = &top(&data, "alice", kind, 5)[0];
            assert_eq!(total.duration_ms, 4000);
            assert_eq!(total.listens, 1);
        }
        assert_eq!(data.forget_history("alice").0, 1);
        assert!(!record_update(&mut data, incoming, 106).unwrap());
        assert_eq!(data.history_counts("alice").0, 0);
    }
}

#[test]
fn persistence_and_backup_merge_preserve_evidence_without_recounting_it() {
    let mut data = UserData::default();
    record(&mut data, event("alice", "one", 100, 5000), 106).unwrap();
    let decoded = super::super::from_json(&super::super::to_json(&data)).unwrap();
    assert_eq!(decoded.external_listens, data.external_listens);
    assert_eq!(decoded.external_totals, data.external_totals);
    super::super::merge(&mut data, decoded);
    assert_eq!(top(&data, "alice", "radio", 5)[0].duration_ms, 5000);
    record(&mut data, event("alice", "one", 100, 6000), 107).unwrap();
    assert_eq!(top(&data, "alice", "radio", 5)[0].duration_ms, 6000);
    let mut broken = super::super::to_json(&data);
    broken.set("external_listens", crate::json::Json::Bool(false));
    assert!(super::super::from_json(&broken).is_err());
}

#[test]
fn radio_visit_keeps_broadcasts_after_journal_expiry_and_respects_reset() {
    let mut data = UserData::default();
    let mut first = event("alice", "one", 100, 4000);
    first.broadcasts = vec!["Artist — Track".into()];
    record(&mut data, first.clone(), 105).unwrap();
    record(&mut data, event("bob", "one", 100, 3000), 105).unwrap();
    assert_eq!(
        super::super::from_json(&super::super::to_json(&data))
            .unwrap()
            .radio_history,
        data.radio_history
    );
    record(&mut data, event("alice", "two", DAY + 101, 2000), DAY + 104).unwrap();
    assert_eq!(data.radio_history[0].broadcasts, first.broadcasts);
    let mut restored = UserData::default();
    super::super::merge(&mut restored, data.clone());
    assert_eq!(restored.radio_history.len(), 3);
    assert_eq!(data.forget_history("alice").0, 2);
    record(&mut data, event("alice", "two", DAY + 101, 3000), DAY + 105).unwrap();
    assert_eq!(data.radio_history.len(), 1);
    assert_eq!(data.radio_history[0].owner, "bob");
}

#[test]
fn importing_longer_radio_visits_retains_known_broadcast_labels_in_both_merge_orders() {
    let mut labelled = UserData::default();
    let mut longer = UserData::default();
    let mut visit = event("alice", "one", 100, 4000);
    visit.broadcasts = vec!["Artist — Track".into()];
    record(&mut labelled, visit.clone(), 105).unwrap();
    record(&mut longer, event("alice", "one", 100, 5000), 106).unwrap();

    for (mut held, incoming) in [(labelled.clone(), longer.clone()), (longer, labelled)] {
        super::super::merge(&mut held, incoming);
        assert_eq!(held.radio_history.len(), 1);
        assert_eq!(held.radio_history[0].broadcasts, visit.broadcasts);
        assert_eq!(held.radio_history[0].duration_ms, 5000);
        assert_eq!(top(&held, "alice", "radio", 5)[0].listens, 1);
    }
}

#[test]
fn podcast_history_keeps_episode_labels_beyond_expiry_and_can_be_cleared() {
    let mut data = UserData::default();
    let mut podcast = event("alice", "episode-one", 100, 5000);
    podcast.kind = "podcast".into();
    podcast.broadcasts = vec!["Episode One".into()];
    record(&mut data, podcast.clone(), 105).unwrap();
    record(
        &mut data,
        event("alice", "radio", DAY + 101, 1000),
        DAY + 102,
    )
    .unwrap();
    let saved = super::super::from_json(&super::super::to_json(&data)).unwrap();
    assert_eq!(saved.podcast_history[0].broadcasts, podcast.broadcasts);
    assert!(
        saved
            .external_listens
            .iter()
            .all(|r| r.broadcasts.is_empty())
    );
    let mut restored = UserData::default();
    super::super::merge(&mut restored, saved);
    assert_eq!(restored.forget_history("alice").0, 2);
    assert!(restored.podcast_history.is_empty());
    assert_eq!(top(&restored, "alice", "podcast", 5)[0].duration_ms, 5000);
}

#[test]
fn video_labels_follow_the_exact_clip_and_owner_across_legacy_visits_and_backups() {
    let mut data = UserData::default();
    let mut video = event("alice", "first", 100, 5000);
    video.kind = "video".into();
    video.key = "a".repeat(64);
    record(&mut data, video.clone(), 106).unwrap();
    let mut bob = video.clone();
    bob.owner = "bob".into();
    record(&mut data, bob, 106).unwrap();
    let mut legacy = data.video_history.clone();
    video.event_id = "again".into();
    video.artist = Some("Portishead".into());
    video.album = Some("Magic Doors".into());
    record(&mut data, video, 109).unwrap();
    let decoded = super::super::from_json(&super::super::to_json(&data)).unwrap();
    assert_eq!(decoded.video_history, data.video_history);
    legacy[0].duration_ms += 1000;
    merge_history(&mut legacy, decoded.video_history);
    assert_eq!(legacy[0].duration_ms, 6000);
    assert_eq!(legacy[0].album.as_deref(), Some("Magic Doors"));
    assert_eq!(legacy[0].artist.as_deref(), Some("Portishead"));
    assert_eq!(legacy[1].album, None);
    assert_eq!(legacy[2].album, legacy[0].album);
}

#[test]
fn sqlite_retains_both_recent_sessions_and_each_external_history() {
    let dir = crate::store_lock::test_support::Directory::new("personal_external");
    let path = crate::user::user_path(dir.path());
    let mut data = UserData::default();
    for kind in ["radio", "podcast", "video"] {
        let mut row = event("alice", kind, 100, 1000);
        row.kind = kind.into();
        if kind == "video" {
            row.key = "a".repeat(64);
            row.artist = Some("Artist".into());
        } else {
            row.broadcasts.push("Programme".into());
        }
        record(&mut data, row, 104).unwrap();
    }
    assert_eq!(data.radio_history.len(), 1);
    assert_eq!(data.podcast_history.len(), 1);
    assert_eq!(data.video_history.len(), 1);
    crate::user::save(&data, &path).unwrap();
    crate::user::sqlite::migrate(dir.path()).unwrap();
    let restored = crate::user::load(&path).unwrap().unwrap();
    assert_eq!(crate::user::to_json(&restored), crate::user::to_json(&data));
}
