use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{encoded, start_server, test_runtime};
use serde_json::json;

#[test]
fn manual_collections_are_atomic_private_editable_and_reversible() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let token = EntityRef::of(&catalog, EntityKind::Track, 0)
        .unwrap()
        .to_token();
    let total = catalog.tracks.len();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let (status, smart, _) = http(
        address,
        "PUT",
        "/api/me/v1/collection?name=Chosen",
        Some(&alice),
        r#"{"expression":"played:>=0","create_only":true}"#,
    );
    assert_eq!(status, 200, "{smart}");
    assert_eq!(smart["kind"], "smart");
    let path = format!("/api/me/v1/collection?id={}", smart["id"].as_str().unwrap());
    let freeze = json!({"action":"freeze","revision":smart["revision"]}).to_string();
    assert_eq!(
        http(address, "PATCH", &path, Some(&auditor), &freeze).0,
        403
    );
    assert_eq!(http(address, "PATCH", &path, Some(&bob), &freeze).0, 404);
    let (status, frozen, _) = http(address, "PATCH", &path, Some(&alice), &freeze);
    assert_eq!(status, 200, "{frozen}");
    assert_eq!(frozen["kind"], "manual");
    assert_eq!(frozen["member_count"], total);
    assert_eq!(frozen["can_restore_rule"], true);
    assert_eq!(frozen["id"], smart["id"]);
    assert_eq!(frozen["expression"], "");
    assert_eq!(http(address, "PATCH", &path, Some(&alice), &freeze).0, 409);
    let search = format!(
        "/api/me/v1/search?collection_id={}&revision={}&limit=1",
        frozen["id"].as_str().unwrap(),
        frozen["revision"].as_str().unwrap()
    );
    assert_eq!(
        http(address, "GET", &search, Some(&alice), "").1["total"],
        total
    );
    let members = format!(
        "/api/me/v1/collection/members?id={}&limit=50",
        frozen["id"].as_str().unwrap()
    );
    let (status, page, _) = http(address, "GET", &members, Some(&alice), "");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], total);
    assert!(
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["available"] == true)
    );
    let remove =
        json!({"action":"remove","revision":frozen["revision"],"references":[token]}).to_string();
    let (status, edited, _) = http(address, "PATCH", &path, Some(&alice), &remove);
    assert_eq!(status, 200, "{edited}");
    assert_eq!(edited["member_count"], total - 1);
    assert_eq!(http(address, "GET", &search, Some(&alice), "").0, 409);
    let restore = json!({"action":"automatic","revision":edited["revision"]}).to_string();
    let (status, restored, _) = http(address, "PATCH", &path, Some(&alice), &restore);
    assert_eq!(status, 200, "{restored}");
    assert_eq!(restored["kind"], "smart");
    assert_eq!(restored["expression"], "played:>=0");
    let (_, empty, _) = http(
        address,
        "PUT",
        "/api/me/v1/collection?name=Empty",
        Some(&alice),
        r#"{"kind":"manual","create_only":true}"#,
    );
    assert_eq!(empty["kind"], "manual");
    assert_eq!(empty["member_count"], 0);
    let (_, rows, _) = http(address, "GET", "/api/me/v1/collections", Some(&alice), "");
    assert_eq!(
        rows["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == "Empty")
            .unwrap()["duration_ms"],
        0
    );
    let path = format!("/api/me/v1/collection?id={}", empty["id"].as_str().unwrap());
    let add = json!({"action":"add","revision":empty["revision"],"references":[token]}).to_string();
    let (status, added, _) = http(address, "PATCH", &path, Some(&alice), &add);
    assert_eq!(status, 200, "{added}");
    assert_eq!(added["member_count"], 1);
    assert_eq!(added["can_restore_rule"], false);
    let invalid = format!(
        "/api/me/v1/search?expression={}&collection_id={}",
        encoded("loved"),
        added["id"].as_str().unwrap()
    );
    assert_eq!(http(address, "GET", &invalid, Some(&alice), "").0, 400);
    server.abort();
}
