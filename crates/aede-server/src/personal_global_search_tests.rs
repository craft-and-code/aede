use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{encoded, start_server, test_runtime};
#[test]
fn global_search_is_literal_owner_scoped_paged_and_read_only() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let title = catalog.tracks[0].title.clone();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let route = format!("/api/me/v1/global-search?q={}&limit=1", encoded(&title));
    assert_eq!(http(address, "GET", &route, None, "").0, 401);
    let (status, page, _) = http(address, "GET", &route, Some(&alice), "");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["groups"]["tracks"]["items"][0]["title"], title);
    assert!(
        page["groups"]["recordings"].is_null(),
        "legacy all is stable"
    );
    let (_, musical, _) = http(
        address,
        "GET",
        &format!("{route}&music=true"),
        Some(&alice),
        "",
    );
    let result = &musical["groups"]["recordings"]["items"][0];
    let reference = result["reference"].as_str().unwrap();
    assert!(reference.starts_with("recording:"));
    for group in ["works", "recordings", "release_groups"] {
        assert!(musical["groups"][group].is_object());
    }
    let (_, focus, _) = http(
        address,
        "GET",
        &format!("/api/v1/relations?ref={}", encoded(reference)),
        Some(&alice),
        "",
    );
    assert_eq!(focus["reference"], reference);
    assert_eq!(focus["items"][0]["reason"], "tracks");
    assert_eq!(
        http(
            address,
            "GET",
            "/api/me/v1/global-search?q=artist%3A%22&kind=tracks",
            Some(&alice),
            ""
        )
        .0,
        200
    );
    for query in [
        "q=",
        "q=test&kind=unknown",
        "q=test&limit=51",
        "q=test&limit=0",
        "q=test&unexpected=1",
    ] {
        assert_eq!(
            http(
                address,
                "GET",
                &format!("/api/me/v1/global-search?{query}"),
                Some(&alice),
                ""
            )
            .0,
            400
        );
    }
    let body = r#"{"expression":"title:example"}"#;
    assert_eq!(
        http(
            address,
            "PUT",
            "/api/me/v1/collection?name=Private%20needle",
            Some(&alice),
            body
        )
        .0,
        200
    );
    let private = "/api/me/v1/global-search?q=needle&kind=collections";
    assert_eq!(
        http(address, "GET", private, Some(&alice), "").1["groups"]["collections"]["total"],
        1
    );
    assert_eq!(
        http(address, "GET", private, Some(&bob), "").1["groups"]["collections"]["total"],
        0
    );
    let next = http(
        address,
        "GET",
        &format!("{route}&offset=1&kind=tracks"),
        Some(&alice),
        "",
    )
    .1;
    assert_eq!(next["groups"]["tracks"]["offset"], 1);
    server.abort();
}

#[test]
fn browse_search_accepts_a_saved_rule_and_returns_literal_collection_choices() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let title = &catalog.tracks[0].title;
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let search = |query: &str, kind: &str| {
        http(
            address,
            "GET",
            &format!("/api/me/v1/global-search?q={}&kind={kind}", encoded(query)),
            Some(&alice),
            "",
        )
    };
    let rule = r#"browse-v1:{"mode":"alphabet","years":[1969,2026],"alphabet":[20,20],"includeUnknownYear":true,"query":"","view":"albums"}"#;
    let (status, page, _) = search(rule, "albums");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["collection_expressions"]["albums"], rule);
    assert!(page["groups"]["albums"].is_object());
    assert_eq!(search("browse-v1:{broken", "albums").0, 400);
    let (_, literal, _) = search(title, "all");
    for kind in ["all", "albums", "artists", "tracks"] {
        let expression = literal["collection_expressions"][kind].as_str().unwrap();
        let parsed = aede_core::query::parse(expression).unwrap();
        let mut data = aede_core::user::UserData::default();
        data.save_collection("alice", kind, expression, 1).unwrap();
        let evaluated = aede_core::query::run(
            &parsed,
            &aede_core::query::Context::new(&catalog, &data, "alice"),
        );
        if kind == "tracks" {
            assert_eq!(
                evaluated.len(),
                literal["groups"]["tracks"]["total"].as_u64().unwrap() as usize
            );
        }
        let (status, projected, _) = search(expression, "tracks");
        assert_eq!(status, 200, "{projected}");
        assert_eq!(projected["groups"]["tracks"]["total"], evaluated.len());
    }
    server.abort();
}
