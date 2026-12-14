use super::*;
use crate::{
    home_statistics::{self, Options},
    model::{self, EntityKind},
    user::{self, EntityRef, PlayCount},
};
fn play(at: u64, ms: u64) -> Play {
    Play {
        owner: "alice".into(),
        track: EntityRef::new(EntityKind::Track, "/music/01.flac"),
        at,
        ms_played: ms,
        position_ms: None,
        completed: false,
    }
}
#[test]
fn future_weekly_evidence_survives_a_bounded_native_journal_without_counting_it_twice() {
    let catalog = model::build(
        vec![model::tests::track(
            "/music/01.flac",
            &[("title", "Example")],
            1000,
        )],
        vec!["/music".into()],
        1,
        &[],
    );
    let mut data = UserData::default();
    let day = 86_400;
    let mut all = Vec::new();
    for date in 1..=7 {
        for visit in 0..100 {
            let event = play(date * day + 3600 + visit * 30, 1000);
            record(&mut data, &event, event.at + 5);
            all.push(event);
        }
    }
    data.plays = all.into_iter().skip(200).collect();
    data.counts.push(PlayCount {
        owner: "alice".into(),
        track: play(0, 0).track,
        count: 700,
        completed_count: 0,
        native_ms: Some(700_000),
        native_count: Some(700),
        last_played: 7 * day + 7000,
    });
    let result = home_statistics::report(
        &catalog,
        &data,
        "alice",
        Some(1),
        7 * day + 43_200,
        Options::default(),
    )
    .unwrap();
    assert_eq!(result["coverage"]["retained_native_events"], 500);
    assert_eq!(
        result["daily"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["native_ms"].as_u64().unwrap())
            .sum::<u64>(),
        700_000
    );
    assert_eq!(result["daily"][0]["coverage"], "partial");
    assert_eq!(result["daily"][1]["coverage"], "complete");
    assert_eq!(result["daily"][6]["native_ms"], 100_000);
    let restored = user::from_json(&user::to_json(&data)).unwrap();
    assert_eq!(restored.native_buckets, data.native_buckets);
}
#[test]
fn reset_and_undo_retire_coverage_without_erasing_another_owners_intervals() {
    let mut data = UserData::default();
    let now = 20 * 86_400 + 100;
    record(&mut data, &play(now, 1000), now + 10);
    record(&mut data, &play(now + 20, 2000), now + 30);
    let mut other = play(now, 9000);
    other.owner = "bob".into();
    record(&mut data, &other, now + 30);
    data.plays = vec![play(now + 20, 2000)];
    undo(&mut data, &play(now, 1000), now + 40);
    assert_eq!(
        data.native_buckets
            .iter()
            .find(|row| row.owner == "alice")
            .unwrap()
            .ms,
        2000
    );
    assert_eq!(
        data.native_coverage
            .iter()
            .find(|row| row.owner == "alice")
            .unwrap()
            .since,
        None
    );
    reset(&mut data, "alice", now + 50);
    assert!(data.native_buckets.iter().all(|row| row.owner == "bob"));
    assert_eq!(
        data.native_coverage
            .iter()
            .find(|row| row.owner == "alice")
            .unwrap()
            .since,
        None
    );
}
#[test]
fn retention_is_bounded_and_backup_overlap_uses_maximum_with_unknown_coverage() {
    let mut data = UserData::default();
    let first = 20 * 86_400;
    for index in 0..LIMIT as u64 + 100 {
        let at = first + index * INTERVAL;
        record(&mut data, &play(at, 1000), at);
    }
    assert_eq!(data.native_buckets.len(), LIMIT);
    assert!(validate(&data).is_ok());
    let before = user::to_json(&data);
    let same = data.clone();
    let now = first + (LIMIT as u64 + 99) * INTERVAL;
    merge(&mut data, same.native_buckets, same.native_coverage, now);
    assert_eq!(user::to_json(&data), before);
    let mut changed = data.clone();
    changed.native_buckets[0].ms += 2000;
    merge(
        &mut data,
        changed.native_buckets.clone(),
        changed.native_coverage.clone(),
        now,
    );
    assert_eq!(data.native_buckets[0].ms, 3000);
    assert_eq!(data.native_coverage[0].since, None);

    let after_first_import = data.native_coverage.clone();
    merge(
        &mut data,
        changed.native_buckets,
        changed.native_coverage,
        now + 10,
    );
    assert_eq!(data.native_coverage, after_first_import);
}

#[test]
fn an_undated_visit_retires_daily_coverage_instead_of_becoming_a_1970_interval() {
    let mut data = UserData::default();
    let now = 100 * 86400 + 100;
    record(&mut data, &play(0, 1000), now);
    assert!(data.native_buckets.is_empty());
    assert_eq!(data.native_coverage[0].since, None);
}
