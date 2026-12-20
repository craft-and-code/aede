use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
use aede_core::{model::EntityKind, user::EntityRef};

#[test]
fn history_reset_works_even_with_an_unreadable_catalogue() {
    use crate::store;
    use aede_core::user::{self, Play, UserData};

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let accounts = fixture.accounts();
    let alice = &accounts.find("alice").unwrap().id;
    let bob = &accounts.find("bob").unwrap().id;
    let track = {
        let held = state.catalog.blocking_read();
        EntityRef::of(held.as_ref().unwrap(), EntityKind::Track, 0).unwrap()
    };
    let mut data = UserData::default();
    for owner in [alice, bob] {
        data.record_play(Play {
            position_ms: None,
            owner: owner.to_owned(),
            track: track.clone(),
            at: 1,
            ms_played: 100,
            completed: false,
        });
    }
    data.entry(alice, &track, 1).note = Some("Keep this note".into());
    let path = user::user_path(&state.data_dir);
    user::save(&data, &path).unwrap();
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let token = login(address, "alice");
    let catalog = store::catalog_path(&state.data_dir);
    let damaged = b"unreadable catalogue";
    std::fs::write(&catalog, damaged).unwrap();
    let (status, reply, _) = http(
        address,
        "DELETE",
        "/api/me/v1/history",
        Some(&token),
        r#"{"confirm":true}"#,
    );
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply, serde_json::json!({"events":1,"counters":1}));
    let saved = user::load(&path).unwrap().unwrap();
    assert_eq!(saved.play_count(alice, &track), 0);
    assert_eq!(saved.play_count(bob, &track), 1);
    assert_eq!(
        saved.find(alice, &track).unwrap().note.as_deref(),
        Some("Keep this note")
    );
    assert_eq!(std::fs::read(catalog).unwrap(), damaged);
    server.abort();
}

#[test]
fn sqlite_completed_only_does_not_hydrate_the_catalogue_and_is_owner_private() {
    use crate::{runtime, store};
    use aede_core::{
        store_lock::StoreLock,
        user::{self, Play, UserData},
    };

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let accounts = fixture.accounts();
    let owner = &accounts.find("alice").unwrap().id;
    let (album, data) = {
        let shared = state.catalog.blocking_read();
        let catalog = shared.as_ref().unwrap();
        let album = EntityRef::of(catalog, EntityKind::Release, 0)
            .unwrap()
            .to_token();
        let mut data = UserData::default();
        for track in &catalog.tracks {
            let track = EntityRef::of(catalog, EntityKind::Track, track.id).unwrap();
            data.record_play(Play {
                owner: owner.clone(),
                track,
                at: 100,
                ms_played: 1000,
                position_ms: Some(1000),
                completed: true,
            });
        }
        (album, data)
    };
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
    let path = "/api/me/v1/album-listening?completed_only=true";
    let (status, page, _) = http(address, "GET", path, Some(&alice), "");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], 1);
    assert_eq!(
        page["items"],
        serde_json::json!([{ "reference": album, "completed": true }])
    );
    let (status, empty, _) = http(address, "GET", path, Some(&bob), "");
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["items"], serde_json::json!([]));
    assert!(state.catalog.blocking_read().is_none());
    server.abort();
}

#[test]
fn completion_pages_are_owner_private_and_require_all_catalogued_tracks() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let tracks = {
        let guard = fixture.0.catalog.try_read().unwrap();
        let catalog = guard.as_ref().unwrap();
        catalog
            .tracks
            .iter()
            .map(|track| {
                EntityRef::of(catalog, EntityKind::Track, track.id)
                    .unwrap()
                    .to_token()
            })
            .collect::<Vec<_>>()
    };
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let route = "/api/me/v1/album-listening?limit=200";
    let (status, initial, _) = http(address, "GET", route, Some(&alice), "");
    assert_eq!(status, 200, "{initial}");
    assert!(initial["total"].as_u64().unwrap() > 0);
    assert!(
        initial["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["completed"] == false)
    );
    for track in &tracks {
        let body = serde_json::json!({"track":track,"ms_played":1000,"completed":true}).to_string();
        assert_eq!(
            http(address, "POST", "/api/me/v1/history", Some(&alice), &body).0,
            201
        );
    }
    let (_, finished, _) = http(address, "GET", route, Some(&alice), "");
    assert!(
        finished["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["completed"] == true)
    );
    for token in [&bob, &auditor] {
        let (status, rows, _) = http(address, "GET", route, Some(token), "");
        assert_eq!(status, 200);
        assert!(
            rows["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["completed"] == false)
        );
    }
    assert_eq!(http(address, "GET", route, None, "").0, 401);
    assert_eq!(
        http(
            address,
            "GET",
            "/api/me/v1/album-listening?owner=bob",
            Some(&alice),
            ""
        )
        .0,
        400
    );
    assert_eq!(http(address, "GET", route, Some(&alice), "{}").0, 400);
    assert_eq!(
        http(
            address,
            "POST",
            "/api/me/v1/album-listening",
            Some(&alice),
            "{}"
        )
        .0,
        405
    );
    assert_eq!(
        http(
            address,
            "DELETE",
            "/api/me/v1/history",
            Some(&alice),
            r#"{"confirm":true}"#
        )
        .0,
        200
    );
    let (_, reset, _) = http(address, "GET", route, Some(&alice), "");
    assert!(
        reset["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["completed"] == false)
    );
    server.abort();
}
