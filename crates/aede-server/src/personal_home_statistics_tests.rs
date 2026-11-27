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
    let empty = http(address, "GET", route, Some(&bob), "").1;
    assert_eq!(empty["duration"]["recorded_native_ms"], 0);
    assert_eq!(empty["daily"][6]["native_ms"], 0);
    assert_eq!(empty["daily"][6]["native_visits"], 0);
    assert_eq!(empty["daily"][6]["coverage"], "complete");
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

#[test]
fn home_reads_during_another_catalogue_reader_but_refuses_an_exclusive_writer() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let directory = &fixture.0.data_dir;
    let legacy = store::catalog_path(directory);
    let mut publication = runtime::storage_stamp(&legacy);
    *fixture.0.loaded_stamp.blocking_write() = publication;
    {
        let _writer = StoreLock::try_acquire(directory).unwrap();
        store::sqlite::migrate(directory).unwrap();
    }
    runtime.block_on(runtime::refresh_catalog(
        &legacy,
        &fixture.0,
        &mut publication,
        &mut None,
    ));
    assert!(fixture.0.catalog.blocking_read().is_none());
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let route = "/api/me/v1/home-statistics";
    let lock = std::fs::File::open(fixture.0.data_dir.join(".aede.lock")).unwrap();
    lock.lock_shared().unwrap();
    let (status, answer, _) = http(address, "GET", route, Some(&alice), "");
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["top_tracks"], serde_json::json!([]));
    assert!(fixture.0.catalog.blocking_read().is_none());
    for path in [
        "/api/me/v1/preferences",
        "/api/me/v1/collections",
        "/api/me/v1/annotations",
        "/api/me/v1/missing",
        "/api/me/v1/listen-later",
    ] {
        let (status, answer, _) = http(address, "GET", path, Some(&alice), "");
        assert_eq!(status, 200, "{path}: {answer}");
    }
    assert!(fixture.0.catalog.blocking_read().is_some());
    lock.unlock().unwrap();
    let _writer = StoreLock::try_acquire(directory).unwrap();
    let (status, answer, _) = http(address, "GET", route, Some(&alice), "");
    assert_eq!(status, 409, "{answer}");
    assert_eq!(answer["error"]["code"], "store_busy");
    drop(_writer);

    // Replacing a publication with the same scan date must not pair an
    // older in-memory graph with the newly saved personal state.
    {
        let _writer = StoreLock::try_acquire(directory).unwrap();
        let mut graph = fixture.0.catalog.blocking_read().as_ref().unwrap().clone();
        graph.releases[0].title = "New on-disk edition title".into();
        store::save_catalog_only(&graph, &store::catalog_path(directory)).unwrap();
    }
    let (status, answer, _) = http(address, "GET", route, Some(&alice), "");
    assert_eq!(status, 503, "{answer}");
    assert_eq!(answer["error"]["code"], "catalog_reloading");
    runtime.block_on(runtime::refresh_catalog(
        &legacy,
        &fixture.0,
        &mut publication,
        &mut None,
    ));
    let (status, answer, _) = http(address, "GET", route, Some(&alice), "");
    assert_eq!(status, 200, "{answer}");
    server.abort();
}

#[test]
fn sqlite_home_keeps_blocked_artist_listening_out_of_rankings() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let directory = &state.data_dir;
    let alice = fixture.accounts().find("alice").unwrap().id.clone();
    let (track, artist) = {
        let shared = state.catalog.blocking_read();
        let catalog = shared.as_ref().unwrap();
        let release = catalog
            .release(catalog.tracks[0].release_id.unwrap())
            .unwrap();
        (
            EntityRef::of(catalog, EntityKind::Track, catalog.tracks[0].id).unwrap(),
            EntityRef::of(
                catalog,
                EntityKind::Artist,
                release.album_artist_id.unwrap(),
            )
            .unwrap()
            .to_token(),
        )
    };
    let mut data = UserData::default();
    data.record_play(Play {
        owner: alice.clone(),
        track,
        at: 100,
        ms_played: 1000,
        position_ms: Some(1000),
        completed: true,
    });
    user::save(&data, &user::user_path(directory)).unwrap();
    let mut policies = aede_core::parental::ParentalStore::default();
    policies
        .set_policy(
            &alice,
            serde_json::from_value(crate::parental_test_support::policy(vec![&artist])).unwrap(),
            0,
        )
        .unwrap();
    policies
        .save(&aede_core::parental::path(directory))
        .unwrap();
    let legacy = store::catalog_path(directory);
    let mut publication = runtime::storage_stamp(&legacy);
    *state.loaded_stamp.blocking_write() = publication;
    {
        let _writer = StoreLock::try_acquire(directory).unwrap();
        store::sqlite::migrate(directory).unwrap();
    }
    runtime.block_on(runtime::refresh_catalog(
        &legacy,
        state,
        &mut publication,
        &mut None,
    ));
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let token = login(address, "alice");
    let (status, answer, _) = http(
        address,
        "GET",
        "/api/me/v1/home-statistics",
        Some(&token),
        "",
    );
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["coverage"]["unresolved_track_visits"], 1);
    assert_eq!(answer["top_tracks"], serde_json::json!([]));
    assert_eq!(answer["top_artists"], serde_json::json!([]));
    server.abort();
}

#[tokio::test]
async fn queued_home_statistics_retire_on_shutdown() {
    use std::task::Poll;

    let fixture = Fixture::new();
    let state = fixture.0.clone();
    let accounts = fixture.accounts();
    let (principal, _) =
        auth::start_session(&state, &accounts, accounts.find("alice").unwrap()).unwrap();
    let all = state
        .inspection_slots
        .clone()
        .try_acquire_many_owned(u32::try_from(state.inspection_slots.available_permits()).unwrap())
        .unwrap();
    let mut request = Request::builder()
        .uri("/api/me/v1/home-statistics")
        .body(axum::body::Body::empty())
        .unwrap();
    request.extensions_mut().insert(principal);
    let mut reply = Box::pin(read(
        State(state.clone()),
        Ok(Query(Options::default())),
        request,
    ));
    assert!(std::future::poll_fn(|cx| Poll::Ready(reply.as_mut().poll(cx).is_pending())).await);
    state.shutdown.send(()).unwrap();
    let failure = reply.await.unwrap_err().into_response();
    assert_eq!(failure.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = axum::body::to_bytes(failure.into_body(), 8192)
        .await
        .unwrap();
    let answer: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(answer["error"]["code"], "personal_busy");
    drop(all);
}
