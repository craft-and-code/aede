use super::*;
use crate::accounts_test_support::Fixture;
use std::{sync::mpsc, thread, time::Duration};

#[test]
fn lease_admission_waits_for_a_short_personal_statistics_writer() {
    let fixture = Fixture::new();
    let state = fixture.0.clone();
    let held = StoreLock::try_acquire(&state.data_dir).unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        started_tx.send(()).unwrap();
        let result = lease_lock(&state);
        let outcome = result.as_ref().map(|_| ()).map_err(|error| error.code);
        done_tx.send(outcome).unwrap();
    });
    started_rx.recv().unwrap();
    assert!(
        matches!(
            done_rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ),
        "statistics must not immediately refuse an independent lease renewal"
    );
    drop(held);
    assert!(
        done_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .is_ok()
    );
    worker.join().unwrap();
}

#[test]
fn lease_writer_wait_is_bounded_and_terminal_shutdown_wins_a_ready_lock() {
    let fixture = Fixture::new();
    let state = &fixture.0;
    let held = StoreLock::try_acquire(&state.data_dir).unwrap();
    let began = std::time::Instant::now();
    let failure = match lease_lock(state) {
        Err(failure) => failure,
        Ok(_) => panic!("writer should remain busy"),
    };
    assert_eq!(failure.code, "store_busy");
    assert!(began.elapsed() < Duration::from_secs(3));
    let _ = state.shutdown.send(());
    drop(held);
    let failure = match lease_lock(state) {
        Err(failure) => failure,
        Ok(_) => panic!("shutdown must not admit a new lease"),
    };
    assert_eq!(failure.code, "server_shutdown");
}

#[tokio::test]
async fn a_queued_lease_rechecks_credentials_before_reserving_any_new_authority() {
    let fixture = Fixture::new();
    let mut accounts = fixture.accounts();
    let (principal, _) =
        auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
    let held = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
    let mut request = Request::builder()
        .uri("/api/me/v1/parental/lease")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            r#"{"action":"reserve","media":{"kind":"radio"},"seconds":10}"#,
        ))
        .unwrap();
    request.extensions_mut().insert(principal);
    let mut queued = Box::pin(lease(State(fixture.0.clone()), request));
    assert!(
        tokio::time::timeout(Duration::from_millis(50), queued.as_mut())
            .await
            .is_err()
    );
    accounts.revoke("alice", 20).unwrap();
    accounts::save(&accounts, &accounts::accounts_path(&fixture.0.data_dir)).unwrap();
    drop(held);
    let failure = tokio::time::timeout(Duration::from_secs(1), queued)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(failure.code, "unauthorized");
}
