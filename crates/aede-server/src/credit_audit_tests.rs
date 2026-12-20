use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
use serde_json::json;

#[test]
fn credit_audit_refuses_filters_sent_in_the_request_body() {
    let fixture = Fixture::new();
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let user = login(address, "alice");
    let path = "/api/v1/credit-audit";
    let (status, body, _) = http(
        address,
        "GET",
        path,
        Some(&user),
        r#"{"status":"credited"}"#,
    );
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_body");

    let (status, page, _) = http(
        address,
        "GET",
        &format!("{path}?status=credited"),
        Some(&user),
        "",
    );
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["items"], json!([]));
    server.abort();
}

#[test]
fn credit_audit_keeps_catalogue_totals_while_filtering_editions() {
    let fixture = Fixture::new();
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let user = login(address, "alice");
    let path = "/api/v1/credit-audit";
    let (status, all, _) = http(address, "GET", path, Some(&user), "");
    assert_eq!(status, 200, "{all}");
    let guard = runtime.block_on(fixture.0.catalog.read());
    let catalogue = guard.as_ref().unwrap();
    assert_eq!(all["recordings"]["total"], catalogue.recordings.len());
    assert_eq!(all["editions"]["total"], catalogue.releases.len());
    drop(guard);
    assert!(
        all["items"][0]["reference"]
            .as_str()
            .unwrap()
            .starts_with("release:")
    );
    let artist = all["items"][0]["artist_reference"].as_str().unwrap();
    assert!(artist.starts_with("artist:"));
    let (status, detail, _) = http(
        address,
        "GET",
        &format!("/api/v1/artist?ref={artist}"),
        Some(&user),
        "",
    );
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["name"], all["items"][0]["artist"]);
    let (_, empty, _) = http(
        address,
        "GET",
        &format!("{path}?status=credited&limit=1"),
        Some(&user),
        "",
    );
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["items"], json!([]));
    assert_eq!(empty["recordings"], all["recordings"]);
    assert_eq!(
        http(
            address,
            "GET",
            &format!("{path}?status=unknown"),
            Some(&user),
            ""
        )
        .0,
        400
    );
    server.abort();
}

#[test]
fn credit_audit_totals_exclude_blocked_recordings_and_editions() {
    use crate::parental_test_support::{policy, save_policy};

    let fixture = Fixture::new();
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let supervisor = login(address, "operator");
    let user = login(address, "alice");
    save_policy(address, &supervisor, "alice", policy(vec!["artist:ac/dc"]));
    let (status, audit, _) = http(address, "GET", "/api/v1/credit-audit", Some(&user), "");
    assert_eq!(status, 200, "{audit}");
    assert_eq!(audit["editions"]["total"], 0);
    assert_eq!(audit["recordings"]["total"], 0);
    assert_eq!(audit["items"], json!([]));
    server.abort();
}
