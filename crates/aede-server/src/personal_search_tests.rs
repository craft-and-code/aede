use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
use serde_json::json;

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
