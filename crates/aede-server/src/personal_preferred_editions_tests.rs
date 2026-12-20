use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{encoded, start_server, test_runtime};

#[test]
fn conflicting_imported_preferences_keep_the_choice_document_available_for_repair() {
    let catalog = Catalog {
        releases: (0..2)
            .map(|id| aede_core::model::Release {
                id,
                folder: format!("/music/edition-{id}"),
                release_group_id: Some(0),
                ..Default::default()
            })
            .collect(),
        release_groups: vec![aede_core::model::ReleaseGroup {
            id: 0,
            mbid: "group".into(),
            release_ids: vec![0, 1],
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut data = UserData::default();
    let refs: Vec<_> = (0..2)
        .map(|id| EntityRef::of(&catalog, EntityKind::Release, id).unwrap())
        .collect();
    for reference in &refs {
        data.entry("alice", reference, 1).preferred_edition = true;
    }
    assert!(preferred_editions::selected(&catalog, &data, "alice", &refs[0]).is_err());
    let result = document(&catalog, &data, "alice", &refs[0]).unwrap();
    assert_eq!(result["items"].as_array().unwrap().len(), 2);
    assert_eq!(result["conflict"], true);
    assert!(result["preferred"].is_null());
    for choice in [Some(&refs[1]), None] {
        preferred_editions::choose(&catalog, &mut data, "alice", &refs[0], choice, 2).unwrap();
        let repaired = document(&catalog, &data, "alice", &refs[0]).unwrap();
        assert_eq!(repaired["conflict"], false);
        assert_eq!(
            repaired["preferred"],
            json!(choice.map(EntityRef::to_token))
        );
    }
}

#[tokio::test]
async fn preferred_album_playback_is_private_and_never_replaces_exact_exports_or_tracks() {
    let fixture = Fixture::new();
    let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
    let mut catalog = fixture.0.catalog.read().await.clone().unwrap();
    catalog.roots = vec![fixture.0.data_dir.to_string_lossy().into_owned()];
    catalog.releases[0].folder = fixture
        .0
        .data_dir
        .join("edition-a")
        .to_string_lossy()
        .into_owned();
    let mut edition = catalog.releases[0].clone();
    edition.id = 1;
    edition.folder = "/music/edition-b".into();
    edition.track_ids = vec![1];
    catalog.releases.push(edition);
    catalog.release_groups[0].release_ids.push(1);
    let mut other = catalog.releases[0].clone();
    other.id = 2;
    other.folder = "/music/unrelated".into();
    other.release_group_id = None;
    other.track_ids.clear();
    catalog.releases.push(other);
    let mut file = catalog.files[0].clone();
    file.id = 1;
    let second = fixture.0.data_dir.join("second.wav");
    std::fs::copy(installed.path, &second).unwrap();
    file.path = second.to_string_lossy().into_owned();
    catalog.files.push(file);
    let mut track = catalog.tracks[0].clone();
    track.id = 1;
    track.file_id = 1;
    track.release_id = Some(1);
    catalog.tracks.push(track);
    catalog.recordings[0].track_ids.push(1);
    let refs: Vec<_> = (0..3)
        .map(|id| {
            EntityRef::of(&catalog, EntityKind::Release, id)
                .unwrap()
                .to_token()
        })
        .collect();
    let tracks: Vec<_> = (0..2)
        .map(|id| {
            EntityRef::of(&catalog, EntityKind::Track, id)
                .unwrap()
                .to_token()
        })
        .collect();
    aede_core::store::save_catalog_only(
        &catalog,
        &aede_core::store::catalog_path(&fixture.0.data_dir),
    )
    .unwrap();
    *fixture.0.catalog.write().await = Some(catalog);
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let alice = login(address, "alice");
        let bob = login(address, "bob");
        let auditor = login(address, "auditor");
        let route = format!("/api/me/v1/preferred-edition?ref={}", encoded(&refs[0]));
        let compare = format!(
            "/api/v1/presentation/edition-comparison?ref={}&edition=",
            encoded(&refs[0])
        );
        let pair = format!("{compare}{}", encoded(&refs[1]));
        assert_eq!(http(address, "GET", &pair, None, "").0, 401);
        let (status, compared, _) = http(address, "GET", &pair, Some(&alice), "");
        assert_eq!(status, 200, "{compared}");
        assert_eq!(compared["editions"][0]["reference"], refs[0]);
        assert_eq!(compared["editions"][1]["reference"], refs[1]);
        assert_eq!(http(address, "GET", &pair, Some(&alice), "{}").0, 400);
        for rejected in [&refs[0], &refs[2]] {
            let path = format!("{compare}{}", encoded(rejected));
            assert_eq!(http(address, "GET", &path, Some(&alice), "").0, 400);
        }
        let patch = json!({"preferred":refs[1]}).to_string();
        assert_eq!(http(address, "GET", &route, None, "").0, 401);
        assert_eq!(http(address, "PUT", &route, Some(&auditor), &patch).0, 403);
        for bad in [
            "{}",
            "{\"preferred\":false}",
            &json!({"preferred":refs[2]}).to_string(),
            "{\"preferred\":null,\"owner\":\"bob\"}",
        ] {
            assert_eq!(
                http(address, "PUT", &route, Some(&alice), bad).0,
                400,
                "{bad}"
            );
        }
        let (status, saved, headers) = http(address, "PUT", &route, Some(&alice), &patch);
        assert_eq!(status, 200, "{saved}");
        assert!(headers.contains("no-store"));
        assert_eq!(saved["preferred"], refs[1]);
        assert_eq!(saved["items"].as_array().unwrap().len(), 2);
        assert!(http(address, "GET", &route, Some(&bob), "").1["preferred"].is_null());
        for (session, expected) in [(&alice, &refs[1]), (&bob, &refs[0])] {
            let (status, page, _) = http(
                address,
                "GET",
                "/api/v1/presentation/albums?separate_editions=false&limit=1",
                Some(session),
                "",
            );
            assert_eq!(status, 200, "{page}");
            assert_eq!(page["total"], 2);
            assert_eq!(page["items"][0]["reference"], *expected);
        }
        let all = http(
            address,
            "GET",
            "/api/v1/presentation/albums?separate_editions=true",
            Some(&alice),
            "",
        );
        assert_eq!(all.0, 200, "{}", all.1);
        assert_eq!(all.1["total"], 3);

        let map = http(
            address,
            "GET",
            "/api/me/v1/preferred-edition-covers",
            Some(&alice),
            "",
        );
        assert_eq!(map.0, 200, "{}", map.1);
        assert_eq!(
            map.1["items"],
            json!([{"reference":refs[0], "preferred":refs[1]}])
        );
        assert_eq!(
            http(
                address,
                "GET",
                "/api/me/v1/preferred-edition-covers",
                Some(&bob),
                ""
            )
            .1["items"],
            json!([])
        );
        let exact = format!("/api/me/v1/presentation/playback?ref={}", encoded(&refs[0]));
        let preferred = format!("{exact}&preferred=true");
        assert_eq!(
            http(address, "GET", &preferred, Some(&alice), "").1["items"][0]["reference"],
            tracks[1]
        );
        assert_eq!(
            http(address, "GET", &preferred, Some(&bob), "").1["items"][0]["reference"],
            tracks[0]
        );
        assert_eq!(
            http(address, "GET", &exact, Some(&alice), "").1["items"][0]["reference"],
            tracks[0]
        );
        let explicit = format!("{exact}&track={}", encoded(&tracks[0]));
        assert_eq!(
            http(address, "GET", &explicit, Some(&alice), "").1["items"][0]["reference"],
            tracks[0]
        );
        assert_eq!(
            http(
                address,
                "GET",
                &(explicit + "&preferred=true"),
                Some(&alice),
                ""
            )
            .0,
            400
        );
        let m3u = json!({"name":"Exact edition", "release":refs[0]}).to_string();
        assert_eq!(
            http(address, "POST", "/api/me/v1/m3u", Some(&alice), &m3u).0,
            200
        );
        let exported = http(
            address,
            "POST",
            "/api/me/v1/exports/plan",
            Some(&alice),
            &json!({"references":[tracks[0]],"omit_hidden":true}).to_string(),
        );
        assert_eq!(exported.0, 200, "{}", exported.1);
        assert_eq!(exported.1["items"][0]["reference"], tracks[0]);
        let hidden = format!("/api/me/v1/annotation?ref={}", encoded(&tracks[1]));
        assert_eq!(
            http(
                address,
                "PUT",
                &hidden,
                Some(&alice),
                "{\"album_hidden\":true}"
            )
            .0,
            200
        );
        assert_eq!(
            http(address, "GET", &preferred, Some(&alice), "").1["items"],
            json!([])
        );
        assert_eq!(
            http(address, "PUT", &route, Some(&alice), "{\"preferred\":null}").0,
            200
        );
        assert_eq!(
            http(address, "GET", &preferred, Some(&alice), "").1["items"][0]["reference"],
            tracks[0]
        );
    })
    .await
    .unwrap();
    server.abort();
}

#[test]
fn preferred_covers_use_sqlite_without_hydrating_the_full_graph() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let path = store::catalog_path(&state.data_dir);
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let mut edition = catalog.releases[0].clone();
    edition.id = 1;
    edition.folder = "/music/edition-b".into();
    edition.track_ids.clear();
    catalog.releases.push(edition);
    catalog.release_groups[0].release_ids.push(1);
    let original = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let preferred = EntityRef::of(&catalog, EntityKind::Release, 1).unwrap();
    let accounts = fixture.accounts();
    let owner = &accounts.find("alice").unwrap().id;
    let mut data = UserData::default();
    preferred_editions::choose(&catalog, &mut data, owner, &original, Some(&preferred), 1).unwrap();
    let mut publication;
    {
        let _writer = StoreLock::try_acquire(&state.data_dir).unwrap();
        store::save_catalog_only(&catalog, &path).unwrap();
        user::save(&data, &user::user_path(&state.data_dir)).unwrap();
        publication = crate::runtime::storage_stamp(&path);
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    runtime.block_on(crate::runtime::refresh_catalog(
        &path,
        state,
        &mut publication,
        &mut None,
    ));
    assert!(state.catalog.blocking_read().is_none());
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let route = "/api/me/v1/preferred-edition-covers";
    let (status, empty, _) = http(address, "GET", route, Some(&bob), "");
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["items"], json!([]));
    assert!(state.catalog.blocking_read().is_none());
    let (status, covers, _) = http(address, "GET", route, Some(&alice), "");
    assert_eq!(status, 200, "{covers}");
    assert_eq!(
        covers["items"],
        json!([{"reference":original.to_token(),"preferred":preferred.to_token()}])
    );
    assert!(state.catalog.blocking_read().is_none());

    let compare = format!(
        "/api/me/v1/preferred-edition?ref={}",
        encoded(&original.to_token())
    );
    let _reader = StoreLock::try_read(&state.data_dir).unwrap();
    let (status, choice, _) = http(address, "GET", &compare, Some(&alice), "");
    assert_eq!(status, 200, "{choice}");
    assert_eq!(choice["preferred"], preferred.to_token());
    server.abort();
}
