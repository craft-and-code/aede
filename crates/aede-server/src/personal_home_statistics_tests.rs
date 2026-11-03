use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
#[test]
fn home_statistics_are_private_bounded_and_include_account_creation_without_public_cache_state() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let track = {
        let catalog = fixture.0.catalog.blocking_read();
        EntityRef::of(
            catalog.as_ref().unwrap(),
            aede_core::model::EntityKind::Track,
            0,
        )
        .unwrap()
        .to_token()
    };
    assert_eq!(
        http(
            address,
            "POST",
            "/api/me/v1/history",
            Some(&alice),
            &serde_json::json!({"track":track,"at":100,"ms_played":1000,"completed":true})
                .to_string()
        )
        .0,
        201
    );
    let route = "/api/me/v1/home-statistics?albums_limit=20&tracks_limit=5&artists_limit=20&genres_limit=20&timezone_offset_minutes=60";
    let (status, result, headers) = http(address, "GET", route, Some(&alice), "");
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["top_tracks"][0]["play_count"], 1);
    assert!(result["account_created_at"].is_number());
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("cache-control: no-store")
    );
    assert_eq!(result["daily"].as_array().unwrap().len(), 7);
    assert_eq!(
        http(address, "GET", route, Some(&bob), "").1["top_tracks"],
        serde_json::json!([])
    );
    assert_eq!(http(address, "GET", route, Some(&auditor), "").0, 200);
    assert_eq!(http(address, "GET", route, None, "").0, 401);
    for query in [
        "owner=bob",
        "tracks_limit=101",
        "albums_limit=11",
        "genres_limit=21",
        "timezone_offset_minutes=-841",
        "timezone=missing%2Fzone",
    ] {
        assert_eq!(
            http(
                address,
                "GET",
                &format!("/api/me/v1/home-statistics?{query}"),
                Some(&alice),
                ""
            )
            .0,
            400,
            "{query}"
        );
    }
    server.abort();
}
