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
