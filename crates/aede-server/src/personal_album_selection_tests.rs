use super::*;

#[tokio::test]
async fn a_playback_selection_waiting_for_the_store_rechecks_its_owner_shutdown_and_deadline() {
    for ending in ["revoked", "shutdown", "busy", "corrupt"] {
        let fixture = crate::accounts_test_support::Fixture::new();
        let mut accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let reference = {
            let catalog = fixture.0.catalog.read().await;
            EntityRef::of(catalog.as_ref().unwrap(), EntityKind::Release, 0)
                .unwrap()
                .to_token()
        };
        let held = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
        let mut request = Request::builder()
            .uri("/api/me/v1/presentation/playback")
            .body(axum::body::Body::empty())
            .unwrap();
        request.extensions_mut().insert(principal);
        let mut pending = Box::pin(read(
            State(fixture.0.clone()),
            Ok(Query(SelectionQuery {
                reference,
                explicit: None,
                disc: None,
                preferred: false,
            })),
            request,
        ));
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut pending)
                .await
                .is_err()
        );
        let path = user::user_path(&fixture.0.data_dir);
        let result = if ending == "busy" {
            let result = tokio::time::timeout(Duration::from_secs(3), pending)
                .await
                .unwrap();
            drop(held);
            result
        } else {
            match ending {
                "revoked" => {
                    accounts.revoke("alice", 20).unwrap();
                    aede_core::accounts::save(
                        &accounts,
                        &aede_core::accounts::accounts_path(&fixture.0.data_dir),
                    )
                    .unwrap();
                }
                "shutdown" => {
                    fixture.0.shutdown.send(()).unwrap();
                }
                "corrupt" => {
                    std::fs::write(&path, b"retained malformed data").unwrap();
                }
                _ => unreachable!(),
            }
            drop(held);
            pending.await
        };
        let failure = result.unwrap_err();
        assert_eq!(
            failure.code,
            match ending {
                "revoked" => "unauthorized",
                "corrupt" => "user_unavailable",
                _ => "personal_busy",
            }
        );
        if ending == "corrupt" {
            assert_eq!(std::fs::read(path).unwrap(), b"retained malformed data");
        }
    }
}

#[tokio::test]
async fn an_explicit_play_waits_for_a_short_store_writer_before_resolving_its_selection() {
    let fixture = crate::accounts_test_support::Fixture::new();
    let accounts = fixture.accounts();
    let (principal, _) =
        auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
    let reference = {
        let catalog = fixture.0.catalog.read().await;
        EntityRef::of(catalog.as_ref().unwrap(), EntityKind::Release, 0)
            .unwrap()
            .to_token()
    };
    let held = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
    let mut request = Request::builder()
        .uri("/api/me/v1/presentation/playback")
        .body(axum::body::Body::empty())
        .unwrap();
    request.extensions_mut().insert(principal);
    let mut pending = Box::pin(read(
        State(fixture.0.clone()),
        Ok(Query(SelectionQuery {
            reference,
            explicit: None,
            disc: None,
            preferred: false,
        })),
        request,
    ));
    let early = tokio::time::timeout(Duration::from_millis(50), &mut pending).await;
    let waited = early.is_err();
    drop(held);
    let result = match early {
        Ok(result) => result,
        Err(_) => pending.await,
    };
    assert!(
        waited,
        "an explicit Play must not immediately refuse a short writer"
    );
    assert!(!result.unwrap().0["items"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn playback_selection_waits_for_short_preparation_bursts_and_cancels_its_waiter() {
    let fixture = crate::accounts_test_support::Fixture::new();
    let accounts = fixture.accounts();
    let (principal, _) =
        auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
    let album = {
        let catalog = fixture.0.catalog.read().await;
        EntityRef::of(catalog.as_ref().unwrap(), EntityKind::Release, 0)
            .unwrap()
            .to_token()
    };
    let capacity = fixture.0.playback_preparation_slots.available_permits();
    let held = fixture
        .0
        .playback_preparation_slots
        .clone()
        .acquire_many_owned(capacity.try_into().unwrap())
        .await
        .unwrap();
    let selection = || {
        let mut request = Request::builder()
            .uri("/api/me/v1/presentation/playback")
            .body(axum::body::Body::empty())
            .unwrap();
        request.extensions_mut().insert(principal.clone());
        read(
            State(fixture.0.clone()),
            Ok(Query(SelectionQuery {
                reference: album.clone(),
                explicit: None,
                disc: None,
                preferred: false,
            })),
            request,
        )
    };
    let mut cancelled = Box::pin(selection());
    std::future::poll_fn(|cx| {
        assert!(cancelled.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(cancelled);
    let mut next = Box::pin(selection());
    std::future::poll_fn(|cx| {
        assert!(next.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(held);
    let Json(result) = next.await.unwrap();
    assert!(!result["items"].as_array().unwrap().is_empty());
    assert_eq!(
        fixture.0.playback_preparation_slots.available_permits(),
        capacity
    );
}

#[tokio::test]
async fn queued_playback_selection_respects_revocation_shutdown_and_its_deadline() {
    for ending in ["revocation", "shutdown", "deadline"] {
        let fixture = crate::accounts_test_support::Fixture::new();
        let mut accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let album = {
            let catalog = fixture.0.catalog.read().await;
            EntityRef::of(catalog.as_ref().unwrap(), EntityKind::Release, 0)
                .unwrap()
                .to_token()
        };
        let capacity = fixture.0.playback_preparation_slots.available_permits();
        let held = fixture
            .0
            .playback_preparation_slots
            .clone()
            .acquire_many_owned(capacity.try_into().unwrap())
            .await
            .unwrap();
        let mut request = Request::builder()
            .uri("/api/me/v1/presentation/playback")
            .body(axum::body::Body::empty())
            .unwrap();
        request.extensions_mut().insert(principal);
        let mut pending = Box::pin(read(
            State(fixture.0.clone()),
            Ok(Query(SelectionQuery {
                reference: album,
                explicit: None,
                disc: None,
                preferred: false,
            })),
            request,
        ));
        std::future::poll_fn(|cx| {
            assert!(pending.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        match ending {
            "revocation" => {
                accounts.revoke("alice", 20).unwrap();
                aede_core::accounts::save(
                    &accounts,
                    &aede_core::accounts::accounts_path(&fixture.0.data_dir),
                )
                .unwrap();
                drop(held);
            }
            "shutdown" => {
                fixture.0.shutdown.send(()).unwrap();
                // Both the terminal signal and a permit are ready on resume.
                drop(held);
            }
            "deadline" => {}
            _ => unreachable!(),
        }
        let failure = tokio::time::timeout(Duration::from_secs(3), pending)
            .await
            .expect("playback selection admission must remain bounded")
            .unwrap_err();
        assert_eq!(
            failure.code,
            if ending == "revocation" {
                "unauthorized"
            } else {
                "personal_busy"
            }
        );
    }
}

#[test]
fn personal_album_expansion_keeps_positions_and_explicit_play_without_changing_public_rows() {
    let state = crate::test_support::sample_state();
    let catalog = state.catalog.blocking_read().clone().unwrap();
    let album = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    let track = EntityRef::of(
        &catalog,
        EntityKind::Track,
        catalog.releases[0].track_ids[0],
    )
    .unwrap();
    let mut data = UserData::default();
    data.entry("alice", &track, 1).album_hidden = true;
    let mut query = SelectionQuery {
        reference: album.clone(),
        explicit: None,
        disc: None,
        preferred: false,
    };
    let public = crate::presentation::playback_rows(&catalog, &album).unwrap();
    assert_eq!(
        rows(&catalog, &data, "alice", &query).unwrap().len(),
        public.len() - 1
    );
    assert_eq!(rows(&catalog, &data, "bob", &query).unwrap(), public);
    query.explicit = Some(track.to_token());
    assert_eq!(rows(&catalog, &data, "alice", &query).unwrap(), public);
    query.reference = track.to_token();
    query.explicit = None;
    assert_eq!(rows(&catalog, &data, "alice", &query).unwrap().len(), 1);
    query.reference = album;
    query.explicit = Some("track:/not-in-album.flac".into());
    assert!(rows(&catalog, &data, "alice", &query).is_err());
}

#[tokio::test]
async fn omissions_are_private_role_checked_and_do_not_rewrite_existing_playlists() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::encoded;
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.read().await.clone().unwrap();
    let album = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    let track = EntityRef::of(&catalog, EntityKind::Track, 0)
        .unwrap()
        .to_token();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let alice = login(address, "alice");
        let bob = login(address, "bob");
        let auditor = login(address, "auditor");
        let route = format!("/api/me/v1/annotation?ref={}", encoded(&track));
        let private = format!("/api/me/v1/presentation/playback?ref={}", encoded(&album));
        let album_annotation = format!("/api/me/v1/annotation?ref={}", encoded(&album));
        for (id, hidden) in [("0000000000000001",true), ("0000000000000002",true), ("0000000000000001",false)] {
            let patch = serde_json::json!({"video_exclusion":{"id":id,"hidden":hidden}}).to_string();
            assert_eq!(http(address,"PUT",&album_annotation,Some(&alice),&patch).0,200);
            assert_eq!(http(address,"PUT",&route,Some(&alice),&patch).0,400);
        }
        assert_eq!(http(address,"GET",&album_annotation,Some(&alice),"").1["annotation"]["excluded_videos"],serde_json::json!(["0000000000000002"]));
        assert!(http(address,"GET",&album_annotation,Some(&bob),"").1["annotation"].is_null());
        let original_list = serde_json::json!({"name":"Existing", "tracks":[track]}).to_string();
        let (status, list, _) = http(
            address,
            "POST",
            "/api/me/v1/m3u",
            Some(&alice),
            &original_list,
        );
        assert_eq!(status, 200, "{list}");
        assert_eq!(
            http(
                address,
                "PUT",
                &route,
                Some(&auditor),
                r#"{"album_hidden":true}"#
            )
            .0,
            403
        );
        assert_eq!(
            http(
                address,
                "PUT",
                &route,
                Some(&alice),
                r#"{"album_hidden":null}"#
            )
            .0,
            400
        );
        let (status, saved, _) = http(
            address,
            "PUT",
            &route,
            Some(&alice),
            r#"{"album_hidden":true}"#,
        );
        assert_eq!(status, 200, "{saved}");
        assert_eq!(saved["annotation"]["album_hidden"], true);
        assert_eq!(http(address, "GET", &private, None, "").0, 401);
        let (status, selected, headers) = http(address, "GET", &private, Some(&alice), "");
        assert_eq!(status, 200, "{selected}");
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("cache-control: no-store")
        );
        assert!(selected["items"].as_array().unwrap().is_empty());
        assert_eq!(
            http(address, "GET", &private, Some(&bob), "").1["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let explicit = format!("{private}&track={}", encoded(&track));
        assert_eq!(
            http(address, "GET", &explicit, Some(&alice), "").1["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let album_list = serde_json::json!({"name":"Omitted", "release":album}).to_string();
        assert_eq!(
            http(address, "POST", "/api/me/v1/m3u", Some(&alice), &album_list).0,
            400
        );
        assert_eq!(
            http(
                address,
                "POST",
                "/api/me/v1/m3u",
                Some(&alice),
                &original_list
            )
            .0,
            400
        );
        let list_route = format!("/api/me/v1/m3u/{}/playback", list["id"].as_str().unwrap());
        assert_eq!(
            http(address, "GET", &list_route, Some(&alice), "").1["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let album_annotation = format!("/api/me/v1/annotation?ref={}", encoded(&album));
        assert_eq!(
            http(
                address,
                "PUT",
                &album_annotation,
                Some(&alice),
                r#"{"album_hidden":true}"#
            )
            .0,
            400
        );
        assert_eq!(
            http(
                address,
                "PUT",
                &route,
                Some(&alice),
                r#"{"album_hidden":false}"#
            )
            .0,
            200
        );
        assert_eq!(
            http(address, "GET", &private, Some(&alice), "").1["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    })
    .await
    .unwrap();
    server.abort();
}

#[test]
fn selected_disc_keeps_album_positions_omissions_and_explicit_track_admission() {
    let state = crate::test_support::sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let mut file = catalog.files[0].clone();
    file.id = 1;
    file.path = "/music/album/02.flac".into();
    catalog.files.push(file);
    let mut track = catalog.tracks[0].clone();
    track.id = 1;
    track.file_id = 1;
    track.title = "Second disc".into();
    catalog.tracks.push(track);
    catalog.releases[0].track_ids.push(1);
    let ids = catalog.releases[0].track_ids.clone();
    assert!(ids.len() >= 2);
    for track in &mut catalog.tracks {
        if ids.contains(&track.id) {
            track.disc_no = Some(if track.id == ids[0] { 1 } else { 2 });
        }
    }
    let album = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    let first = EntityRef::of(&catalog, EntityKind::Track, ids[0])
        .unwrap()
        .to_token();
    let second = EntityRef::of(&catalog, EntityKind::Track, ids[1]).unwrap();
    let mut data = UserData::default();
    data.entry("alice", &second, 1).album_hidden = true;
    let mut query = SelectionQuery {
        reference: album.clone(),
        explicit: None,
        disc: Some(2),
        preferred: false,
    };
    let all = crate::presentation::playback_rows(&catalog, &album).unwrap();
    let selected = rows(&catalog, &data, "alice", &query).unwrap();
    assert!(
        selected
            .iter()
            .all(|row| row["reference"] != first && row["reference"] != second.to_token())
    );
    assert_eq!(rows(&catalog, &data, "bob", &query).unwrap(), all[1..]);
    query.explicit = Some(second.to_token());
    assert_eq!(rows(&catalog, &data, "alice", &query).unwrap(), all[1..]);
    query.explicit = Some(first.clone());
    assert!(rows(&catalog, &data, "alice", &query).is_err());
    query.explicit = None;
    query.disc = Some(999);
    assert!(rows(&catalog, &data, "alice", &query).is_err());
    query.reference = first;
    query.disc = Some(1);
    assert!(rows(&catalog, &data, "alice", &query).is_err());
}
