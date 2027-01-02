use super::*;
use crate::test_support::sample_state;

#[tokio::test]
async fn m2_body_audit_artist_image_upload_requires_an_object_without_writing_assets() {
    use crate::accounts_test_support::{Fixture, http, login};
    use serde_json::json;

    for positional in [false, true] {
        let fixture = Fixture::new();
        let library = fixture.0.data_dir.join("library");
        let artist = library.join("Artist");
        let album = artist.join("Album");
        std::fs::create_dir_all(&album).unwrap();
        let reference = {
            let mut held = fixture.0.catalog.write().await;
            let catalog = held.as_mut().unwrap();
            catalog.roots = vec![library.to_str().unwrap().into()];
            catalog.releases[0].folder = album.to_str().unwrap().into();
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
            EntityRef::of(catalog, EntityKind::Artist, 0)
                .unwrap()
                .to_token()
        };
        let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
        tokio::task::spawn_blocking(move || {
            let token = login(address, "operator");
            let stores = [
                store::catalog_path(&fixture.0.data_dir),
                aede_core::conclusions::conclusions_path(&fixture.0.data_dir),
                aede_core::user::user_path(&fixture.0.data_dir),
                aede_core::sources::sources_path(&fixture.0.data_dir),
                aede_core::accounts::accounts_path(&fixture.0.data_dir),
            ];
            let before = stores.each_ref().map(|path| std::fs::read(path).ok());
            let png = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
            let body = if positional {
                json!([reference, "portrait", png.as_slice()])
            } else {
                json!({"reference":reference,"kind":"portrait","bytes":png.as_slice()})
            };
            let (status, reply, _) = http(
                address,
                "POST",
                "/api/admin/v1/artist-artwork",
                Some(&token),
                &body.to_string(),
            );
            assert_eq!(status, if positional { 400 } else { 200 }, "{reply}");
            let image = artist.join("artist.png");
            if positional {
                assert!(!image.exists());
                assert!(!store::assets_dir(&fixture.0.data_dir).exists());
                assert_eq!(std::fs::read_dir(&artist).unwrap().count(), 1);
            } else {
                assert_eq!(reply["saved"], true);
                assert_eq!(std::fs::read(image).unwrap(), png);
            }
            assert_eq!(
                stores.each_ref().map(|path| std::fs::read(path).ok()),
                before
            );
        })
        .await
        .unwrap();
        server.abort();
    }
}

#[test]
fn pending_cover_bodies_do_not_refuse_a_playback_handshake() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = crate::accounts_test_support::Fixture::new();
        let folder = fixture.0.data_dir.join("Album");
        std::fs::create_dir(&folder).unwrap();
        let png = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
        let cover = folder.join("cover.png");
        std::fs::write(&cover, png).unwrap();
        let wanted = {
            let mut guard = fixture.0.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.releases[0].folder = folder.to_string_lossy().into_owned();
            catalog.releases[0].cover_path = Some(cover.to_string_lossy().into_owned());
            reference(catalog, EntityKind::Release, 0).unwrap()
        };
        let accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let mut images = Vec::new();
        // Slow consumers retain four image bodies after rendering is complete.
        for _ in 0..4 {
            let mut request = Request::new(axum::body::Body::empty());
            request.extensions_mut().insert(principal.clone());
            images.push(
                read(
                    State(fixture.0.clone()),
                    Ok(Query(Parameters {
                        reference: wanted.clone(),
                        kind: "cover".into(),
                        size: None,
                    })),
                    request,
                )
                .await
                .unwrap(),
            );
        }
        let available = fixture.0.playback_slots.available_permits();
        let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
        let (socket, response, _) =
            crate::playback_test_support::upgrade(address, auth::session_token(&principal));
        drop(socket);
        drop(images);
        server.abort();
        assert!(response.starts_with("HTTP/1.1 101"), "{response}");
        assert_eq!(available, crate::MAX_PLAYBACKS);
    });
}

#[test]
fn cancelled_native_artwork_waiters_keep_transfer_admission_until_the_worker_finishes() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let state = sample_state();
        let wanted = {
            let catalog = state.catalog.read().await;
            reference(catalog.as_ref().unwrap(), EntityKind::Release, 0).unwrap()
        };
        let inspection_capacity = state.inspection_slots.available_permits();
        let transfer_capacity = state.artwork_slots.available_permits();
        let (release, worker) = crate::test_support::hold_blocking_worker().await;
        let mut pending = Box::pin(read(
            State(state.clone()),
            Ok(Query(Parameters {
                reference: wanted,
                kind: "cover".into(),
                size: None,
            })),
            Request::new(axum::body::Body::empty()),
        ));
        std::future::poll_fn(|context| {
            assert!(pending.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        assert_eq!(
            state.inspection_slots.available_permits(),
            inspection_capacity,
            "a queued artwork transfer must leave catalogue inspection slots available"
        );
        drop(pending);
        let retained = state.artwork_slots.available_permits();
        let remaining = (0..transfer_capacity - 1)
            .map(|_| state.artwork_slots.clone().try_acquire_owned().unwrap())
            .collect::<Vec<_>>();
        let excess = state.artwork_slots.clone().try_acquire_owned();
        let admitted_excess = excess.is_ok();
        drop(excess);
        drop(remaining);
        drop(release);
        worker.await.unwrap();
        // This queues behind the cancelled read's real worker, even though
        // no HTTP waiter remains to receive its missing-image error.
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        assert_eq!(
            retained,
            transfer_capacity - 1,
            "retiring an HTTP waiter must not free a still-running worker's transfer admission"
        );
        assert!(
            !admitted_excess,
            "cancelled artwork must not admit excess media work"
        );
        assert_eq!(
            state.inspection_slots.available_permits(),
            inspection_capacity
        );
        assert_eq!(state.artwork_slots.available_permits(), transfer_capacity);
    });
}

#[test]
fn artist_artwork_cache_follows_trusted_musicbrainz_identity_after_reload_and_retagging() {
    use crate::accounts_test_support::Fixture;
    use aede_core::sources::{ArtistFacts, Confidence, Facts, SourceRecord, Sources};
    use tower::ServiceExt;

    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let original = "11111111-1111-4111-8111-111111111111";
        let canonical = "22222222-2222-4222-8222-222222222222";
        let successor = "33333333-3333-4333-8333-333333333333";
        let entity = {
            let mut guard = fixture.0.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.roots = vec![fixture.0.data_dir.join("music").to_str().unwrap().into()];
            catalog.releases[0].folder = fixture
                .0
                .data_dir
                .join("music/Album")
                .to_str()
                .unwrap()
                .into();
            EntityRef::of(catalog, EntityKind::Artist, 0).unwrap()
        };
        // This is the same fallback destination selected by CLI enrichment
        // when an artist's albums share a watched root rather than an artist folder.
        let destination = {
            let guard = fixture.0.catalog.read().await;
            let catalog = guard.as_ref().unwrap();
            coverart::artist_destination(
                catalog,
                &[&catalog.releases[0]],
                &fixture.0.data_dir,
                canonical,
            )
            .unwrap()
        };
        std::fs::create_dir_all(&destination).unwrap();
        let png = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
        for kind in [Kind::Artist, Kind::Logo, Kind::Banner, Kind::Background] {
            std::fs::write(
                destination.join(coverart::image_name(kind, "png", 0, 1)),
                png,
            )
            .unwrap();
        }
        let path = aede_core::sources::sources_path(&fixture.0.data_dir);
        let mut sources = Sources::default();
        let accounts = fixture.accounts();
        let principal = auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap())
            .unwrap()
            .0;
        let bearer = format!("Bearer {}", auth::session_token(&principal));
        let address: SocketAddr = "127.0.0.1:17907".parse().unwrap();
        let app = crate::router(fixture.0.clone(), address);
        for (source_id, alias, tag) in [
            (canonical, Some(original), None),
            (canonical, Some(original), Some(original)),
            (canonical, Some(original), Some(canonical)),
            (successor, Some(canonical), Some(canonical)),
            (successor, Some(canonical), Some(successor)),
        ] {
            sources.set(SourceRecord {
                key: entity.key.clone(),
                source: aede_core::sources::MUSICBRAINZ.into(),
                source_id: Some(source_id.into()),
                fetched_at: 1,
                confidence: Confidence::Identified,
                facts: Facts::Artist(ArtistFacts {
                    lookup_mbid: alias.map(str::to_string),
                    ..Default::default()
                }),
            });
            aede_core::sources::save(&sources, &path).unwrap();
            fixture.0.catalog.write().await.as_mut().unwrap().artists[0].mbid =
                tag.map(str::to_string);
            for kind in ["portrait", "logo", "banner", "background"] {
                let response = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .uri(format!(
                                "/api/v1/artwork?ref={}&kind={kind}",
                                crate::test_support::encoded(&entity.to_token())
                            ))
                            .header(header::HOST, address.to_string())
                            .header(header::AUTHORIZATION, bearer.clone())
                            .body(axum::body::Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(
                    response.status(),
                    StatusCode::OK,
                    "source={source_id}, tag={tag:?}, kind={kind}"
                );
                assert_eq!(
                    to_bytes(response.into_body(), 100_000)
                        .await
                        .unwrap()
                        .as_ref(),
                    png
                );
            }
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/presentation/artists")
                        .header(header::HOST, address.to_string())
                        .header(header::AUTHORIZATION, bearer.clone())
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = to_bytes(response.into_body(), 100_000).await.unwrap();
            let view: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            for kind in ["portrait", "logo", "banner", "background"] {
                assert_eq!(
                    view["items"][0]["media"][kind], true,
                    "source={source_id}, tag={tag:?}, kind={kind}"
                );
            }
        }
        auth::end_session(&fixture.0, &principal).unwrap();
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/artwork?ref={}&kind=logo",
                        crate::test_support::encoded(&entity.to_token())
                    ))
                    .header(header::HOST, address.to_string())
                    .header(header::AUTHORIZATION, bearer)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "a populated shared cache cannot bypass logout"
        );
    });
}

#[test]
fn provider_artwork_cache_candidates_require_trust_and_confined_identifiers() {
    use aede_core::sources::{
        ArtistFacts, Confidence, Facts, ReviewDecision, SourceRecord, SourceReview, Sources,
    };

    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.roots = vec!["/music".into()];
    catalog.releases[0].folder = "/music/Album".into();
    let canonical = "22222222-2222-4222-8222-222222222222";
    let alias = "11111111-1111-4111-8111-111111111111";
    let unrelated = "33333333-3333-4333-8333-333333333333";
    let expected =
        coverart::asset_destination(&state.data_dir, EntityKind::Artist, canonical).unwrap();
    let entity = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
    for (source_id, local_id, confidence, decision, visible) in [
        (canonical, None, Confidence::Identified, None, true),
        (canonical, Some(alias), Confidence::Identified, None, true),
        (
            canonical,
            Some(unrelated),
            Confidence::Identified,
            None,
            false,
        ),
        (canonical, None, Confidence::matched(95), None, false),
        (
            canonical,
            None,
            Confidence::matched(95),
            Some(ReviewDecision::Accepted),
            true,
        ),
        (
            canonical,
            None,
            Confidence::Identified,
            Some(ReviewDecision::Rejected),
            false,
        ),
        ("../../private", None, Confidence::Identified, None, false),
    ] {
        catalog.artists[0].mbid = local_id.map(str::to_string);
        let mut sources = Sources::default();
        sources.set(SourceRecord {
            key: entity.key.clone(),
            source: aede_core::sources::MUSICBRAINZ.into(),
            source_id: Some(source_id.into()),
            confidence,
            fetched_at: 1,
            facts: Facts::Artist(ArtistFacts {
                lookup_mbid: Some(alias.into()),
                ..Default::default()
            }),
        });
        if let Some(decision) = decision {
            sources.set_review(SourceReview {
                entity: entity.clone(),
                source: aede_core::sources::MUSICBRAINZ.into(),
                source_id: Some(source_id.into()),
                decision,
                reviewed_at: 2,
            });
        }
        let sources =
            aede_core::sources::from_json(&aede_core::sources::to_json(&sources)).unwrap();
        let folders = artist_folders(&catalog, &sources, 0, &state.data_dir);
        assert_eq!(
            folders.contains(&expected),
            visible,
            "source={source_id}, local={local_id:?}, confidence={confidence:?}, decision={decision:?}"
        );
        assert!(
            folders
                .iter()
                .all(|folder| folder.starts_with(state.data_dir.join("assets/artists")))
        );
    }
}

#[test]
fn artwork_selection_rejects_paths_and_wrong_entity_kinds() {
    let state = sample_state();
    let guard = state.catalog.blocking_read();
    let catalog = guard.as_ref().unwrap();
    for (reference, kind) in [
        ("/private/cover.jpg".into(), "cover"),
        (reference(catalog, EntityKind::Artist, 0).unwrap(), "cover"),
        (
            reference(catalog, EntityKind::Release, 0).unwrap(),
            "../background",
        ),
    ] {
        assert!(
            select(
                catalog,
                &state,
                &Parameters {
                    reference,
                    kind: kind.into(),
                    size: None
                }
            )
            .is_err()
        );
    }
}
#[test]
fn artist_assets_never_escape_through_a_tagged_identifier_or_watched_root() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.artists[0].mbid = Some("../../private".into());
    catalog.releases[0].folder = "/music/album".into();
    catalog.roots = vec!["/music".into()];
    assert!(artist_folder(&catalog, 0, &state.data_dir).is_none());
    catalog.artists[0].mbid = Some("12345678-1234-1234-1234-123456789abc".into());
    assert_eq!(
        artist_folder(&catalog, 0, &state.data_dir),
        Some(
            state
                .data_dir
                .join("assets/artists/12345678-1234-1234-1234-123456789abc")
        )
    );
}

#[test]
fn artist_logo_uses_the_same_confined_asset_and_presence_contract_as_portraits() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let root = std::env::temp_dir().join(format!("aede-logo-presentation-{}", std::process::id()));
    let artist_folder = root.join("Artist");
    std::fs::create_dir_all(artist_folder.join("Album")).unwrap();
    catalog.roots = vec![root.to_str().unwrap().into()];
    catalog.releases[0].folder = artist_folder.join("Album").to_str().unwrap().into();
    let logo = artist_folder.join(coverart::image_name(Kind::Logo, "png", 0, 1));
    std::fs::write(&logo, b"\x89PNG\r\n\x1a\n").unwrap();
    let params = Parameters {
        reference: reference(&catalog, EntityKind::Artist, 0).unwrap(),
        kind: "logo".into(),
        size: Some(512),
    };
    let source = select(&catalog, &state, &params).expect("catalogue artist logo");
    assert!(matches!(source, Cover::Beside(source) if source.path == logo));
    std::fs::remove_file(logo).unwrap();
    assert!(select(&catalog, &state, &params).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_artwork_rechecks_anonymous_activation_and_revoked_sessions_before_publication() {
    use crate::accounts_test_support::{ADMIN_TOKEN, Fixture};
    use tower::ServiceExt;

    async fn worker_started(state: &ApiState, artwork_capacity: usize) {
        tokio::time::timeout(Duration::from_secs(3), async {
            while state.artwork_slots.available_permits() == artwork_capacity {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }

    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let folder = fixture.0.data_dir.join("Album");
        std::fs::create_dir(&folder).unwrap();
        let png = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
        let cover = folder.join("cover.png");
        std::fs::write(&cover, png).unwrap();
        let wanted = {
            let mut guard = fixture.0.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.releases[0].folder = folder.to_string_lossy().into_owned();
            catalog.releases[0].cover_path = Some(cover.to_string_lossy().into_owned());
            reference(catalog, EntityKind::Release, 0).unwrap()
        };
        let protected = [
            "catalog.json",
            "sources.json",
            "user.json",
            "conclusions.json",
        ]
        .map(|name| fixture.0.data_dir.join(name));
        let before = protected.each_ref().map(|path| std::fs::read(path).ok());
        let accounts = fixture.accounts();
        let accounts_path = aede_core::accounts::accounts_path(&fixture.0.data_dir);
        let accounts_bytes = std::fs::read(&accounts_path).unwrap();
        std::fs::remove_file(&accounts_path).unwrap();

        // Use the complete Host/authentication/router path without opening a socket.
        let address: SocketAddr = "127.0.0.1:17897".parse().unwrap();
        let path = format!(
            "/api/v1/artwork?ref={}&kind=cover",
            crate::test_support::encoded(&wanted)
        );
        let app = crate::router(fixture.0.clone(), address);
        let request = |token: Option<&str>| {
            let mut builder = Request::builder()
                .uri(&path)
                .header(header::HOST, address.to_string());
            if let Some(token) = token {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
            builder.body(axum::body::Body::empty()).unwrap()
        };
        let anonymous = app.clone().oneshot(request(None)).await.unwrap();
        assert_eq!(anonymous.status(), StatusCode::OK);
        assert_eq!(
            to_bytes(anonymous.into_body(), 100_000)
                .await
                .unwrap()
                .as_ref(),
            png
        );

        // Admit anonymously, then activate account mode while the real worker waits.
        let artwork_capacity = fixture.0.artwork_slots.available_permits();
        let gate = fixture.0.catalog.write().await;
        let waiting = tokio::spawn(app.clone().oneshot(request(None)));
        worker_started(&fixture.0, artwork_capacity).await;
        aede_core::accounts::save(&accounts, &accounts_path).unwrap();
        assert!(auth::load_accounts(&fixture.0).unwrap().is_some());
        drop(gate);
        let refused = waiting.await.unwrap().unwrap();
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        let body = to_bytes(refused.into_body(), 100_000).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"]["code"], "unauthorized");

        let principal =
            auth::start_session(&fixture.0, &accounts, accounts.find("operator").unwrap())
                .unwrap()
                .0;
        let signed = app
            .clone()
            .oneshot(request(Some(auth::session_token(&principal))))
            .await
            .unwrap();
        assert_eq!(signed.status(), StatusCode::OK);
        assert_eq!(
            to_bytes(signed.into_body(), 100_000)
                .await
                .unwrap()
                .as_ref(),
            png
        );
        let gate = fixture.0.catalog.write().await;
        let waiting = tokio::spawn(
            app.clone()
                .oneshot(request(Some(auth::session_token(&principal)))),
        );
        worker_started(&fixture.0, artwork_capacity).await;
        auth::end_session(&fixture.0, &principal).unwrap();
        drop(gate);
        assert_eq!(
            waiting.await.unwrap().unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        let administrative = app.oneshot(request(Some(ADMIN_TOKEN))).await.unwrap();
        assert_eq!(administrative.status(), StatusCode::OK);
        drop(administrative);
        assert_eq!(std::fs::read(cover).unwrap(), png);
        assert_eq!(std::fs::read(accounts_path).unwrap(), accounts_bytes);
        assert_eq!(
            protected.each_ref().map(|path| std::fs::read(path).ok()),
            before
        );
    });
}

#[tokio::test]
async fn manual_artist_images_use_catalogue_folders_names_and_admin_admission() {
    use serde_json::json;
    use tower::ServiceExt;
    for indexed in [false, true] {
        let fixture = crate::accounts_test_support::Fixture::new();
        let library = fixture.0.data_dir.join("library");
        let artist = library.join("Artist");
        let album = artist.join("Album");
        std::fs::create_dir_all(&album).unwrap();
        let reference = {
            let mut guard = fixture.0.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.roots = vec![library.to_string_lossy().into_owned()];
            catalog.releases[0].folder = album.to_string_lossy().into_owned();
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
            crate::catalog::reference(catalog, EntityKind::Artist, 0).unwrap()
        };
        if indexed {
            let path = store::catalog_path(&fixture.0.data_dir);
            let mut stamp = runtime::storage_stamp(&path);
            {
                let _lock = aede_core::store_lock::StoreLock::acquire(&fixture.0.data_dir).unwrap();
                assert!(store::sqlite::migrate(&fixture.0.data_dir).unwrap());
            }
            runtime::refresh_catalog(&path, &fixture.0, &mut stamp, &mut None).await;
            assert!(fixture.0.catalog.read().await.is_none());
        }
        let accounts = fixture.accounts();
        let token = |name| {
            let principal =
                auth::start_session(&fixture.0, &accounts, accounts.find(name).unwrap())
                    .unwrap()
                    .0;
            format!("Bearer {}", auth::session_token(&principal))
        };
        let admin = token("operator");
        let user = token("alice");
        let app = crate::router(fixture.0.clone(), "127.0.0.1:17919".parse().unwrap());
        let send = |token: &str, kind: &str, bytes: &[u8]| {
            app.clone().oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/v1/artist-artwork")
                    .header(header::HOST, "127.0.0.1:17919")
                    .header(header::AUTHORIZATION, token)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(
                        json!({"reference":reference,"kind":kind,"bytes":bytes}).to_string(),
                    ))
                    .unwrap(),
            )
        };
        let png = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
        assert_eq!(
            send(&user, "portrait", png).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            send(&admin, "portrait", b"invalid").await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            send(&admin, "unknown", png).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
        for (kind, name) in [
            ("portrait", "artist.png"),
            ("logo", "logo.png"),
            ("banner", "banner.png"),
            ("background", "background.png"),
        ] {
            let response = send(&admin, kind, png).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{kind}");
            assert_eq!(std::fs::read(artist.join(name)).unwrap(), png);
            assert_eq!(
                send(&admin, kind, png).await.unwrap().status(),
                StatusCode::CONFLICT
            );
        }
        if !indexed {
            let mut guard = fixture.0.catalog.write().await;
            guard.as_mut().unwrap().releases[0].folder =
                library.join("Album").to_string_lossy().into_owned();
            drop(guard);
            assert_eq!(
                send(&admin, "portrait", png).await.unwrap().status(),
                StatusCode::CONFLICT,
                "a watched root is nobody's folder and the artist has no identifier"
            );
        }
    }
}

#[test]
fn an_image_for_an_artist_spread_over_folders_is_kept_in_the_data_folder_and_read_back() {
    let fixture = crate::accounts_test_support::Fixture::new();
    let state = &fixture.0;
    let library = state.data_dir.join("library");
    let (studio, live) = (
        library.join("Artist/Studio/First"),
        library.join("Artist/Live/Second"),
    );
    std::fs::create_dir_all(&studio).unwrap();
    std::fs::create_dir_all(&live).unwrap();
    let mbid = "12345678-1234-1234-1234-123456789abc";
    let artist = {
        let mut guard = state.catalog.blocking_write();
        let catalog = guard.as_mut().unwrap();
        catalog.roots = vec![library.to_string_lossy().into_owned()];
        catalog.artists[0].mbid = Some(mbid.into());
        catalog.releases[0].album_artist_id = Some(0);
        catalog.releases[0].folder = studio.to_string_lossy().into_owned();
        let mut second = catalog.releases[0].clone();
        second.id = catalog.releases.len() as Id;
        second.folder = live.to_string_lossy().into_owned();
        second.track_ids.clear();
        catalog.releases.push(second);
        EntityRef::of(catalog, EntityKind::Artist, 0).unwrap()
    };
    let png = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
    let expected = state.data_dir.join("assets/artists").join(mbid);
    import::publish(state, &artist, Kind::Artist, png, None).unwrap();
    assert_eq!(std::fs::read(expected.join("artist.png")).unwrap(), png);
    let guard = state.catalog.blocking_read();
    let folder = artist_folder(guard.as_ref().unwrap(), 0, &state.data_dir).unwrap();
    assert!(beside(folder, Kind::Artist).is_some(), "reads find it");
    for folder in [&studio, &live, &library.join("Artist")] {
        assert!(
            !folder.join("artist.png").exists(),
            "the library is untouched"
        );
    }
    drop(guard);
    assert_eq!(
        import::publish(state, &artist, Kind::Artist, png, None)
            .unwrap_err()
            .status,
        StatusCode::CONFLICT,
        "an existing image is kept"
    );
}

#[tokio::test]
async fn spectrum_preview_checks_the_source_without_publishing_a_sidecar() {
    use crate::accounts_test_support::{ADMIN_TOKEN, Fixture};
    use tower::ServiceExt;
    let fixture = Fixture::new();
    let track = crate::playback_test_support::install_wav(&fixture, 16000).await;
    let address: SocketAddr = "127.0.0.1:17897".parse().unwrap();
    let app = crate::router(fixture.0.clone(), address);
    let get = |reference: &str, authenticated: bool| {
        let mut builder = Request::builder()
            .uri(format!(
                "/api/v1/artwork?kind=spectrum-preview&ref={}",
                crate::test_support::encoded(reference)
            ))
            .header(header::HOST, address.to_string());
        if authenticated {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {ADMIN_TOKEN}"));
        }
        app.clone()
            .oneshot(builder.body(axum::body::Body::empty()).unwrap())
    };
    assert_ne!(
        get(&track.reference, false).await.unwrap().status(),
        StatusCode::OK
    );
    let response = get(&track.reference, true).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
    let bytes = axum::body::to_bytes(response.into_body(), 4_000_000)
        .await
        .unwrap();
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(!aede_core::spectrum::picture_for(&track.path).exists());
    assert_eq!(
        get("release:one", true).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    std::fs::write(&track.path, b"changed").unwrap();
    assert_eq!(
        get(&track.reference, true).await.unwrap().status(),
        StatusCode::CONFLICT
    );
}

/// A FLAC picture block of the given role, placed directly after `STREAMINFO`.
fn flac_with_picture(role: u32, image: &[u8]) -> Vec<u8> {
    let audio = include_bytes!("../../aede-core/tests/fixtures/track.flac");
    let mut block = role.to_be_bytes().to_vec();
    block.extend(9_u32.to_be_bytes());
    block.extend(b"image/png");
    block.extend([0; 20]);
    block.extend((image.len() as u32).to_be_bytes());
    block.extend(image);
    let info = 4 + 4 + 34;
    let mut file = audio[..info].to_vec();
    // The added block is not the last one: the original metadata still follows it.
    file[4] &= 0x7f;
    file.push(6);
    file.extend(&(block.len() as u32).to_be_bytes()[1..]);
    file.extend(block);
    file.extend(&audio[info..]);
    file
}

#[tokio::test]
async fn an_embedded_picture_is_the_cover_only_when_no_sidecar_is_catalogued() {
    let fixture = crate::accounts_test_support::Fixture::new();
    let state = &fixture.0;
    let accounts = fixture.accounts();
    let (principal, _) =
        auth::start_session(state, &accounts, accounts.find("alice").unwrap()).unwrap();
    let album = state.data_dir.join("Album");
    std::fs::create_dir(&album).unwrap();
    let png = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
    let audio = album.join("01.flac");
    let original = flac_with_picture(3, png);
    std::fs::write(&audio, &original).unwrap();
    let path = store::catalog_path(&state.data_dir);
    let wanted = {
        let mut guard = state.catalog.write().await;
        let catalog = guard.as_mut().unwrap();
        let metadata = std::fs::metadata(&audio).unwrap();
        let modified = metadata
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let track = catalog.releases[0].track_ids[0];
        let file = catalog.track(track).unwrap().file_id;
        let name = audio.to_str().unwrap().to_string();
        let file = catalog.files.iter_mut().find(|row| row.id == file).unwrap();
        file.path = name.clone();
        file.size = metadata.len();
        file.mtime = modified.as_secs();
        file.has_embedded_art = true;
        catalog
            .file_mtime_subseconds
            .insert(name, modified.subsec_nanos());
        catalog.releases[0].folder = album.to_str().unwrap().into();
        catalog.releases[0].cover_path = None;
        store::save_catalog_only(catalog, &path).unwrap();
        reference(catalog, EntityKind::Release, 0).unwrap()
    };
    let ask = || async {
        let mut request = Request::new(axum::body::Body::empty());
        request.extensions_mut().insert(principal.clone());
        let response = read(
            State(state.clone()),
            Ok(Query(Parameters {
                reference: wanted.clone(),
                kind: "cover".into(),
                size: None,
            })),
            request,
        )
        .await?;
        Ok::<_, ApiError>(
            axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
    };
    assert_eq!(&ask().await.unwrap()[..], png);
    {
        let guard = state.catalog.read().await;
        let mut catalog = guard.clone().unwrap();
        assert!(release_cover(&catalog, &catalog.releases[0]));
        let missing = album.join("cover.png");
        catalog.releases[0].cover_path = Some(missing.to_str().unwrap().into());
        assert!(!release_cover(&catalog, &catalog.releases[0]));
        std::fs::write(&missing, png).unwrap();
        assert!(matches!(
            cover(&catalog, &catalog.releases[0]),
            Some(Cover::Beside(source)) if source.path == missing
        ));
        std::fs::remove_file(missing).unwrap();
    }

    let mut stamp = runtime::storage_stamp(&path);
    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    runtime::refresh_catalog(&path, state, &mut stamp, &mut None).await;
    assert!(state.catalog.read().await.is_none());
    assert_eq!(&ask().await.unwrap()[..], png);
    assert_eq!(std::fs::read(&audio).unwrap(), original);
    assert_eq!(std::fs::read_dir(&album).unwrap().count(), 1);

    let mut changed = flac_with_picture(4, png);
    changed.push(0);
    std::fs::write(&audio, changed).unwrap();
    assert_eq!(ask().await.unwrap_err().code, "artwork_changed");
}

#[test]
fn a_folder_picture_is_a_portrait_only_in_the_artists_own_folder() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let root = std::env::temp_dir().join(format!("aede-folder-portrait-{}", std::process::id()));
    let own = root.join(catalog.artists[0].name.replace('/', "-"));
    let genre = root.join("Genre");
    for folder in [&own, &genre] {
        std::fs::create_dir_all(folder.join("Album")).unwrap();
        std::fs::write(folder.join("Folder.JPG"), b"\xff\xd8\xff").unwrap();
    }
    catalog.roots = vec![root.to_str().unwrap().into()];
    for release in &mut catalog.releases {
        release.album_artist_id = None;
    }
    catalog.releases[0].album_artist_id = Some(0);
    let parameters = |kind: &str| Parameters {
        reference: reference(&catalog, EntityKind::Artist, 0).unwrap(),
        kind: kind.into(),
        size: Some(512),
    };
    let (portrait, banner) = (parameters("portrait"), parameters("banner"));
    let mut choose = |folder: &std::path::Path, parameters: &Parameters| {
        catalog.releases[0].folder = folder.to_str().unwrap().into();
        select(&catalog, &state, parameters)
            .ok()
            .map(|cover| match cover {
                Cover::Beside(source) => source.path,
                Cover::Inside(_) => panic!("an artist has no embedded picture"),
            })
    };
    assert_eq!(
        choose(&own.join("Album"), &portrait),
        Some(own.join("Folder.JPG"))
    );
    assert_eq!(choose(&own.join("Album"), &banner), None);
    assert_eq!(choose(&genre.join("Album"), &portrait), None);
    assert_eq!(
        choose(&own, &portrait),
        None,
        "that picture is the album's cover"
    );
    std::fs::write(own.join("artist.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    assert_eq!(
        choose(&own.join("Album"), &portrait),
        Some(own.join("artist.png"))
    );
    std::fs::remove_dir_all(root).unwrap();
}
