use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
use serde_json::json;
#[test]
fn visual_rule_codec_requires_a_current_owner_and_never_writes_a_collection() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let auditor = login(address, "auditor");
    let path = "/api/me/v1/search/editor";
    let input = json!({"expression":"genre:Jazz AND album.rating:>=4"}).to_string();
    assert_eq!(http(address, "POST", path, None, &input).0, 401);
    let (status, reply, _) = http(address, "POST", path, Some(&alice), &input);
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["document"]["version"], 1);
    let exact_rating = json!({"document":{"version":1,"root":{"kind":"term","field":"rating","operator":"eq","value":"1"}}});
    let (status, projection, _) = http(
        address,
        "POST",
        path,
        Some(&alice),
        &exact_rating.to_string(),
    );
    assert_eq!(status, 200, "{projection}");
    assert_eq!(projection["expression"], "rating:=1");
    let compiled = json!({"document":reply["document"]}).to_string();
    assert_eq!(
        http(address, "POST", path, Some(&auditor), &compiled).0,
        200
    );
    assert_eq!(
        http(
            address,
            "POST",
            path,
            Some(&alice),
            r#"{"expression":"loved","document":{}}"#
        )
        .0,
        400
    );
    assert_eq!(
        http(
            address,
            "POST",
            path,
            Some(&alice),
            r#"{"document":{"version":2,"root":{"kind":"all"}}}"#
        )
        .0,
        400
    );
    assert_eq!(
        http(address, "GET", "/api/me/v1/collections", Some(&alice), "").1["items"],
        json!([])
    );
    server.abort();
}
