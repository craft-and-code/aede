use super::*;
use crate::accounts_test_support::{Fixture, http, login};
#[test]
fn external_measurements_are_private_idempotent_and_not_library_visits() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let accounts = fixture.accounts();
    let alice_owner = accounts.find("alice").unwrap().id.clone();
    let bob_owner = accounts.find("bob").unwrap().id.clone();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let input=serde_json::json!({"kind":"radio","key":"station-one","title":"Example radio","event_id":"session-one","started_at":clock::now_seconds(),"duration_ms":5000}).to_string();
    let path = "/api/me/v1/external-listening";
    assert_eq!(http(address, "POST", path, None, &input).0, 401);
    assert_eq!(http(address, "POST", path, Some(&auditor), &input).0, 403);
    for _ in 0..2 {
        let (status, answer, _) = http(address, "POST", path, Some(&alice), &input);
        assert_eq!(status, 200, "{answer}");
    }
    let data = user::load(&user::user_path(&fixture.0.data_dir))
        .unwrap()
        .unwrap();
    assert_eq!(
        user::external::top(&data, &alice_owner, "radio", 5)[0].duration_ms,
        5000
    );
    assert!(user::external::top(&data, &bob_owner, "radio", 5).is_empty());
    assert!(user::external::top(&data, "alice", "radio", 5).is_empty());
    assert!(data.plays.is_empty());
    assert!(data.counts.is_empty());
    let mut bad: serde_json::Value = serde_json::from_str(&input).unwrap();
    bad["owner"] = serde_json::json!("bob");
    assert_eq!(
        http(address, "POST", path, Some(&bob), &bad.to_string()).0,
        400
    );
    server.abort();
}
