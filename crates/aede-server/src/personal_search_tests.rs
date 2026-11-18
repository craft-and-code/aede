use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
use serde_json::json;

#[test]
fn private_annotations_and_unfiltered_personal_search_keep_sqlite_cold() {
    use aede_core::store_lock::StoreLock;

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let accounts = fixture.accounts();
    let alice_id = &accounts.find("alice").unwrap().id;
    let bob_id = &accounts.find("bob").unwrap().id;
    let (track, release, title) = {
        let mut current = state.catalog.blocking_write();
        let catalog = current.as_mut().unwrap();
        catalog.releases[0].year = Some(2004);
        let properties = &mut catalog.files[0].properties;
        properties.container = "flac".into();
        properties.codec = "flac".into();
        properties.sample_rate = Some(44_100);
        properties.bit_depth = Some(16);
        store::save_catalog_only(catalog, &store::catalog_path(&state.data_dir)).unwrap();
        (
            EntityRef::of(catalog, EntityKind::Track, 0).unwrap(),
            EntityRef::of(catalog, EntityKind::Release, 0).unwrap(),
            catalog.tracks[0].title.clone(),
        )
    };
    let mut data = UserData::default();
    data.entry(alice_id, &track, 10).rating = Some(4);
    data.entry(alice_id, &track, 10).loved = true;
    data.entry(alice_id, &release, 20)
        .tags
        .insert("mine".into());
    data.entry(bob_id, &track, 20).rating = Some(1);
    data.entry(
        alice_id,
        &EntityRef::new(EntityKind::Track, "/missing.flac"),
        30,
    )
    .loved = true;
    let legacy = store::catalog_path(&state.data_dir);
    let mut publication = runtime::storage_stamp(&legacy);
    *state.loaded_stamp.blocking_write() = publication;
    {
        let _writer = StoreLock::try_acquire(&state.data_dir).unwrap();
        user::save(&data, &user::user_path(&state.data_dir)).unwrap();
        store::sqlite::migrate(&state.data_dir).unwrap();
    }
    runtime.block_on(runtime::refresh_catalog(
        &legacy,
        state,
        &mut publication,
        &mut None,
    ));
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let _shared_reader = StoreLock::try_read(&state.data_dir).unwrap();
    let list = "/api/me/v1/annotations?limit=1&offset=1";
    let (status, page, _) = http(address, "GET", list, Some(&alice), "");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"][0]["reference"], track.to_token());
    assert_eq!(page["items"][0]["catalogue_title"], title);
    assert!(state.catalog.blocking_read().is_none());
    let (_, first, _) = http(
        address,
        "GET",
        "/api/me/v1/annotations?limit=1",
        Some(&alice),
        "",
    );
    let revision = first["annotation_revision"].as_str().unwrap();
    assert_eq!(page["annotation_revision"], revision);
    let (_, empty, _) = http(address, "GET", list, Some(&bob), "");
    assert_eq!(empty["total"], 1);
    assert_eq!(empty["items"], json!([]));
    assert_ne!(empty["annotation_revision"], revision);
    for expression in ["track.loved:true", "rating:>=4 rating:<=5"] {
        let route = format!(
            "/api/me/v1/search?expression={}&sort=annotation_created-",
            crate::test_support::encoded(expression)
        );
        let (status, page, _) = http(address, "GET", &route, Some(&alice), "");
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["total"], 1);
        assert_eq!(page["items"][0]["reference"], track.to_token());
        assert_eq!(page["items"][0]["album"]["year"], 2004);
        assert_eq!(
            page["items"][0]["audio_format"],
            json!({"container":"flac","codec":"flac","sample_rate":44100,"bit_depth":16})
        );
        let (_, empty, _) = http(address, "GET", &route, Some(&bob), "");
        assert_eq!(empty["total"], 0);
    }
    assert!(state.catalog.blocking_read().is_none());
    server.abort();
}

#[test]
fn private_track_sort_applies_before_paging_and_preserves_annotation_dates() {
    use aede_core::model::{AudioFile, Recording, Track};

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let mut catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    catalog.tracks[0].title = "Étoile".into();
    catalog.recordings[0].title = "Étoile".into();
    for (id, title) in [(1, "Aurore"), (2, "Zénith")] {
        catalog.files.push(AudioFile {
            id,
            path: format!("/music/album/{id}.flac"),
            ..Default::default()
        });
        catalog.tracks.push(Track {
            id,
            file_id: id,
            recording_id: id,
            title: title.into(),
            ..Default::default()
        });
        catalog.recordings.push(Recording {
            id,
            title: title.into(),
            track_ids: vec![id],
            ..Default::default()
        });
    }
    store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    let owner = fixture.accounts().find("alice").unwrap().id.clone();
    let mut data = UserData::default();
    for (id, date) in [(0, 10), (1, 30), (2, 20)] {
        let reference = EntityRef::of(&catalog, EntityKind::Track, id).unwrap();
        data.entry(&owner, &reference, date).loved = true;
    }
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();

    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    for (sort, titles) in [
        ("title", ["Aurore", "Étoile", "Zénith"]),
        ("title-", ["Zénith", "Étoile", "Aurore"]),
        ("annotation_created", ["Étoile", "Zénith", "Aurore"]),
        ("annotation_created-", ["Aurore", "Zénith", "Étoile"]),
    ] {
        for (offset, title) in titles.into_iter().enumerate() {
            let route = format!(
                "/api/me/v1/search?expression=track.loved:true&sort={sort}&limit=1&offset={offset}"
            );
            let (status, page, _) = http(address, "GET", &route, Some(&alice), "");
            assert_eq!(status, 200, "{page}");
            assert_eq!(page["total"], 3);
            assert_eq!(page["items"][0]["title"], title);
        }
    }
    let (_, annotations, _) = http(address, "GET", "/api/me/v1/annotations", Some(&alice), "");
    assert!(
        annotations["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| { item["catalogue_title"] == "Étoile" && item["created_at"] == 10 })
    );
    let bob = login(address, "bob");
    let route = "/api/me/v1/search?expression=track.loved:true&sort=annotation_created";
    assert_eq!(http(address, "GET", route, Some(&bob), "").1["total"], 0);
    let invalid = "/api/me/v1/search?expression=*&sort=year";
    assert_eq!(http(address, "GET", invalid, Some(&alice), "").0, 400);
    server.abort();
}

#[test]
fn excluded_track_search_is_private_paged_and_reversible() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let token = EntityRef::of(&catalog, EntityKind::Track, 0)
        .unwrap()
        .to_token();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let target = format!(
        "/api/me/v1/annotation?ref={}",
        crate::test_support::encoded(&token)
    );
    let route = "/api/me/v1/search?expression=track.album_hidden:true&limit=1";
    assert_eq!(http(address, "GET", route, None, "").0, 401);
    assert_eq!(
        http(
            address,
            "PUT",
            &target,
            Some(&alice),
            r#"{"album_hidden":true}"#
        )
        .0,
        200
    );
    let (status, page, headers) = http(address, "GET", route, Some(&alice), "");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], 1);
    assert_eq!(page["items"][0]["reference"], token);
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("cache-control: no-store")
    );
    let (_, next, _) = http(
        address,
        "GET",
        &format!("{route}&offset=1"),
        Some(&alice),
        "",
    );
    assert_eq!(next["total"], 1);
    assert!(next["items"].as_array().unwrap().is_empty());
    assert_eq!(http(address, "GET", route, Some(&bob), "").1["total"], 0);
    assert_eq!(
        http(
            address,
            "GET",
            "/api/v1/query?q=track.album_hidden:true",
            Some(&alice),
            ""
        )
        .0,
        400
    );
    let status = http(address, "GET", "/api/v1/status", Some(&alice), "").1;
    assert!(
        status["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == "album_track_visibility_query")
    );
    assert_eq!(
        http(
            address,
            "PUT",
            &target,
            Some(&alice),
            r#"{"album_hidden":false}"#
        )
        .0,
        200
    );
    assert_eq!(http(address, "GET", route, Some(&alice), "").1["total"], 0);
    server.abort();
}

#[test]
fn advanced_search_retains_owner_scope_and_refuses_unknown_fields() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let token = EntityRef::of(&catalog, EntityKind::Track, 0)
        .unwrap()
        .to_token();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let target = format!(
        "/api/me/v1/annotation?ref={}",
        crate::test_support::encoded(&token)
    );
    assert_eq!(
        http(
            address,
            "PUT",
            &target,
            Some(&alice),
            r#"{"rating":4,"loved":true}"#
        )
        .0,
        200
    );
    let route = "/api/me/v1/search?expression=loved%20rating:4&limit=50";
    let (status, answer, _) = http(address, "GET", route, Some(&alice), "");
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["total"], 1);
    assert_eq!(answer["items"][0]["reference"], token);
    assert_eq!(http(address, "GET", route, Some(&bob), "").1["total"], 0);
    assert_eq!(http(address, "GET", route, Some(&auditor), "").0, 200);
    assert_eq!(http(address, "GET", route, None, "").0, 401);
    assert_eq!(
        http(
            address,
            "GET",
            "/api/me/v1/search?expression=bitdepth:NaN",
            Some(&alice),
            ""
        )
        .0,
        400
    );
    assert_eq!(
        http(
            address,
            "GET",
            "/api/me/v1/search?expression=loved&owner=bob",
            Some(&alice),
            ""
        )
        .0,
        400
    );
    server.abort();
}

#[test]
fn track_browse_reverses_before_paging_and_saves_only_individual_owner_membership() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (first, last) = {
        let mut guard = fixture.0.catalog.blocking_write();
        let catalog = guard.as_mut().unwrap();
        catalog.releases[0].year = Some(1995);
        let mut file = catalog.files[0].clone();
        file.id = 1;
        file.path = "/music/album/02.flac".into();
        catalog.files.push(file);
        let mut track = catalog.tracks[0].clone();
        track.id = 1;
        track.file_id = 1;
        track.title = "Zed".into();
        catalog.tracks.push(track);
        catalog.releases[0].track_ids.push(1);
        catalog.recordings[0].track_ids.push(1);
        store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        (
            EntityRef::of(catalog, EntityKind::Track, 0)
                .unwrap()
                .to_token(),
            EntityRef::of(catalog, EntityKind::Track, 1)
                .unwrap()
                .to_token(),
        )
    };
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let mut filter = json!({"view":"tracks","mode":"years","years":[1990,2000],"alphabet":[0,26],"includeUnknownYear":false,"query":"","reverse":true});
    let mut expression = format!("browse-v1:{filter}");
    let route = format!(
        "/api/me/v1/search?limit=1&expression={}",
        crate::test_support::encoded(&expression)
    );
    let (status, result, _) = http(address, "GET", &route, Some(&alice), "");
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["total"], 2);
    assert_eq!(result["items"][0]["reference"], last);
    filter["query"] = json!("Hells Bells");
    expression = format!("browse-v1:{filter}");
    let body = json!({"expression":expression,"create_only":true}).to_string();
    assert_eq!(
        http(
            address,
            "PUT",
            "/api/me/v1/collection?name=Selected",
            Some(&alice),
            &body
        )
        .0,
        200
    );
    let route = format!(
        "/api/me/v1/search?expression={}",
        crate::test_support::encoded(&expression)
    );
    let result = http(address, "GET", &route, Some(&alice), "").1;
    assert_eq!(result["total"], 1);
    assert_eq!(result["items"][0]["reference"], first);
    assert_eq!(
        http(address, "GET", "/api/me/v1/collections", Some(&bob), "").1["total"],
        0
    );
    server.abort();
}
