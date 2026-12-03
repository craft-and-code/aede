use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{encoded, start_server, test_runtime};
use serde_json::json;

#[test]
fn m2_surface_audit_query_editor_needs_no_catalogue_or_personal_store_snapshot() {
    use aede_core::{conclusions, parental, sources, store, store_lock::StoreLock, user};

    let runtime = test_runtime();
    let expression = "genre:Jazz AND album.rating:>=4";
    let inspected = aede_core::query::editor::inspect(expression).unwrap();
    let compiled = aede_core::query::editor::compile(&inspected["document"]).unwrap();
    let mut failures = Vec::new();
    for phase in ["before scan", "cold SQLite and unreadable unrelated stores"] {
        let fixture = Fixture::new();
        let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
        let sessions = [
            ("administrator", login(address, "operator")),
            ("user", login(address, "alice")),
            ("auditor", login(address, "auditor")),
        ];
        if phase == "before scan" {
            std::fs::remove_file(store::catalog_path(&fixture.0.data_dir)).unwrap();
            *fixture.0.sqlite_scan.blocking_write() = None;
            *fixture.0.loaded_stamp.blocking_write() = None;
        } else {
            let scanned_at = fixture
                .0
                .catalog
                .blocking_read()
                .as_ref()
                .unwrap()
                .scanned_at;
            {
                let _guard = StoreLock::acquire(&fixture.0.data_dir).unwrap();
                assert!(store::sqlite::migrate(&fixture.0.data_dir).unwrap());
            }
            *fixture.0.sqlite_scan.blocking_write() = Some(scanned_at);
            *fixture.0.loaded_stamp.blocking_write() =
                crate::runtime::storage_stamp(&store::catalog_path(&fixture.0.data_dir));
            for path in [
                conclusions::conclusions_path(&fixture.0.data_dir),
                user::user_path(&fixture.0.data_dir),
                sources::sources_path(&fixture.0.data_dir),
            ] {
                std::fs::write(path, b"unreadable unrelated store").unwrap();
            }
        }
        *fixture.0.catalog.blocking_write() = None;
        let protected = [
            store::catalog_path(&fixture.0.data_dir),
            conclusions::conclusions_path(&fixture.0.data_dir),
            user::user_path(&fixture.0.data_dir),
            sources::sources_path(&fixture.0.data_dir),
            aede_core::accounts::accounts_path(&fixture.0.data_dir),
            parental::path(&fixture.0.data_dir),
        ];
        let before = protected.each_ref().map(|path| std::fs::read(path).ok());
        let path = "/api/me/v1/search/editor";
        assert_eq!(
            http(
                address,
                "POST",
                path,
                None,
                &json!({"expression":expression}).to_string()
            )
            .0,
            401
        );
        for (role, session) in &sessions {
            for (operation, input, expected) in [
                ("inspect", json!({"expression":expression}), &inspected),
                (
                    "compile",
                    json!({"document":inspected["document"]}),
                    &compiled,
                ),
            ] {
                let (status, reply, _) =
                    http(address, "POST", path, Some(session), &input.to_string());
                let hydrated = fixture.0.catalog.blocking_read().is_some();
                if status != 200 || &reply != expected || hydrated {
                    failures.push(format!(
                        "{phase}/{role}/{operation}: status={status}, canonical={}, hydrated={hydrated}, error={}",
                        &reply == expected, reply["error"]
                    ));
                }
                assert_eq!(
                    protected.each_ref().map(|path| std::fs::read(path).ok()),
                    before,
                    "{phase}/{role}/{operation}: codec changed a store"
                );
            }
        }
        server.abort();
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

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

#[test]
fn visual_musicbrainz_comparison_searches_exact_identity_through_the_private_endpoint() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let group = "abcdef01-2345-4678-9abc-abcdef012345";
    let upper = group.to_ascii_uppercase();
    runtime.block_on(async {
        let mut held = fixture.0.catalog.write().await;
        let catalog = held.as_mut().unwrap();
        catalog.release_groups[0].mbid = group.into();
        catalog.releases[0].release_group_mbid = Some(group.into());
        aede_core::store::save_catalog_only(
            catalog,
            &aede_core::store::catalog_path(&fixture.0.data_dir),
        )
        .unwrap();
    });
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let document = json!({
        "document": { "version": 1, "root": {
            "kind": "term", "field": "releasegroup", "operator": "mbid", "value": upper
        }}
    });
    let (status, reply, _) = http(
        address,
        "POST",
        "/api/me/v1/search/editor",
        Some(&alice),
        &document.to_string(),
    );
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["document"], document["document"]);
    let command = reply["expression"].as_str().unwrap();
    assert_eq!(command, format!(r#"releasegroup.mbid:="{upper}""#));

    for (expression, total) in [
        (command.to_string(), 1),
        (format!("releasegroup:{group}"), 0),
        ("releasegroup.mbid:=abcdef01".into(), 0),
        ("releasegroup:Back".into(), 1),
    ] {
        let path = format!(
            "/api/me/v1/search?expression={}&limit=1",
            encoded(&expression)
        );
        let (status, page, _) = http(address, "GET", &path, Some(&alice), "");
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["total"], total, "{expression}");
        if total == 1 {
            assert_eq!(page["items"][0]["title"], "Hells Bells");
        }
    }
    server.abort();
}
