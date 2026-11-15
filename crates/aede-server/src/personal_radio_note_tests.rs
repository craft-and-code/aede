use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
use serde_json::json;

#[test]
fn notes_are_private_per_station_and_reject_stale_edits() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (addr, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(addr, "alice");
    let bob = login(addr, "bob");
    let auditor = login(addr, "auditor");
    let endpoint = "/api/me/v1/radio-note?station=ea1ece7a-183d-40ea-8530-b076060c35ef";
    let other = "/api/me/v1/radio-note?station=716e45bb-aaf6-4085-8bfd-d7e54a069dd6";
    let content = "Live le lundi.\nÀ retrouver.";
    let save = json!({"expected":"","note":content}).to_string();
    let note = json!({"note":content});
    assert_eq!(http(addr, "GET", endpoint, None, "").0, 401);
    assert_eq!(http(addr, "PUT", endpoint, Some(&auditor), &save).0, 403);
    assert_eq!(
        http(addr, "GET", endpoint, Some(&alice), "").1,
        json!({"note":""})
    );
    let (status, response, _) = http(addr, "PUT", endpoint, Some(&alice), &save);
    assert_eq!((status, response), (200, note.clone()));
    assert_eq!(http(addr, "GET", endpoint, Some(&alice), "").1, note);
    assert_eq!(
        http(addr, "GET", other, Some(&alice), "").1,
        json!({"note":""})
    );
    assert_eq!(
        http(addr, "GET", endpoint, Some(&bob), "").1,
        json!({"note":""})
    );
    let stale = json!({"expected":"","note":"Stale draft"}).to_string();
    let (status, response, _) = http(addr, "PUT", endpoint, Some(&alice), &stale);
    assert_eq!(status, 409, "{response}");
    assert_eq!(response["error"]["code"], "radio_note_changed");
    assert_eq!(http(addr, "GET", endpoint, Some(&alice), "").1, note);
    assert_eq!(
        http(addr, "GET", "/api/me/v1/preferences", Some(&alice), "").1,
        json!({"values":{}})
    );
    let (status, response, _) = http(
        addr,
        "PUT",
        endpoint,
        Some(&alice),
        &json!({"expected":content,"note":"  "}).to_string(),
    );
    assert_eq!((status, response), (200, json!({"note":""})));
    assert_eq!(
        http(addr, "GET", endpoint, Some(&alice), "").1,
        json!({"note":""})
    );
    assert_eq!(
        http(
            addr,
            "GET",
            "/api/me/v1/radio-note?station=not-a-uuid",
            Some(&alice),
            ""
        )
        .0,
        400
    );
    assert_eq!(
        http(
            addr,
            "PUT",
            other,
            Some(&alice),
            &json!({"expected":"","note":"a".repeat(2001)}).to_string()
        )
        .0,
        400
    );
    let preferences = http(addr, "GET", "/api/me/v1/preferences", Some(&alice), "").1;
    assert_eq!(preferences, json!({"values":{}}));
    server.abort();
}
