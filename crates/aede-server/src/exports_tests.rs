use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use axum::http::{Method, Request as HttpRequest};
use tower::ServiceExt;

#[test]
fn shutdown_during_export_admission_cannot_publish_original_audio() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
        let reference = EntityRef::parse_token(&installed.reference).unwrap();
        let source = {
            let catalog = fixture.0.catalog.read().await;
            playback_api::source_from_catalog(catalog.as_ref().unwrap(), &reference).unwrap()
        };
        let accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let mut request = Request::builder()
            .uri(format!(
                "/api/me/v1/exports/original?ref={}&stamp={}",
                crate::test_support::encoded(&installed.reference),
                crate::test_support::encoded(
                    &crate::subsonic::media::source_stamp(&source).unwrap()
                )
            ))
            .body(axum::body::Body::empty())
            .unwrap();
        request.extensions_mut().insert(principal);
        let _observer = fixture.0.shutdown.subscribe();
        let (release, worker) = crate::test_support::hold_blocking_worker().await;
        let mut transfer = Box::pin(original(State(fixture.0.clone()), request));
        std::future::poll_fn(|context| {
            assert!(transfer.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        fixture.0.shutdown.send(()).unwrap();
        drop(release);
        worker.await.unwrap();
        let published = match transfer.await {
            Ok(response) => Some(
                axum::body::to_bytes(response.into_body(), 1_000_000)
                    .await
                    .unwrap()
                    .len(),
            ),
            Err(_) => None,
        };
        assert!(
            published.is_none(),
            "export admitted audio after shutdown: {published:?}"
        );
        assert!(!aede_core::user::user_path(&fixture.0.data_dir).exists());
    });
}

#[tokio::test]
async fn original_export_is_byte_exact_private_revocable_and_does_not_record_listening() {
    let fixture = Fixture::new();
    let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
    {
        let mut c = fixture.0.catalog.write().await;
        c.as_mut().unwrap().roots = vec![fixture.0.data_dir.to_str().unwrap().into()];
    }
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    let reference = installed.reference.clone();
    let (token, plan) = tokio::task::spawn_blocking(move || {
        let alice = login(address, "alice");
        let auditor = login(address, "auditor");
        let payload = json!({"references":[reference]}).to_string();
        assert_eq!(
            http(address, "POST", "/api/me/v1/exports/plan", None, &payload).0,
            401
        );
        assert_eq!(
            http(
                address,
                "POST",
                "/api/me/v1/exports/plan",
                Some(&auditor),
                &payload
            )
            .0,
            403
        );
        let (status, plan, _) = http(
            address,
            "POST",
            "/api/me/v1/exports/plan",
            Some(&alice),
            &payload,
        );
        assert_eq!(status, 200, "{plan}");
        assert_eq!(
            plan["items"][0]["components"],
            json!(["remote-playback.wav"])
        );
        assert!(!plan.to_string().contains("a long test passphrase"));
        (alice, plan)
    })
    .await
    .unwrap();
    let stamp = plan["items"][0]["stamp"].as_str().unwrap();
    let path = format!(
        "/api/me/v1/exports/original?ref={}&stamp={}",
        crate::test_support::encoded(&installed.reference),
        crate::test_support::encoded(stamp)
    );
    let router = crate::routing::router(fixture.0.clone(), address);
    let request = || {
        HttpRequest::builder()
            .uri(&path)
            .header("Host", address.to_string())
            .header("Authorization", format!("Bearer {token}"))
            .body(axum::body::Body::empty())
            .unwrap()
    };
    let mut unexpected_body = request();
    *unexpected_body.body_mut() = axum::body::Body::from(r#"{"format":"mp3"}"#);
    assert_eq!(
        router
            .clone()
            .oneshot(unexpected_body)
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let response = router.clone().oneshot(request()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let bytes = axum::body::to_bytes(response.into_body(), 1_000_000)
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), std::fs::read(&installed.path).unwrap());
    assert!(!aede_core::user::user_path(&fixture.0.data_dir).exists());

    let mut duplicate_range = request();
    for range in ["bytes=0-7", "bytes=8-15"] {
        duplicate_range
            .headers_mut()
            .append(header::RANGE, axum::http::HeaderValue::from_static(range));
    }
    let invalid = router.clone().oneshot(duplicate_range).await.unwrap();
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(invalid.into_body(), 4096)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["error"]["code"],
        "invalid_query"
    );

    #[cfg(unix)]
    {
        let before = std::fs::metadata(&installed.path).unwrap();
        let replacement = installed.path.with_extension("replacement");
        let mut content = bytes.to_vec();
        *content.last_mut().unwrap() ^= 1;
        std::fs::write(&replacement, content).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(before.modified().unwrap()))
            .unwrap();
        std::fs::rename(replacement, &installed.path).unwrap();
        let after = std::fs::metadata(&installed.path).unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
        assert_eq!(
            router.clone().oneshot(request()).await.unwrap().status(),
            StatusCode::CONFLICT
        );
    }

    let stale = path.replace(&crate::test_support::encoded(stamp), "obsolete");
    let stale_request = HttpRequest::builder()
        .uri(&stale)
        .header("Host", address.to_string())
        .header("Authorization", format!("Bearer {token}"))
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        router
            .clone()
            .oneshot(stale_request)
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    std::fs::OpenOptions::new()
        .append(true)
        .open(&installed.path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, b"changed"))
        .unwrap();
    let stale_plan = HttpRequest::builder()
        .method(Method::POST)
        .uri("/api/me/v1/exports/plan")
        .header("Host", address.to_string())
        .header("Authorization", format!("Bearer {token}"))
        .body(axum::body::Body::from(
            json!({"references":[installed.reference]}).to_string(),
        ))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(stale_plan).await.unwrap().status(),
        StatusCode::CONFLICT
    );
    let logout = HttpRequest::builder()
        .method(Method::DELETE)
        .uri("/api/auth/v1/session")
        .header("Host", address.to_string())
        .header("Authorization", format!("Bearer {token}"))
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        router.clone().oneshot(logout).await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        router.oneshot(request()).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    server.abort();
}

#[tokio::test]
async fn export_rejects_supervision_empty_duplicate_and_non_track_selections() {
    let fixture = Fixture::new();
    let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
    {
        let mut c = fixture.0.catalog.write().await;
        c.as_mut().unwrap().roots = vec![fixture.0.data_dir.to_str().unwrap().into()];
    }
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let admin = login(address, "operator");
        let alice = login(address, "alice");
        for references in [
            json!([]),
            json!([installed.reference, installed.reference]),
            json!(["artist:ac/dc"]),
        ] {
            assert_eq!(
                http(
                    address,
                    "POST",
                    "/api/me/v1/exports/plan",
                    Some(&alice),
                    &json!({"references":references}).to_string()
                )
                .0,
                400
            );
        }
        crate::parental_test_support::save_policy(
            address,
            &admin,
            "alice",
            crate::parental_test_support::policy(vec![]),
        );
        let payload = json!({"references":[installed.reference]}).to_string();
        assert_eq!(
            http(
                address,
                "POST",
                "/api/me/v1/exports/plan",
                Some(&alice),
                &payload
            )
            .0,
            403
        );
        assert_eq!(
            http(
                address,
                "GET",
                "/api/me/v1/exports/original?ref=track:unused&stamp=unused",
                Some(&alice),
                ""
            )
            .0,
            403
        );
    })
    .await
    .unwrap();
    server.abort();
}

#[tokio::test]
async fn original_export_stops_a_buffered_body_when_the_bearer_session_ends() {
    let fixture = Fixture::new();
    let installed = crate::playback_test_support::install_wav(&fixture, 131_072).await;
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    let token = tokio::task::spawn_blocking(move || login(address, "alice"))
        .await
        .unwrap();
    let principal = auth::principal(
        &fixture.0,
        &fixture.accounts(),
        &token,
        false,
        Instant::now(),
    )
    .unwrap();
    let source = {
        let held = fixture.0.catalog.read().await;
        playback_api::source_from_catalog(
            held.as_ref().unwrap(),
            &EntityRef::parse_token(&installed.reference).unwrap(),
        )
        .unwrap()
    };
    let response = crate::subsonic::media::response_for(
        fixture.0.clone(),
        crate::subsonic::media::MediaIdentity::Session(principal.clone()),
        EntityRef::parse_token(&installed.reference).unwrap(),
        HeaderMap::new(),
        true,
        Some(crate::subsonic::media::source_stamp(&source).unwrap()),
    )
    .await
    .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    auth::end_session(&fixture.0, &principal).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    assert!(
        axum::body::to_bytes(response.into_body(), 1_000_000)
            .await
            .is_err()
    );
    server.abort();
}

#[tokio::test]
async fn export_preview_names_follow_conversion_policy_without_changing_original_identity() {
    let fixture = Fixture::new();
    let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
    {
        let mut catalog = fixture.0.catalog.write().await;
        catalog.as_mut().unwrap().roots = vec![fixture.0.data_dir.to_str().unwrap().into()];
    }
    let original = std::fs::read(&installed.path).unwrap();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        for (format, expected) in [
            ("mp3", "remote-playback.mp3"),
            ("aac", "remote-playback.m4a"),
            ("original", "remote-playback.wav"),
        ] {
            let (status, value, _) = http(
                address,
                "POST",
                "/api/me/v1/exports/plan",
                Some(&token),
                &json!({"references":[installed.reference],"format":format}).to_string(),
            );
            assert_eq!(status, 200, "{value}");
            assert_eq!(
                value["items"][0]["components"],
                json!(["remote-playback.wav"])
            );
            assert_eq!(value["items"][0]["output_components"], json!([expected]));
            assert!(value["items"][0]["output_key"].is_array());
            assert!(value["items"][0]["stamp"].as_str().is_some());
        }
        assert_eq!(
            http(
                address,
                "POST",
                "/api/me/v1/exports/plan",
                Some(&token),
                &json!({"references":[installed.reference],"format":"invalid"}).to_string()
            )
            .0,
            400
        );
        assert_eq!(std::fs::read(&installed.path).unwrap(), original);
    })
    .await
    .unwrap();
    server.abort();
}

#[tokio::test]
async fn export_preview_refuses_incompatible_lossless_conversion_before_staging() {
    let fixture = Fixture::new();
    let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
    {
        let mut held = fixture.0.catalog.write().await;
        let catalog = held.as_mut().unwrap();
        catalog.roots = vec![fixture.0.data_dir.to_str().unwrap().into()];
        let properties = &mut catalog.files[0].properties;
        properties.codec = "pcm_float".into();
        properties.bit_depth = Some(32);
    }
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        for (format, expected) in [("flac", 400), ("original", 200), ("wav", 200)] {
            let (status, response, _) = http(
                address,
                "POST",
                "/api/me/v1/exports/plan",
                Some(&token),
                &json!({"references":[installed.reference],"format":format}).to_string(),
            );
            assert_eq!(status, expected, "{format}: {response}");
            if status == 400 {
                assert!(response.to_string().contains("floating-point PCM"));
            } else {
                assert_eq!(
                    response["items"][0]["output_components"],
                    json!(["remote-playback.wav"])
                );
            }
        }
    })
    .await
    .unwrap();
    server.abort();
}

#[tokio::test]
async fn data_image_exports_keep_member_bytes_ranges_names_and_revocable_authorization() {
    let source_root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures");
    let expected_flac = std::fs::read(source_root.join("track.flac")).unwrap();
    for name in ["bridge.iso", "multi-extent.iso"] {
        let fixture = Fixture::new();
        let (path, references) = crate::playback_test_support::install_native_fixture(
            &fixture,
            source_root.parent().unwrap().join("data-images").join(name),
            "album.iso",
        )
        .await;
        let original_bytes = std::fs::read(&path).unwrap();
        let accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let mut request = HttpRequest::builder()
            .uri("/api/me/v1/exports/plan")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(
                json!({"references":references}).to_string(),
            ))
            .unwrap();
        request.extensions_mut().insert(principal.clone());
        let Json(plan) = plan(State(fixture.0.clone()), request).await.unwrap();
        let rows = plan["items"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0]["components"], rows[1]["components"]);
        assert_ne!(rows[0]["stamp"], rows[1]["stamp"]);
        for (index, reference) in references.iter().enumerate() {
            let row = &rows[index];
            let filename = row["components"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .as_str()
                .unwrap();
            let is_flac = filename.to_ascii_lowercase().ends_with(".flac");
            let uri = format!(
                "/api/me/v1/exports/original?ref={}&stamp={}",
                crate::test_support::encoded(reference),
                crate::test_support::encoded(row["stamp"].as_str().unwrap())
            );
            let request = |range: Option<&str>| {
                let mut builder = HttpRequest::builder().uri(&uri);
                if let Some(range) = range {
                    builder = builder.header("range", range);
                }
                let mut request = builder.body(axum::body::Body::empty()).unwrap();
                request.extensions_mut().insert(principal.clone());
                request
            };
            let response = original(State(fixture.0.clone()), request(None))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response.headers()["content-type"],
                if is_flac { "audio/flac" } else { "audio/wav" }
            );
            let expected_name = if is_flac {
                "attachment; filename=\"audio.flac\""
            } else {
                "attachment; filename=\"audio.wav\""
            };
            assert_eq!(response.headers()["content-disposition"], expected_name);
            let size = row["bytes"].as_u64().unwrap();
            assert_eq!(response.headers()["content-length"], size.to_string());
            let data = axum::body::to_bytes(response.into_body(), 1_000_000)
                .await
                .unwrap();
            assert_eq!(data.len() as u64, size);
            if is_flac {
                assert_eq!(data.as_ref(), expected_flac);
            } else {
                assert_eq!(&data[..4], b"RIFF");
                assert_eq!(&data[8..12], b"WAVE");
                assert_eq!(&data[44..], [0, 0, 1, 0].repeat(441));
            }
            let start = if is_flac { 2040 } else { 44 };
            let range = format!("bytes={start}-{}", start + 31);
            let response = original(State(fixture.0.clone()), request(Some(&range)))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
            assert_eq!(
                response.headers()["content-range"],
                format!("bytes {start}-{}/{size}", start + 31)
            );
            assert_eq!(
                axum::body::to_bytes(response.into_body(), 1_000_000)
                    .await
                    .unwrap()
                    .as_ref(),
                &data[start..start + 32]
            );
            let response = original(
                State(fixture.0.clone()),
                request(Some(&format!("bytes={size}-"))),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
            assert_eq!(
                response.headers()["content-range"],
                format!("bytes */{size}")
            );
            if index == rows.len() - 1 {
                let response = original(State(fixture.0.clone()), request(None))
                    .await
                    .unwrap();
                auth::end_session(&fixture.0, &principal).unwrap();
                tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
                assert!(
                    axum::body::to_bytes(response.into_body(), 1_000_000)
                        .await
                        .is_err()
                );
            }
        }
        assert_eq!(std::fs::read(path).unwrap(), original_bytes);
        assert!(!aede_core::user::user_path(&fixture.0.data_dir).exists());
    }
}

#[tokio::test]
async fn selected_sacd_exports_are_original_bit_dff_with_distinct_names_exact_ranges_and_revocation()
 {
    use std::io::{Read, Seek};
    let fixture = Fixture::new();
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/sacd/dst-stereo.iso");
    let (path, references) =
        crate::playback_test_support::install_native_fixture(&fixture, source, "album.iso").await;
    let original_bytes = std::fs::read(&path).unwrap();
    let accounts = fixture.accounts();
    let (principal, _) =
        auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
    let mut request = HttpRequest::builder()
        .uri("/api/me/v1/exports/plan")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            json!({"references":references}).to_string(),
        ))
        .unwrap();
    request.extensions_mut().insert(principal.clone());
    let Json(plan) = plan(State(fixture.0.clone()), request).await.unwrap();
    assert_eq!(plan["items"].as_array().unwrap().len(), 2);
    assert_ne!(
        plan["items"][0]["components"],
        plan["items"][1]["components"]
    );
    assert_ne!(plan["items"][0]["stamp"], plan["items"][1]["stamp"]);
    let catalog = fixture.0.catalog.read().await.clone().unwrap();
    for (index, reference) in references.iter().enumerate() {
        let row = &plan["items"][index];
        assert!(
            row["components"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .as_str()
                .unwrap()
                .ends_with(".dff")
        );
        let stamp = row["stamp"].as_str().unwrap();
        let uri = format!(
            "/api/me/v1/exports/original?ref={}&stamp={}",
            crate::test_support::encoded(reference),
            crate::test_support::encoded(stamp)
        );
        let request = |range: Option<&str>| {
            let mut builder = HttpRequest::builder().uri(&uri);
            if let Some(range) = range {
                builder = builder.header("range", range);
            }
            let mut request = builder.body(axum::body::Body::empty()).unwrap();
            request.extensions_mut().insert(principal.clone());
            request
        };
        let response = original(State(fixture.0.clone()), request(None))
            .await
            .unwrap();
        assert_eq!(response.headers()["content-type"], "audio/x-dff");
        assert_eq!(
            response.headers()["content-length"]
                .to_str()
                .unwrap()
                .parse::<u64>()
                .unwrap(),
            row["bytes"].as_u64().unwrap()
        );
        let bytes = axum::body::to_bytes(response.into_body(), 1_000_000)
            .await
            .unwrap();
        assert_eq!(&bytes[..4], b"FRM8");
        let selected = catalog.tracks[index].sacd.unwrap();
        let mut expected = aede_audio::dsd::sacd_export::Reader::new(
            std::fs::File::open(&path).unwrap(),
            selected.native(),
        )
        .unwrap();
        let mut data = Vec::new();
        expected.read_to_end(&mut data).unwrap();
        assert_eq!(bytes.as_ref(), data);
        let response = original(State(fixture.0.clone()), request(Some("bytes=1-127")))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 1_000_000)
                .await
                .unwrap()
                .as_ref(),
            &data[1..128]
        );
        expected.seek(std::io::SeekFrom::Start(0)).unwrap();
        if index == 1 {
            let response = original(State(fixture.0.clone()), request(None))
                .await
                .unwrap();
            auth::end_session(&fixture.0, &principal).unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
            assert!(
                axum::body::to_bytes(response.into_body(), 1_000_000)
                    .await
                    .is_err()
            );
        }
    }
    assert_eq!(std::fs::read(path).unwrap(), original_bytes);
    assert!(!aede_core::user::user_path(&fixture.0.data_dir).exists());
}

#[tokio::test]
async fn desktop_preview_refuses_sacd_wav_beyond_the_riff_limit() {
    let fixture = Fixture::new();
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/sacd/dst-stereo.iso");
    let (_, references) =
        crate::playback_test_support::install_native_fixture(&fixture, source, "album.iso").await;
    let reference = EntityRef::parse_token(&references[0]).unwrap();
    let mut held = fixture.0.catalog.write().await;
    let catalog = held.as_mut().unwrap();
    let track_id = reference.resolve(catalog).unwrap();
    let track = &mut catalog.tracks[track_id as usize];
    track.sacd.as_mut().unwrap().frames = 220_000;
    catalog.files[track.file_id as usize].properties.channels = Some(6);
    let plan_for = |target| {
        plan_selection(
            catalog,
            &fixture.0.data_dir,
            &references[..1],
            std::slice::from_ref(&reference),
            Some(target),
            Extras::None,
            None,
        )
    };
    let refused = plan_for(copy::transcode::Target::Wav).unwrap_err();
    assert_eq!(refused.into_response().status(), StatusCode::BAD_REQUEST);
    let flac = plan_for(copy::transcode::Target::Flac).unwrap();
    assert!(
        flac["items"][0]["output_components"]
            .to_string()
            .contains(".flac")
    );
}

#[tokio::test]
async fn selected_sacd_flac_and_wav_plans_retain_dff_staging_and_distinct_pcm_output_names() {
    let fixture = Fixture::new();
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/sacd/dst-stereo.iso");
    let (_, references) =
        crate::playback_test_support::install_native_fixture(&fixture, source, "album.iso").await;
    let accounts = fixture.accounts();
    let (principal, _) =
        auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
    for format in ["flac", "wav", "mp3"] {
        let mut request = HttpRequest::builder()
            .uri("/api/me/v1/exports/plan")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(
                json!({"references":references,"format":format}).to_string(),
            ))
            .unwrap();
        request.extensions_mut().insert(principal.clone());
        let result = plan(State(fixture.0.clone()), request).await;
        if format == "mp3" {
            assert!(result.is_err());
            continue;
        }
        let Json(plan) = result.unwrap();
        let items = plan["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_ne!(items[0]["output_key"], items[1]["output_key"]);
        for item in items {
            assert!(
                item["components"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .ends_with(".dff")
            );
            assert!(
                item["output_components"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .ends_with(&format!(".{format}"))
            );
            assert!(item["bytes"].as_u64().unwrap() > 0);
        }
    }
}

#[tokio::test]
async fn companion_exports_use_the_shared_plan_and_revision_bound_folder_reads() {
    let fixture = Fixture::new();
    let music = fixture.0.data_dir.with_extension("export-music");
    std::fs::create_dir_all(music.join("Artist/Album/Booklet")).unwrap();
    let album = music.join("Artist/Album");
    std::fs::write(
        album.join("01.flac"),
        include_bytes!("../../aede-core/tests/fixtures/track.flac"),
    )
    .unwrap();
    std::fs::write(album.join("rip.log"), b"original log").unwrap();
    std::fs::write(album.join("Booklet/page.txt"), b"original booklet").unwrap();
    std::fs::write(album.join("album.m3u"), b"#EXTM3U\n01.flac\n").unwrap();
    std::fs::write(album.join("Booklet/album.M3U8"), b"#EXTM3U\n../01.flac\n").unwrap();
    let (catalog, _) = aede_core::scan::scan(
        std::slice::from_ref(&music),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    let track = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let reference = track.to_token();
    // A configured data directory may be a sibling of the album's booklet.
    let private = album.join("Aede data");
    std::fs::create_dir(&private).unwrap();
    std::fs::write(private.join("user.json"), b"private records").unwrap();
    let preview = plan_selection(
        &catalog,
        &private,
        std::slice::from_ref(&reference),
        std::slice::from_ref(&track),
        None,
        Extras::All,
        None,
    )
    .unwrap();
    assert_eq!(preview["extras"].as_array().unwrap().len(), 2, "{preview}");
    std::fs::remove_dir_all(private).unwrap();
    *fixture.0.catalog.write().await = Some(catalog);
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    let album_for_change = album.clone();
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let payload = json!({"references":[reference],"extras":"all"}).to_string();
        let (status, plan, _) = http(
            address,
            "POST",
            "/api/me/v1/exports/plan",
            Some(&token),
            &payload,
        );
        assert_eq!(status, 200, "{plan}");
        let extras = plan["extras"].as_array().unwrap();
        assert_eq!(extras.len(), 2, "{plan}");
        for row in extras {
            assert_eq!(row["anchor"], reference);
            let uri = format!(
                "/api/me/v1/folders/content?id={}&offset=0&revision={}",
                crate::test_support::encoded(row["id"].as_str().unwrap()),
                row["revision"].as_str().unwrap()
            );
            let (status, part, _) = http(address, "GET", &uri, Some(&token), "");
            assert_eq!(status, 200, "{part}");
            assert_eq!(part["size"], row["bytes"]);
            assert_eq!(part["revision"], row["revision"]);
            assert_eq!(
                part["bytes"].as_array().unwrap().len() as u64,
                row["bytes"].as_u64().unwrap()
            );
            if part["name"] == "rip.log" {
                std::fs::write(album_for_change.join("rip.log"), b"changed log").unwrap();
                assert_ne!(http(address, "GET", &uri, Some(&token), "").0, 200);
            }
        }
        assert_eq!(
            http(
                address,
                "POST",
                "/api/me/v1/exports/plan",
                Some(&token),
                &json!({"references":[reference],"extras":"unknown"}).to_string()
            )
            .0,
            400
        );
    })
    .await
    .unwrap();
    server.abort();
    std::fs::remove_dir_all(music).unwrap();
}

#[test]
fn companion_export_keeps_nested_watched_folders_beside_the_selected_audio() {
    let fixture = Fixture::new();
    let music = fixture.0.data_dir.with_extension("nested-export");
    let album = music.join("Album");
    let booklet = album.join("Booklet");
    std::fs::create_dir_all(&booklet).unwrap();
    for path in [album.join("01.flac"), booklet.join("02.flac")] {
        std::fs::write(
            path,
            include_bytes!("../../aede-core/tests/fixtures/track.flac"),
        )
        .unwrap();
    }
    std::fs::write(booklet.join("page.txt"), b"booklet").unwrap();
    let (catalog, _) =
        aede_core::scan::scan(&[album, booklet], None, &Default::default(), |_| {}).unwrap();
    let reference = |name| {
        let track = catalog
            .tracks
            .iter()
            .find(|track| {
                catalog
                    .file(track.file_id)
                    .is_some_and(|file| std::path::Path::new(&file.path).ends_with(name))
            })
            .unwrap();
        EntityRef::of(&catalog, EntityKind::Track, track.id).unwrap()
    };
    let references = [reference("01.flac"), reference("02.flac")];
    let tokens = references.each_ref().map(EntityRef::to_token);
    let preview = |count| {
        plan_selection(
            &catalog,
            &fixture.0.data_dir,
            &tokens[..count],
            &references[..count],
            None,
            Extras::All,
            None,
        )
    };
    let outer_only = preview(1);
    let both = preview(2);
    std::fs::remove_dir_all(music).unwrap();
    let outer_only = outer_only.unwrap();
    assert_eq!(outer_only["extras"].as_array().unwrap().len(), 1);
    assert_eq!(outer_only["extras"][0]["anchor"], tokens[0]);
    assert_eq!(
        outer_only["extras"][0]["components"],
        json!(["Booklet", "page.txt"])
    );
    let both = both.unwrap();
    assert_eq!(both["extras"].as_array().unwrap().len(), 1);
    assert_eq!(both["extras"][0]["anchor"], tokens[1]);
    assert_eq!(both["extras"][0]["components"], json!(["page.txt"]));
}

#[test]
fn excluded_playlists_do_not_rename_streamed_companion_directories() {
    let fixture = Fixture::new();
    let music = fixture.0.data_dir.with_extension("playlist-export");
    let album = music.join("Album");
    std::fs::create_dir_all(album.join("booklet_m3u")).unwrap();
    std::fs::write(
        album.join("01.flac"),
        include_bytes!("../../aede-core/tests/fixtures/track.flac"),
    )
    .unwrap();
    std::fs::write(album.join("booklet.m3u"), b"#EXTM3U\n01.flac\n").unwrap();
    std::fs::write(album.join("booklet_m3u/page.txt"), b"booklet").unwrap();
    let (catalog, _) = aede_core::scan::scan(
        std::slice::from_ref(&music),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    let reference = EntityRef::of(&catalog, EntityKind::Track, catalog.tracks[0].id).unwrap();
    let result = plan_selection(
        &catalog,
        &fixture.0.data_dir,
        &[reference.to_token()],
        &[reference],
        None,
        Extras::All,
        None,
    );
    std::fs::remove_dir_all(music).unwrap();
    let plan = result.unwrap();
    assert_eq!(plan["extras"].as_array().unwrap().len(), 1);
    assert_eq!(
        plan["extras"][0]["components"],
        json!(["Album", "booklet_m3u", "page.txt"])
    );
}
