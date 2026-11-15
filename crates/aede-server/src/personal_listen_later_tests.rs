use crate::{
    accounts_test_support::{Fixture, http, login},
    runtime, store,
    test_support::{start_server, test_runtime},
};
use aede_core::{
    listen_later,
    model::EntityKind,
    store_lock::StoreLock,
    user::{self, EntityRef, UserData},
};

#[test]
fn clear_retires_only_the_current_owners_pending_list_without_a_catalogue() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let accounts = fixture.accounts();
    let alice_id = &accounts.find("alice").unwrap().id;
    let bob_id = &accounts.find("bob").unwrap().id;
    let mut data = UserData::default();
    {
        let guard = fixture.0.catalog.try_read().unwrap();
        let catalog = guard.as_ref().unwrap();
        let track = EntityRef::of(catalog, EntityKind::Track, catalog.tracks[0].id).unwrap();
        let release = EntityRef::of(catalog, EntityKind::Release, catalog.releases[0].id).unwrap();
        for (owner, target) in [(alice_id, &track), (alice_id, &release), (bob_id, &release)] {
            listen_later::set(catalog, &mut data, owner, target, true, 2_000_000_000).unwrap();
        }
        data.listen_later.completed.push(listen_later::Completion {
            owner: alice_id.clone(),
            reference: track.to_token(),
            revision: data.listen_later.entries[0].tracks[0].revision.clone(),
            at: 1,
        });
    }
    let directory = &fixture.0.data_dir;
    let path = user::user_path(directory);
    user::save(&data, &path).unwrap();
    std::fs::remove_file(store::catalog_path(directory)).unwrap();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let auditor = login(address, "auditor");
    let route = "/api/me/v1/listen-later";
    let clear = r#"{"clear":true}"#;
    assert_eq!(http(address, "POST", route, None, clear).0, 401);
    assert_eq!(http(address, "POST", route, Some(&auditor), clear).0, 403);
    for invalid in [r#"{"clear":false}"#, r#"{"clear":true,"selected":false}"#] {
        assert_eq!(http(address, "POST", route, Some(&alice), invalid).0, 400);
    }
    assert_eq!(
        user::load(&path).unwrap().unwrap().listen_later,
        data.listen_later
    );
    for _ in 0..2 {
        let (status, result, _) = http(address, "POST", route, Some(&alice), clear);
        assert_eq!(status, 200, "{result}");
        assert_eq!(
            result,
            serde_json::json!({"version":1,"items":[],"artists":[]})
        );
    }
    let saved = user::load(&path).unwrap().unwrap();
    assert_eq!(saved.listen_later.entries, data.listen_later.entries[2..]);
    assert_eq!(saved.listen_later.completed, data.listen_later.completed);
    server.abort();
}

#[test]
fn collection_favourite_can_be_changed_without_loading_a_catalogue() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let accounts = fixture.accounts();
    let owner = &accounts.find("alice").unwrap().id;
    let mut data = UserData::default();
    data.save_collection(owner, "Evening", "played:>=0", 7)
        .unwrap();
    let id = data.collections[0].id.clone();
    let directory = &fixture.0.data_dir;
    user::save(&data, &user::user_path(directory)).unwrap();
    // A catalogue can be temporarily unavailable while private definitions remain intact.
    std::fs::remove_file(store::catalog_path(directory)).unwrap();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let path = format!("/api/me/v1/collection?id={id}");
    assert_eq!(
        http(address, "PATCH", &path, Some(&bob), r#"{"favourite":true}"#).0,
        404
    );
    let (status, result, _) = http(
        address,
        "PATCH",
        &path,
        Some(&alice),
        r#"{"favourite":true}"#,
    );
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["favourite"], true);
    assert_eq!(
        http(address, "GET", &path, Some(&alice), "").1["favourite"],
        true
    );
    server.abort();
}

#[test]
fn collection_actions_use_exact_members_and_stay_private() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let (status, collection, _) = http(
        address,
        "PUT",
        "/api/me/v1/collection?name=Sunday",
        Some(&alice),
        r#"{"expression":"played:>=0"}"#,
    );
    assert_eq!(status, 200, "{collection}");
    let id = collection["id"].as_str().unwrap();
    let path = format!("/api/me/v1/collection?id={id}");
    let favourites = "/api/me/v1/collections?favourites=true";
    let (status, updated, _) = http(
        address,
        "PATCH",
        &path,
        Some(&alice),
        r#"{"favourite":true}"#,
    );
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["favourite"], true);
    assert_eq!(
        http(address, "GET", favourites, Some(&bob), "").1["total"],
        0
    );
    let (_, listed, _) = http(address, "GET", favourites, Some(&alice), "");
    assert_eq!(listed["total"], 1);
    assert_eq!(listed["items"][0]["listen_later"], false);
    let change = |selected| {
        serde_json::json!({
            "collection_id": id,
            "revision": collection["revision"],
            "selected": selected,
        })
        .to_string()
    };
    let route = "/api/me/v1/listen-later";
    assert_eq!(
        http(address, "POST", route, Some(&bob), &change(true)).0,
        404
    );
    let (status, saved, _) = http(address, "POST", route, Some(&alice), &change(true));
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["items"].as_array().unwrap().len(), 1);
    assert!(
        saved["items"][0]["reference"]
            .as_str()
            .unwrap()
            .starts_with("track:")
    );
    let (_, listed, _) = http(address, "GET", favourites, Some(&alice), "");
    assert_eq!(listed["items"][0]["listen_later"], true);
    let (status, removed, _) = http(address, "POST", route, Some(&alice), &change(false));
    assert_eq!(status, 200, "{removed}");
    assert_eq!(removed["items"], serde_json::json!([]));
    server.abort();
}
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

#[test]
fn cold_sqlite_private_reads_keep_the_catalogue_unloaded_even_with_pending_albums() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let directory = &fixture.0.data_dir;
    let legacy = store::catalog_path(directory);
    let mut publication = runtime::storage_stamp(&legacy);
    *fixture.0.loaded_stamp.blocking_write() = publication;
    let accounts = fixture.accounts();
    let alice = &accounts.find("alice").unwrap().id;
    let bob = &accounts.find("bob").unwrap().id;
    let auditor = &accounts.find("auditor").unwrap().id;
    let (track, release) = {
        let mut data = UserData::default();
        let graph = fixture.0.catalog.blocking_read();
        let graph = graph.as_ref().unwrap();
        let track = EntityRef::of(graph, EntityKind::Track, graph.tracks[0].id).unwrap();
        let release = EntityRef::of(graph, EntityKind::Release, graph.releases[0].id).unwrap();
        listen_later::set(graph, &mut data, bob, &track, true, 1).unwrap();
        listen_later::set(graph, &mut data, auditor, &release, true, 1).unwrap();
        data.save_collection(alice, "Saved", "title ~= song", 1)
            .unwrap();
        let _writer = StoreLock::try_acquire(directory).unwrap();
        user::save(&data, &user::user_path(directory)).unwrap();
        store::sqlite::migrate(directory).unwrap();
        (track, release)
    };
    runtime.block_on(runtime::refresh_catalog(
        &legacy,
        &fixture.0,
        &mut publication,
        &mut None,
    ));
    assert!(fixture.0.catalog.blocking_read().is_none());
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let (status, empty, _) = http(address, "GET", "/api/me/v1/listen-later", Some(&alice), "");
    assert_eq!(status, 200, "{empty}");
    assert_eq!(
        empty,
        serde_json::json!({"version":1,"items":[],"artists":[]})
    );
    assert!(
        fixture.0.catalog.blocking_read().is_none(),
        "another owner's selection hydrated the graph"
    );
    let definition = "/api/me/v1/collection?name=Saved";
    let (status, saved, _) = http(address, "GET", definition, Some(&alice), "");
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["name"], "Saved");
    assert_eq!(http(address, "GET", definition, Some(&bob), "").0, 404);
    assert!(
        fixture.0.catalog.blocking_read().is_none(),
        "a collection definition hydrated the graph"
    );
    let (status, queued, _) = http(address, "GET", "/api/me/v1/listen-later", Some(&bob), "");
    assert_eq!(status, 200, "{queued}");
    assert_eq!(queued["items"][0]["reference"], track.to_token());
    assert_eq!(queued["items"][0]["release"], release.to_token());
    assert!(
        fixture.0.catalog.blocking_read().is_none(),
        "a track-only queue hydrated the graph"
    );
    let (status, albums, _) = http(
        address,
        "GET",
        "/api/me/v1/listen-later",
        Some(&auditor),
        "",
    );
    assert_eq!(status, 200, "{albums}");
    assert_eq!(albums["items"][0]["reference"], release.to_token());
    assert!(albums["items"][0].get("release").is_none());
    assert_eq!(albums["artists"][0]["selected"], true);
    assert!(
        fixture.0.catalog.blocking_read().is_none(),
        "a pending album hydrated the graph"
    );
    server.abort();
}
