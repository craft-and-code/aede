use crate::{
    accounts_test_support::{Fixture, http, login},
    test_support::{start_server, test_runtime},
};
use aede_core::{model::EntityKind, user::EntityRef};
#[test]
fn selections_are_private_idempotent_and_read_only_for_auditors() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let reference = {
        let guard = fixture.0.catalog.try_read().unwrap();
        let catalog = guard.as_ref().unwrap();
        EntityRef::of(catalog, EntityKind::Release, catalog.releases[0].id)
            .unwrap()
            .to_token()
    };
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let route = "/api/me/v1/listen-later";
    assert_eq!(http(address, "GET", route, None, "").0, 401);
    let body = serde_json::json!({"reference":reference,"selected":true}).to_string();
    for _ in 0..2 {
        let (status, data, headers) = http(address, "POST", route, Some(&alice), &body);
        assert_eq!(status, 200, "{data}");
        assert_eq!(data["items"].as_array().unwrap().len(), 1);
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("cache-control: no-store")
        );
    }
    for token in [&bob, &auditor] {
        let (status, data, _) = http(address, "GET", route, Some(token), "");
        assert_eq!(status, 200);
        assert!(data["items"].as_array().unwrap().is_empty());
    }
    assert_eq!(http(address, "POST", route, Some(&auditor), &body).0, 403);
    assert_eq!(
        http(
            address,
            "GET",
            &format!("{route}?owner=bob"),
            Some(&alice),
            ""
        )
        .0,
        400
    );
    let body = serde_json::json!({"reference":reference,"selected":false}).to_string();
    assert!(
        http(address, "POST", route, Some(&alice), &body).1["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    server.abort();
}
