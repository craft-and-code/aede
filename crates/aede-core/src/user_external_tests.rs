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
