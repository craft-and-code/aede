use super::*;
use crate::{
    model::EntityKind,
    user::{self, EntityRef, Scrobble, UserData},
};

fn counter(json: &mut Json) -> &mut Json {
    let Json::Obj(root) = json else {
        panic!("object")
    };
    let Some(Json::Arr(rows)) = root.get_mut("counts") else {
        panic!("counts")
    };
    &mut rows[0]
}
fn play(at: u64, ms: u64) -> Play {
    Play {
        owner: "alice".into(),
        track: EntityRef::new(EntityKind::Track, "/music/01.flac"),
        at,
        ms_played: ms,
        position_ms: None,
        completed: true,
    }
}

#[test]
fn native_durations_survive_event_retention_and_undo_without_using_scrobble_lengths() {
    let mut data = UserData::default();
    for at in 0..=user::HISTORY_LIMIT as u64 {
        data.record_play(play(at, 1000));
    }
    assert_eq!(data.plays.len(), user::HISTORY_LIMIT);
    assert_eq!(data.counts[0].native_ms, Some(501_000));
    assert_eq!(data.counts[0].native_count, Some(501));
    data.record_scrobble(Scrobble {
        owner: "alice".into(),
        track: play(0, 0).track,
        at_ms: 900_000,
    })
    .unwrap();
    assert_eq!(data.counts[0].count, 502);
    assert_eq!(data.counts[0].native_ms, Some(501_000));
    assert!(data.forget_last_play("alice", &play(0, 0).track));
    assert_eq!(data.counts[0].native_ms, Some(500_000));
    assert_eq!(data.counts[0].native_count, Some(500));
    let restored = user::from_json(&user::to_json(&data)).unwrap();
    assert_eq!(restored.counts, data.counts);
    data.forget_history("alice");
    assert!(data.counts.is_empty());
}

#[test]
fn legacy_duration_coverage_remains_unknown_after_new_measured_visits() {
    let mut data = UserData::default();
    data.record_play(play(1, 1000));
    let mut json = user::to_json(&data);
    let row = counter(&mut json);
    row.set("native_ms", Json::Null);
    row.set("native_count", Json::Null);
    let mut legacy = user::from_json(&json).unwrap();
    assert_eq!(legacy.counts[0].native_ms, None);
    legacy.record_play(play(2, 2000));
    assert_eq!(legacy.counts[0].native_ms, Some(2000));
    assert_eq!(legacy.counts[0].native_count, None);
}

#[test]
fn changed_backup_counters_keep_a_lower_bound_without_claiming_complete_duration() {
    let mut data = UserData::default();
    data.record_play(play(1, 1000));
    let same = data.clone();
    user::merge(&mut data, same);
    assert_eq!(data.counts[0].native_count, Some(1));
    let mut later = data.clone();
    later.record_play(play(2, 2000));
    user::merge(&mut data, later.clone());
    assert_eq!(data.counts[0].native_ms, Some(3000));
    assert_eq!(data.counts[0].native_count, None);
    user::merge(&mut data, later);
    assert_eq!(data.counts[0].native_ms, Some(3000));
    assert_eq!(data.plays.len(), 2);
}

#[test]
fn distinct_visits_in_equal_counter_snapshots_cannot_claim_complete_merged_duration() {
    let mut local = UserData::default();
    local.record_play(play(1, 1000));
    let mut other = UserData::default();
    other.record_play(play(2, 1000));
    user::merge(&mut local, other);
    assert_eq!(local.plays.len(), 2);
    assert_eq!(local.counts[0].native_ms, Some(1000));
    assert_eq!(local.counts[0].native_count, None);
}

#[test]
fn undo_after_merging_disjoint_visits_preserves_remaining_evidence() {
    let mut local = UserData::default();
    local.record_play(play(1, 1000));
    local.record_play(play(2, 2000));
    let mut incoming = UserData::default();
    let mut skip = play(3, 10);
    skip.completed = false;
    incoming.record_play(skip.clone());
    user::merge(&mut local, incoming);

    assert!(local.forget_last_play("alice", &skip.track));
    let restored = user::from_json(&user::to_json(&local)).unwrap();
    let count = &restored.counts[0];
    assert_eq!(
        (count.count, count.completed_count, count.last_played),
        (2, 2, 2)
    );
    assert_eq!(count.native_ms, Some(3000));
    assert_eq!(count.native_count, None);
    assert!(local.forget_last_play("alice", &skip.track));
    assert_eq!(local.counts[0].count, 1);
    assert_eq!(local.counts[0].native_ms, Some(1000));
}

#[test]
fn undo_of_an_unmeasured_legacy_visit_preserves_surviving_measured_time() {
    let latest = play(30, 5000);
    let mut local = UserData::default();
    local.record_play(latest.clone());
    let mut legacy = user::to_json(&local);
    let row = counter(&mut legacy);
    row.set("native_ms", Json::Null);
    row.set("native_count", Json::Null);
    let mut local = user::from_json(&legacy).unwrap();
    let mut incoming = UserData::default();
    incoming.record_play(play(20, 2000));
    user::merge(&mut local, incoming);

    assert!(local.forget_last_play("alice", &latest.track));
    let restored = user::from_json(&user::to_json(&local)).unwrap();
    let count = &restored.counts[0];
    assert_eq!((count.count, count.last_played), (1, 20));
    assert_eq!(count.native_ms, Some(2000));
    assert_eq!(count.native_count, None);
}

#[test]
fn undo_keeps_a_partial_duration_readable_when_only_a_scrobble_remains() {
    let latest = play(30, 500);
    let mut data = UserData::default();
    data.record_play(latest.clone());
    data.record_scrobble(Scrobble {
        owner: latest.owner.clone(),
        track: latest.track.clone(),
        at_ms: 20_000,
    })
    .unwrap();
    let mut imported = user::to_json(&data);
    counter(&mut imported).set("native_ms", 1000u64.into());
    let mut data = user::from_json(&imported).unwrap();

    assert!(data.forget_last_play("alice", &latest.track));
    let restored = user::from_json(&user::to_json(&data)).unwrap();
    let count = &restored.counts[0];
    assert_eq!((count.count, count.last_played), (1, 20));
    assert_eq!(count.native_ms, Some(500));
    assert_eq!(count.native_count, None);
}

#[test]
fn malformed_or_contradictory_duration_totals_are_refused() {
    let mut data = UserData::default();
    data.record_play(play(1, 1000));
    for (field, value) in [
        ("native_ms", Json::Bool(true)),
        ("native_count", 2u32.into()),
    ] {
        let mut json = user::to_json(&data);
        counter(&mut json).set(field, value);
        assert!(user::from_json(&json).is_err());
    }
}
