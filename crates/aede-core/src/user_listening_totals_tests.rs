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
