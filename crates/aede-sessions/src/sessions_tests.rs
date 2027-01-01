use super::*;

#[test]
fn throttling_limits_unknown_names_and_recovers_without_unbounded_storage() {
    let now = Instant::now();
    let mut attempts = Attempts::default();
    for _ in 0..5 {
        attempts.take("alice", now).unwrap();
    }
    assert_eq!(attempts.take("alice", now).unwrap_err(), Limited);
    for i in 0..95 {
        attempts.take(&format!("unknown-{i}"), now).unwrap();
    }
    assert!(attempts.take("another", now).is_err());
    attempts.take("alice", now + RATE_WINDOW).unwrap();
    assert_eq!(attempts.names.len(), 1);
}

#[test]
fn bearer_requires_exact_bytes_and_distinguishes_tabs_from_spaces() {
    assert_eq!(bearer("bEARER   hello", 5), Some("hello"));
    assert_eq!(bearer("Bearer\thello", 5), None);
    assert_eq!(bearer("Bearer hello ", 5), None);
    assert_eq!(bearer("Bearer ", 0), None);
}

#[test]
fn starting_a_session_requires_a_record_from_the_current_snapshot() {
    let now = Instant::now();
    let mut current = Accounts::bootstrap("first", "a long fictional passphrase", 1).unwrap();
    let old = current.clone();
    current.revoke_all().unwrap();
    let other = Accounts::bootstrap("second", "another fictional passphrase", 2).unwrap();
    let mut sessions = Sessions::default();
    let live = sessions
        .start(&current, current.find("first").unwrap(), now)
        .unwrap();
    for stale in [old.find("first").unwrap(), other.find("second").unwrap()] {
        assert!(matches!(
            sessions.start(&current, stale, now),
            Err(StartError::StaleAccount)
        ));
    }
    assert_eq!(sessions.count(), 1);
    assert!(
        sessions
            .principal(&current, live.token(), false, now)
            .is_some()
    );
}

#[test]
fn case_variants_share_the_same_sign_in_window() {
    let mut attempts = Attempts::default();
    let now = Instant::now();
    for name in ["Alice", "alice", "ALICE", "AlIce", "alice"] {
        attempts.take(name, now).unwrap();
    }
    assert_eq!(attempts.take("aLiCe", now), Err(Limited));
    attempts.take("other", now).unwrap();
    attempts.take("alice", now + RATE_WINDOW).unwrap();
}
