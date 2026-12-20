use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use std::io::{Read, Write};

#[test]
fn m2_boundaries_audit_original_rechecks_an_uncheck_during_source_preparation() {
    use axum::response::IntoResponse;
    use std::{future::Future, time::Duration};

    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
        {
            let mut held = fixture.0.catalog.write().await;
            let catalog = held.as_mut().unwrap();
            catalog.roots = vec![fixture.0.data_dir.to_string_lossy().into_owned()];
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        }
        let accounts = fixture.accounts();
        let alice = accounts.find("alice").unwrap();
        let (principal, _) = auth::start_session(&fixture.0, &accounts, alice).unwrap();
        let track = EntityRef::parse_token(&installed.reference).unwrap();
        let mut data = user::UserData::default();
        data.entry(&accounts.find("bob").unwrap().id, &track, 1)
            .note = Some("Retained note".into());
        let user_path = user::user_path(&fixture.0.data_dir);
        user::save(&data, &user_path).unwrap();
        let mut request = Request::builder()
            .body(axum::body::Body::from(
                json!({"references":[installed.reference],"omit_hidden":true}).to_string(),
            ))
            .unwrap();
        request.extensions_mut().insert(principal.clone());
        let Json(preview) = plan(State(fixture.0.clone()), request).await.unwrap();
        let stamp = preview["items"][0]["stamp"].as_str().unwrap();
        let request = |omit_hidden: bool| {
            let mut request = Request::builder()
                .uri(format!(
                    "/api/me/v1/exports/original?ref={}&stamp={}&omit_hidden={omit_hidden}",
                    crate::test_support::encoded(&installed.reference),
                    crate::test_support::encoded(stamp)
                ))
                .body(axum::body::Body::empty())
                .unwrap();
            request.extensions_mut().insert(principal.clone());
            request
        };
        let expected = std::fs::read(&installed.path).unwrap();
        let available = original(State(fixture.0.clone()), request(true))
            .await
            .unwrap();
        assert_eq!(available.status(), StatusCode::OK);
        assert_eq!(
            axum::body::to_bytes(available.into_body(), 1_000_000)
                .await
                .unwrap()
                .as_ref(),
            expected
        );

        let catalog = fixture.0.catalog.write().await;
        let mut pending = Box::pin(original(State(fixture.0.clone()), request(true)));
        // A held sole worker makes each poll stop at its next blocking operation.
        // Complete the initial omission check, then the transport authorization check.
        for _ in 0..2 {
            let (release, occupied) = tokio::time::timeout(
                Duration::from_secs(5),
                crate::test_support::hold_blocking_worker(),
            )
            .await
            .unwrap();
            std::future::poll_fn(|context| {
                assert!(pending.as_mut().poll(context).is_pending());
                std::task::Poll::Ready(())
            })
            .await;
            let completed = tokio::task::spawn_blocking(|| ());
            drop(release);
            tokio::time::timeout(Duration::from_secs(5), occupied)
                .await
                .unwrap()
                .unwrap();
            tokio::time::timeout(Duration::from_secs(5), completed)
                .await
                .unwrap()
                .unwrap();
        }
        // The next operation resolves the source and waits for the retained graph guard.
        let (release, occupied) = tokio::time::timeout(
            Duration::from_secs(5),
            crate::test_support::hold_blocking_worker(),
        )
        .await
        .unwrap();
        std::future::poll_fn(|context| {
            assert!(pending.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        {
            let _guard =
                aede_core::store_lock::StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
            data.entry(&alice.id, &track, 2).album_hidden = true;
            user::save(&data, &user_path).unwrap();
        }
        let protected = [
            store::catalog_path(&fixture.0.data_dir),
            user_path,
            aede_core::sources::sources_path(&fixture.0.data_dir),
            aede_core::accounts::accounts_path(&fixture.0.data_dir),
        ];
        let after_edit = protected.each_ref().map(|path| std::fs::read(path).ok());
        drop(release);
        tokio::time::timeout(Duration::from_secs(5), occupied)
            .await
            .unwrap()
            .unwrap();
        drop(catalog);
        let changed = tokio::time::timeout(Duration::from_secs(5), pending)
            .await
            .unwrap();
        let (status, published) = match changed {
            Ok(response) => {
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 1_000_000)
                    .await
                    .unwrap();
                (status, Some(bytes.len()))
            }
            Err(error) => (error.into_response().status(), None),
        };
        let legacy = original(State(fixture.0.clone()), request(false))
            .await
            .unwrap();
        assert_eq!(legacy.status(), StatusCode::OK);
        assert_eq!(
            axum::body::to_bytes(legacy.into_body(), 1_000_000)
                .await
                .unwrap()
                .as_ref(),
            expected
        );
        assert_eq!(
            protected.each_ref().map(|path| std::fs::read(path).ok()),
            after_edit
        );
        assert_eq!(std::fs::read(&installed.path).unwrap(), expected);
        assert_eq!(
            status,
            StatusCode::CONFLICT,
            "unchecked original returned {status} with {published:?} bytes"
        );
        assert!(published.is_none());
    });
}

#[tokio::test]
async fn opted_in_export_plans_omit_unchecked_tracks_and_recheck_before_original_download() {
    check_export_visibility(false).await;
}

#[tokio::test]
async fn cold_sqlite_export_plans_keep_explicit_and_filtered_selections_available() {
    check_export_visibility(true).await;
}

async fn check_export_visibility(sqlite: bool) {
    let fixture = Fixture::new();
    crate::playback_test_support::install_wav(&fixture, 400).await;
    let mut catalog = fixture.0.catalog.read().await.clone().unwrap();
    catalog.roots = vec![fixture.0.data_dir.to_str().unwrap().into()];
    let mut file = catalog.files[0].clone();
    file.id = 1;
    file.path = fixture
        .0
        .data_dir
        .join("second.wav")
        .to_str()
        .unwrap()
        .into();
    std::fs::copy(&catalog.files[0].path, &file.path).unwrap();
    let metadata = std::fs::metadata(&file.path).unwrap();
    file.mtime = aede_core::clock::mtime_seconds(&metadata);
    catalog.file_mtime_subseconds.insert(
        file.path.clone(),
        aede_core::clock::mtime_subseconds(&metadata),
    );
    let mut track = catalog.tracks[0].clone();
    track.id = 1;
    track.file_id = 1;
    catalog.files.push(file);
    catalog.tracks.push(track);
    catalog.releases[0].track_ids.push(1);
    catalog.recordings[0].track_ids.push(1);
    let first = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let second = EntityRef::of(&catalog, EntityKind::Track, 1).unwrap();
    store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    *fixture.0.catalog.write().await = Some(catalog);
    let accounts = fixture.accounts();
    let alice_id = accounts.find("alice").unwrap().id.clone();
    let bob_id = accounts.find("bob").unwrap().id.clone();
    let mut data = user::UserData::default();
    data.entry(&alice_id, &first, 1).album_hidden = true;
    data.entry(&bob_id, &second, 1).album_hidden = true;
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
    let directory = fixture.0.data_dir.clone();
    if sqlite {
        let legacy = store::catalog_path(&directory);
        let mut publication = runtime::storage_stamp(&legacy);
        *fixture.0.loaded_stamp.write().await = publication;
        assert!(store::sqlite::migrate(&directory).unwrap());
        runtime::refresh_catalog(&legacy, &fixture.0, &mut publication, &mut None).await;
        assert!(fixture.0.catalog.read().await.is_none());
    }
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let alice = login(address, "alice");
        let bob = login(address, "bob");
        let reader = aede_core::store_lock::StoreLock::try_read(&directory).unwrap();
        let refs = vec![first.to_token(), second.to_token()];
        for (token, wanted, omitted) in [(&alice, &refs[1], &refs[0]), (&bob, &refs[0], &refs[1])] {
            let body = json!({"references":refs,"omit_hidden":true,"format":"wav"}).to_string();
            let (status, value, _) = http(
                address,
                "POST",
                "/api/me/v1/exports/plan",
                Some(token),
                &body,
            );
            assert_eq!(status, 200, "{value}");
            assert_eq!(value["items"].as_array().unwrap().len(), 1);
            assert_eq!(value["items"][0]["reference"], *wanted);
            assert_eq!(value["omitted_references"], json!([omitted]));
        }
        // Legacy explicit-original clients keep their advertised response contract.
        let (status, legacy, _) = http(
            address,
            "POST",
            "/api/me/v1/exports/plan",
            Some(&alice),
            &json!({"references":refs}).to_string(),
        );
        assert_eq!(status, 200, "{legacy}");
        assert_eq!(legacy["items"].as_array().unwrap().len(), 2);
        let stamp = legacy["items"][1]["stamp"].as_str().unwrap();
        let visible_path = format!("/api/me/v1/exports/original?ref={}&stamp={}&omit_hidden=true", crate::test_support::encoded(&refs[1]), crate::test_support::encoded(stamp));
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
        write!(stream, "GET {visible_path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {alice}\r\nConnection: close\r\n\r\n").unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        assert!(bytes.starts_with(b"HTTP/1.1 200"));
        let body = bytes.windows(4).position(|part| part == b"\r\n\r\n").unwrap() + 4;
        assert_eq!(&bytes[body..], std::fs::read(&second.key).unwrap());
        drop(reader);
        data.entry(&alice_id, &second, 2).album_hidden = true;
        user::save(&data, &user::user_path(&directory)).unwrap();
        let path = format!(
            "/api/me/v1/exports/original?ref={}&stamp={}&omit_hidden=true",
            crate::test_support::encoded(&refs[1]),
            crate::test_support::encoded(stamp)
        );
        let (status, _, _) = http(address, "GET", &path, Some(&alice), "");
        assert_eq!(status, 409, "a preview cannot bypass a later uncheck");
        let (status, empty, _) = http(
            address,
            "POST",
            "/api/me/v1/exports/plan",
            Some(&alice),
            &json!({"references":refs,"omit_hidden":true}).to_string(),
        );
        assert_eq!(status, 200, "{empty}");
        assert_eq!(empty["items"], json!([]));
        assert_eq!(empty["omitted_references"], json!(refs));
    })
    .await
    .unwrap();
    if sqlite {
        assert!(fixture.0.catalog.read().await.is_none());
    }
    server.abort();
}
