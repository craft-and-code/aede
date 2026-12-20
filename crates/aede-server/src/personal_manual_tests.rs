use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{encoded, start_server, test_runtime};
use serde_json::json;

#[test]
fn explicit_manual_membership_and_album_lookup_survive_unreadable_sources() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let (release, track) = {
        let held = state.catalog.blocking_read();
        let catalog = held.as_ref().unwrap();
        (
            EntityRef::of(catalog, EntityKind::Release, 0)
                .unwrap()
                .to_token(),
            EntityRef::of(catalog, EntityKind::Track, 0)
                .unwrap()
                .to_token(),
        )
    };
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let alice = login(address, "alice");
    let (status, manual, _) = http(
        address,
        "PUT",
        "/api/me/v1/collection?name=Manual",
        Some(&alice),
        r#"{"kind":"manual"}"#,
    );
    assert_eq!(status, 200, "{manual}");
    let (status, smart, _) = http(
        address,
        "PUT",
        "/api/me/v1/collection?name=Smart",
        Some(&alice),
        r#"{"expression":"played:>=0"}"#,
    );
    assert_eq!(status, 200, "{smart}");
    let sources = aede_core::sources::sources_path(&state.data_dir);
    std::fs::write(&sources, b"unreadable sources").unwrap();
    let id = manual["id"].as_str().unwrap();
    let path = format!("/api/me/v1/collection?id={id}");
    let add = json!({"action":"add", "revision":manual["revision"], "references":[track]});
    let (status, added, _) = http(address, "PATCH", &path, Some(&alice), &add.to_string());
    assert_eq!(status, 200, "{added}");
    let albums = format!("/api/me/v1/collection/albums?id={id}");
    let (status, projection, _) = http(address, "GET", &albums, Some(&alice), "");
    assert_eq!(status, 200, "{projection}");
    assert_eq!(projection["items"], json!([release]));

    let search = format!(
        "/api/me/v1/search?collection_id={id}&revision={}",
        added["revision"].as_str().unwrap()
    );
    let (status, playback, _) = http(address, "GET", &search, Some(&alice), "");
    assert_eq!(status, 200, "{playback}");
    assert_eq!(playback["total"], 1);
    assert_eq!(playback["items"][0]["reference"], track);

    // The following smart rule is outside this page and must not read its sources.
    let list = "/api/me/v1/collections?limit=1";
    let (status, manual_page, _) = http(address, "GET", list, Some(&alice), "");
    assert_eq!(status, 200, "{manual_page}");
    assert_eq!(manual_page["total"], 2);
    assert_eq!(manual_page["items"][0]["id"], id);
    assert_eq!(manual_page["items"][0]["track_count"], 1);
    assert_eq!(manual_page["items"][0]["release_refs"], json!([release]));
    let (status, smart_page, _) = http(
        address,
        "GET",
        &format!("{list}&offset=1"),
        Some(&alice),
        "",
    );
    assert_eq!(status, 500, "{smart_page}");
    assert_eq!(smart_page["error"]["code"], "sources_unavailable");

    let remove = json!({"action":"remove", "revision":added["revision"], "references":[track]});
    let (status, removed, _) = http(address, "PATCH", &path, Some(&alice), &remove.to_string());
    assert_eq!(status, 200, "{removed}");
    assert_eq!(removed["member_count"], 0);

    let smart_path = format!("/api/me/v1/collection?id={}", smart["id"].as_str().unwrap());
    let freeze = json!({"action":"freeze", "revision":smart["revision"]});
    let (status, reply, _) = http(
        address,
        "PATCH",
        &smart_path,
        Some(&alice),
        &freeze.to_string(),
    );
    assert_eq!(status, 500, "{reply}");
    assert_eq!(reply["error"]["code"], "sources_unavailable");
    assert_eq!(std::fs::read(&sources).unwrap(), b"unreadable sources");
    server.abort();
}

#[test]
fn collection_radio_pages_remain_private_when_the_catalogue_is_unavailable() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let track = {
        let held = state.catalog.blocking_read();
        EntityRef::of(held.as_ref().unwrap(), EntityKind::Track, 0)
            .unwrap()
            .to_token()
    };
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let (status, manual, _) = http(
        address,
        "PUT",
        "/api/me/v1/collection?name=WithRadio",
        Some(&alice),
        r#"{"kind":"manual"}"#,
    );
    assert_eq!(status, 200, "{manual}");
    let id = manual["id"].as_str().unwrap();
    let station = json!({"uuid":"12345678-1234-4234-8234-123456789abc","name":"Example Radio","country":"France","tags":"rock","codec":"MP3","bitrate":128});
    let edit = json!({"action":"add","revision":manual["revision"],"references":[track],"radios":[station]});
    let (status, added, _) = http(
        address,
        "PATCH",
        &format!("/api/me/v1/collection?id={id}"),
        Some(&alice),
        &edit.to_string(),
    );
    assert_eq!(status, 200, "{added}");
    {
        let _writer = StoreLock::try_acquire(&state.data_dir).unwrap();
        let path = store::catalog_path(&state.data_dir);
        std::fs::write(path, b"unreadable catalogue").unwrap();
        *state.catalog.blocking_write() = None;
    }
    let route = format!("/api/me/v1/collection/members?id={id}&kind=radio&limit=1");
    let (status, page, _) = http(address, "GET", &route, Some(&alice), "");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], 1);
    assert_eq!(page["revision"], added["revision"]);
    assert_eq!(page["items"][0]["radio"], station);
    assert_eq!(http(address, "GET", &route, Some(&bob), "").0, 404);
    let (status, next, _) = http(
        address,
        "GET",
        &format!("{route}&offset=1"),
        Some(&alice),
        "",
    );
    assert_eq!(status, 200, "{next}");
    assert_eq!(next["total"], 1);
    assert_eq!(next["items"], json!([]));
    assert!(state.catalog.blocking_read().is_none());
    server.abort();
}

#[test]
fn sqlite_collection_reads_keep_the_catalogue_cold_and_the_owner_private() {
    use crate::{runtime, store};
    use aede_core::{collections::ManualCollection, store_lock::StoreLock};

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let accounts = fixture.accounts();
    let owner = &accounts.find("alice").unwrap().id;
    let (track, release) = {
        let graph = state.catalog.blocking_read();
        let catalog = graph.as_ref().unwrap();
        (
            EntityRef::of(catalog, EntityKind::Track, 0).unwrap(),
            EntityRef::of(catalog, EntityKind::Release, 0).unwrap(),
        )
    };
    let mut data = UserData::default();
    let manual = ManualCollection {
        tracks: BTreeSet::from([
            track.clone(),
            EntityRef::new(EntityKind::Track, "zzz-missing"),
        ]),
        ..Default::default()
    };
    data.save_collection(owner, "Exact", &manual.encode().unwrap(), 7)
        .unwrap();
    data.save_collection(owner, "Dynamic", "played:>=0", 8)
        .unwrap();
    data.collections
        .iter_mut()
        .find(|row| row.name == "Dynamic")
        .unwrap()
        .favourite = true;
    let id = &data.collection(owner, "Exact").unwrap().id;
    let path = store::catalog_path(&state.data_dir);
    let mut publication = runtime::storage_stamp(&path);
    *state.loaded_stamp.blocking_write() = publication;
    {
        let _lock = StoreLock::try_acquire(&state.data_dir).unwrap();
        user::save(&data, &user::user_path(&state.data_dir)).unwrap();
        store::sqlite::migrate(&state.data_dir).unwrap();
    }
    runtime.block_on(runtime::refresh_catalog(
        &path,
        state,
        &mut publication,
        &mut None,
    ));
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let _reader = StoreLock::try_read(&state.data_dir).unwrap();
    let directory = "/api/me/v1/collections?directory=true&limit=1";
    let (status, first, _) = http(address, "GET", directory, Some(&alice), "");
    assert_eq!(status, 200, "{first}");
    assert_eq!(first["total"], 2);
    assert_eq!(first["items"][0]["name"], "Dynamic");
    assert!(first["items"][0].get("expression").is_none());
    assert_eq!(
        http(address, "GET", directory, Some(&bob), "").1["total"],
        0
    );
    let favourites = "/api/me/v1/collections?favourites=true";
    for (account, filter, total) in [
        (&bob, "", 0),
        (&alice, "&kind=manual", 0),
        (&alice, "&offset=1", 1),
    ] {
        let (status, empty, _) = http(
            address,
            "GET",
            &format!("{favourites}{filter}"),
            Some(account),
            "",
        );
        assert_eq!(status, 200, "{empty}");
        assert_eq!(empty["total"], total);
        assert_eq!(empty["items"], json!([]));
        assert!(state.catalog.blocking_read().is_none(), "{filter}");
    }
    let members = format!("/api/me/v1/collection/members?id={id}&limit=1");
    let (status, first, _) = http(address, "GET", &members, Some(&alice), "");
    assert_eq!(status, 200, "{first}");
    assert_eq!(first["items"][0]["reference"], track.to_token());
    assert_eq!(first["items"][0]["release"], release.to_token());
    assert_eq!(first["total"], 2);
    let (_, missing, _) = http(
        address,
        "GET",
        &format!("{members}&offset=1"),
        Some(&alice),
        "",
    );
    assert_eq!(missing["items"][0]["available"], false);
    assert_eq!(http(address, "GET", &members, Some(&bob), "").0, 404);
    let albums = format!("/api/me/v1/collection/albums?id={id}");
    let (status, result, _) = http(address, "GET", &albums, Some(&alice), "");
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["items"], json!([release.to_token()]));
    assert_eq!(http(address, "GET", &albums, Some(&bob), "").0, 404);
    assert!(state.catalog.blocking_read().is_none());
    server.abort();
}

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
    for (kind, expected) in [("manual", &empty), ("smart", &restored)] {
        let path = format!("/api/me/v1/collections?kind={kind}&limit=1");
        let (status, filtered, _) = http(address, "GET", &path, Some(&alice), "");
        assert_eq!(status, 200, "{filtered}");
        assert_eq!(filtered["total"], 1);
        assert_eq!(filtered["items"][0]["id"], expected["id"]);
        assert_eq!(filtered["items"][0]["kind"], kind);
    }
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

#[test]
fn frozen_creation_and_rule_edits_are_atomic_revision_bound_and_reversible() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let total = fixture
        .0
        .catalog
        .blocking_read()
        .as_ref()
        .unwrap()
        .tracks
        .len();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let (status, frozen, _) = http(
        address,
        "PUT",
        "/api/me/v1/collection?name=Snapshot",
        Some(&alice),
        r#"{"expression":"played:>=0","freeze":true,"create_only":true}"#,
    );
    assert_eq!(status, 200, "{frozen}");
    assert_eq!(frozen["kind"], "manual");
    assert_eq!(frozen["member_count"], total);
    assert_eq!(frozen["can_restore_rule"], true);
    let id = frozen["id"].as_str().unwrap();
    let path = format!("/api/me/v1/collection?id={id}");
    let invalid =
        json!({"name":"Wrong","revision":frozen["revision"],"expression":"genre:Jazz"}).to_string();
    assert_eq!(http(address, "PATCH", &path, Some(&alice), &invalid).0, 400);
    assert_eq!(
        http(address, "GET", &path, Some(&alice), "").1["name"],
        "Snapshot"
    );
    let restore = json!({"action":"automatic","revision":frozen["revision"]}).to_string();
    let (_, smart, _) = http(address, "PATCH", &path, Some(&alice), &restore);
    let edit =
        json!({"name":"Changed","revision":smart["revision"],"expression":"loved"}).to_string();
    assert_eq!(http(address, "PATCH", &path, Some(&bob), &edit).0, 404);
    assert_eq!(http(address, "PATCH", &path, Some(&auditor), &edit).0, 403);
    let (status, changed, _) = http(address, "PATCH", &path, Some(&alice), &edit);
    assert_eq!(status, 200, "{changed}");
    assert_eq!(changed["id"], id);
    assert_eq!(changed["expression"], "loved");
    assert_eq!(changed["name"], "Changed");
    assert_eq!(changed["created_at"], frozen["created_at"]);
    assert_eq!(http(address, "PATCH", &path, Some(&alice), &edit).0, 409);
    let invalid =
        json!({"name":"Lost","revision":changed["revision"],"expression":"title:"}).to_string();
    assert_eq!(http(address, "PATCH", &path, Some(&alice), &invalid).0, 400);
    assert_eq!(
        http(address, "GET", &path, Some(&alice), "").1["name"],
        "Changed"
    );
    let (_, other, _) = http(
        address,
        "PUT",
        "/api/me/v1/collection?name=Taken",
        Some(&alice),
        r#"{"expression":"loved","create_only":true}"#,
    );
    assert!(other["id"].is_string());
    let collision =
        json!({"name":"Taken","revision":changed["revision"],"expression":"played:>=0"})
            .to_string();
    assert_eq!(
        http(address, "PATCH", &path, Some(&alice), &collision).0,
        409
    );
    assert_eq!(
        http(address, "GET", &path, Some(&alice), "").1["expression"],
        "loved"
    );
    let freeze = json!({"action":"freeze","revision":changed["revision"]}).to_string();
    let (status, refrozen, _) = http(address, "PATCH", &path, Some(&alice), &freeze);
    assert_eq!(status, 200, "{refrozen}");
    let rename = json!({"name":"Manual renamed","revision":refrozen["revision"]}).to_string();
    let (status, renamed, _) = http(address, "PATCH", &path, Some(&alice), &rename);
    assert_eq!(status, 200, "{renamed}");
    assert_eq!(renamed["kind"], "manual");
    assert_eq!(renamed["member_count"], refrozen["member_count"]);
    let stale = json!({"action":"automatic","revision":refrozen["revision"]}).to_string();
    assert_eq!(http(address, "PATCH", &path, Some(&alice), &stale).0, 409);
    let restore = json!({"action":"automatic","revision":renamed["revision"]}).to_string();
    let (status, final_rule, _) = http(address, "PATCH", &path, Some(&alice), &restore);
    assert_eq!(status, 200, "{final_rule}");
    assert_eq!(final_rule["expression"], "loved");
    assert_eq!(final_rule["name"], "Manual renamed");
    assert_eq!(final_rule["id"], id);
    let (_, empty, _) = http(
        address,
        "PUT",
        "/api/me/v1/collection?name=EmptySnapshot",
        Some(&alice),
        r#"{"expression":"title:=NoSuchTrack","freeze":true,"create_only":true}"#,
    );
    assert_eq!(empty["member_count"], 0);
    assert_eq!(
        http(
            address,
            "PUT",
            "/api/me/v1/collection?name=Invalid",
            Some(&alice),
            r#"{"expression":"title:","freeze":true,"create_only":true}"#
        )
        .0,
        400
    );
    assert_eq!(
        http(
            address,
            "GET",
            "/api/me/v1/collection?name=Invalid",
            Some(&alice),
            ""
        )
        .0,
        404
    );
    server.abort();
}

#[test]
fn frozen_creation_refuses_a_changed_expected_track_count_before_publishing() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let track = {
        let graph = fixture.0.catalog.blocking_read();
        let graph = graph.as_ref().unwrap();
        EntityRef::of(graph, EntityKind::Track, graph.tracks[0].id).unwrap()
    };
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let expression = format!("ref:=\"{}\" OR ref:=\"track:missing\"", track.to_token());
    let path = "/api/me/v1/collection?name=Exact";
    let input = |expected| {
        json!({"expression":expression,"freeze":true,"create_only":true,"expected_track_count":expected})
            .to_string()
    };
    let (status, error, _) = http(address, "PUT", path, Some(&alice), &input(2));
    assert_eq!(status, 409, "{error}");
    assert_eq!(http(address, "GET", path, Some(&alice), "").0, 404);
    let (status, frozen, _) = http(address, "PUT", path, Some(&alice), &input(1));
    assert_eq!(status, 200, "{frozen}");
    assert_eq!(frozen["kind"], "manual");
    assert_eq!(frozen["member_count"], 1);
    assert_eq!(
        http(
            address,
            "PUT",
            "/api/me/v1/collection?name=Smart",
            Some(&alice),
            r#"{"expression":"loved","expected_track_count":1}"#,
        )
        .0,
        400
    );
    assert!(
        http(address, "GET", "/api/v1/status", Some(&alice), "").1["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == "collection_freeze_count_v1")
    );
    server.abort();
}

#[test]
fn a_resolved_selection_is_one_bounded_atomic_manual_collection_edit() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let token = EntityRef::of(&catalog, EntityKind::Track, 0)
        .unwrap()
        .to_token();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let (_, empty, _) = http(
        address,
        "PUT",
        "/api/me/v1/collection?name=Snapshot",
        Some(&alice),
        r#"{"kind":"manual","create_only":true}"#,
    );
    let path = format!("/api/me/v1/collection?id={}", empty["id"].as_str().unwrap());
    let body =
        json!({"action":"add","revision":empty["revision"],"references":vec![token.clone();2048]})
            .to_string();
    assert!(body.len() > 16 * 1024);
    let (status, saved, _) = http(address, "PATCH", &path, Some(&alice), &body);
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["member_count"], 1);
    let too_many =
        json!({"action":"add","revision":saved["revision"],"references":vec![token;4097]})
            .to_string();
    assert_eq!(
        http(address, "PATCH", &path, Some(&alice), &too_many).0,
        400
    );
    assert_eq!(
        http(address, "GET", &path, Some(&alice), "").1["revision"],
        saved["revision"]
    );
    server.abort();
}

#[test]
fn manual_collection_radios_are_private_revision_bound_and_survive_store_reload() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let (_, empty, _) = http(
        address,
        "PUT",
        "/api/me/v1/collection?name=RadioSet",
        Some(&alice),
        r#"{"kind":"manual","create_only":true}"#,
    );
    let path = format!("/api/me/v1/collection?id={}", empty["id"].as_str().unwrap());
    let station = json!({"uuid":"12345678-1234-4234-8234-123456789abc","name":"Example Radio","country":"France","tags":"rock","codec":"MP3","bitrate":128});
    let catalog = fixture.0.catalog.blocking_read();
    let track = EntityRef::of(catalog.as_ref().unwrap(), EntityKind::Track, 0)
        .unwrap()
        .to_token();
    drop(catalog);
    let edit = json!({"action":"add","revision":empty["revision"],"references":[track],"radios":[station]}).to_string();
    assert_eq!(http(address, "PATCH", &path, Some(&bob), &edit).0, 404);
    let (status, updated, _) = http(address, "PATCH", &path, Some(&alice), &edit);
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["member_count"], 2);
    assert_eq!(updated["radio_count"], 1);
    assert_eq!(http(address, "PATCH", &path, Some(&alice), &edit).0, 409);
    let mut uppercase = station.clone();
    uppercase["uuid"] = json!(station["uuid"].as_str().unwrap().to_ascii_uppercase());
    let duplicate =
        json!({"action":"add","revision":updated["revision"],"radios":[uppercase]}).to_string();
    let (status, repeated, _) = http(address, "PATCH", &path, Some(&alice), &duplicate);
    assert_eq!(status, 200, "{repeated}");
    assert_eq!(repeated["member_count"], 2);
    assert_eq!(repeated["radio_count"], 1);
    assert_eq!(repeated["revision"], updated["revision"]);
    let members = format!(
        "/api/me/v1/collection/members?id={}&limit=50",
        empty["id"].as_str().unwrap()
    );
    let (status, page, _) = http(address, "GET", &members, Some(&alice), "");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["items"][1]["radio"], station);
    assert!(page["items"][0]["release"].as_str().is_some());
    assert_eq!(page["total"], 2);
    let radio_page = http(
        address,
        "GET",
        &format!("{members}&kind=radio"),
        Some(&alice),
        "",
    )
    .1;
    assert_eq!(radio_page["total"], 1);
    assert_eq!(radio_page["items"][0]["radio"], station);
    assert_eq!(http(address, "GET", &members, Some(&bob), "").0, 404);
    let saved = user::load(&user::user_path(&fixture.0.data_dir))
        .unwrap()
        .unwrap();
    assert_eq!(
        aede_core::collections::ManualCollection::decode(
            &saved
                .collections
                .iter()
                .find(|row| row.id == empty["id"].as_str().unwrap())
                .unwrap()
                .expression
        )
        .unwrap()
        .radios
        .len(),
        1
    );
    let remove =
        json!({"action":"remove","revision":updated["revision"],"radios":[station]}).to_string();
    let removed = http(address, "PATCH", &path, Some(&alice), &remove).1;
    assert_eq!(removed["member_count"], 1);
    let add = json!({"action":"add","revision":removed["revision"],"radios":[station]}).to_string();
    let again = http(address, "PATCH", &path, Some(&alice), &add).1;
    assert_eq!(again["member_count"], 2);
    let remove_all=json!({"action":"remove","revision":again["revision"],"references":[track],"radios":[station]}).to_string();
    let (status, removed, _) = http(address, "PATCH", &path, Some(&alice), &remove_all);
    assert_eq!(status, 200, "{removed}");
    assert_eq!(removed["member_count"], 0);
    let mut current = removed;
    for snapshot in [true, false] {
        let add =
            json!({"action":"add","revision":current["revision"],"radios":[station]}).to_string();
        let (status, added, _) = http(address, "PATCH", &path, Some(&alice), &add);
        assert_eq!(status, 200, "{added}");
        assert_eq!(added["member_count"], 1);
        let mut removal = json!({"action":"remove","revision":added["revision"]});
        if snapshot {
            removal["radios"] = json!([uppercase]);
        } else {
            removal["references"] =
                json!([format!("radio:{}", uppercase["uuid"].as_str().unwrap())]);
        }
        let (status, removed, _) =
            http(address, "PATCH", &path, Some(&alice), &removal.to_string());
        assert_eq!(status, 200, "{removed}");
        assert_eq!(removed["member_count"], 0, "snapshot selector={snapshot}");
        current = removed;
    }

    let mut legacy = aede_core::collections::ManualCollection::default();
    let lower: aede_core::collections::CollectionRadio =
        serde_json::from_value(station.clone()).unwrap();
    let mut upper: aede_core::collections::CollectionRadio =
        serde_json::from_value(uppercase.clone()).unwrap();
    upper.name = "Other retained snapshot".into();
    legacy.radios.insert(lower.uuid.clone(), lower);
    legacy.radios.insert(upper.uuid.clone(), upper);
    let legacy_expression = legacy.encode().unwrap();
    let user_path = user::user_path(&fixture.0.data_dir);
    for snapshot in [true, false] {
        {
            let _lock = aede_core::store_lock::StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
            let mut data = user::load(&user_path).unwrap().unwrap();
            let row = data
                .collections
                .iter_mut()
                .find(|row| row.id == empty["id"].as_str().unwrap())
                .unwrap();
            row.expression = legacy_expression.clone();
            user::save(&data, &user_path).unwrap();
        }
        let (status, retained, _) = http(address, "GET", &path, Some(&alice), "");
        assert_eq!(status, 200, "{retained}");
        assert_eq!(retained["member_count"], 2);
        let before = std::fs::read(&user_path).unwrap();
        let add =
            json!({"action":"add","revision":retained["revision"],"radios":[station]}).to_string();
        assert_eq!(http(address, "PATCH", &path, Some(&alice), &add).0, 400);
        assert_eq!(std::fs::read(&user_path).unwrap(), before);
        let mut removal = json!({"action":"remove","revision":retained["revision"]});
        if snapshot {
            removal["radios"] = json!([uppercase]);
        } else {
            removal["references"] =
                json!([format!("radio:{}", uppercase["uuid"].as_str().unwrap())]);
        }
        let (status, removed, _) =
            http(address, "PATCH", &path, Some(&alice), &removal.to_string());
        assert_eq!(status, 200, "{removed}");
        assert_eq!(
            removed["member_count"], 0,
            "legacy snapshot selector={snapshot}"
        );
    }
    server.abort();
}
