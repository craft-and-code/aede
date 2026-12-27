use super::*;
use crate::accounts_test_support::Fixture;
use aede_core::model::Label;
use aede_core::sources::{Confidence, Facts, LabelFacts, SourceRecord, Sources};

const MBID: &str = "11111111-1111-4111-8111-111111111111";

fn fixture(mbid: Option<&str>) -> Fixture {
    let fixture = Fixture::new();
    {
        let mut guard = fixture.0.catalog.blocking_write();
        let catalog = guard.as_mut().unwrap();
        catalog.labels = vec![Label {
            id: 0,
            key: "example-label".into(),
            name: "Example Label".into(),
            mbid: mbid.map(str::to_string),
        }];
        catalog.releases[0].label_ids = vec![0];
    }
    fixture
}

fn write_logo(fixture: &Fixture) -> PathBuf {
    let folder = coverart::asset_destination(&fixture.0.data_dir, EntityKind::Label, MBID).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("logo.png");
    std::fs::write(
        &path,
        include_bytes!("../../aede-core/tests/fixtures/images/rgba.png"),
    )
    .unwrap();
    path
}

fn params() -> Parameters {
    Parameters {
        reference: "label:example-label".into(),
        kind: "logo".into(),
        size: None,
    }
}

#[test]
fn m2_body_audit_label_image_upload_requires_an_object_without_writing_assets() {
    use crate::accounts_test_support::{http, login};
    use serde_json::json;

    let runtime = crate::test_support::test_runtime();
    for positional in [false, true] {
        let fixture = fixture(Some(MBID));
        runtime.block_on(async {
            {
                let catalog = fixture.0.catalog.read().await;
                store::save_catalog_only(
                    catalog.as_ref().unwrap(),
                    &store::catalog_path(&fixture.0.data_dir),
                )
                .unwrap();
            }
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
                let revision = fixture.0.artwork_revision.load(Ordering::Acquire);
                let png = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
                let body = if positional {
                    let mut fields = vec![
                        json!("label:example-label"),
                        json!(png.as_slice()),
                        json!(false),
                        json!(null),
                        json!(null),
                        json!(null),
                        json!(false),
                        json!(false),
                    ];
                    if cfg!(feature = "fetch") {
                        fields.extend([json!(null), json!(null)]);
                    }
                    serde_json::Value::Array(fields)
                } else {
                    json!({"reference":"label:example-label","bytes":png.as_slice()})
                };
                let (status, reply, _) = http(
                    address,
                    "POST",
                    "/api/admin/v1/label-logo",
                    Some(&token),
                    &body.to_string(),
                );
                assert_eq!(status, if positional { 400 } else { 200 }, "{reply}");
                if positional {
                    assert!(!store::assets_dir(&fixture.0.data_dir).exists());
                    assert!(
                        aede_core::label_logo::origin(&fixture.0.data_dir, "example-label")
                            .is_none()
                    );
                    assert_eq!(fixture.0.artwork_revision.load(Ordering::Acquire), revision);
                } else {
                    assert_eq!(reply["provider"], "manual");
                    assert_eq!(
                        aede_core::label_logo::image(&fixture.0.data_dir, "example-label", None)
                            .unwrap()
                            .bytes,
                        png
                    );
                }
                assert_eq!(
                    stores.each_ref().map(|path| std::fs::read(path).ok()),
                    before
                );
            })
            .await
            .unwrap();
            server.abort();
        });
    }
}

#[test]
fn label_logo_reads_the_same_existing_cache_as_explicit_enrichment() {
    let fixture = fixture(Some(MBID));
    let path = write_logo(&fixture);
    let catalog = fixture.0.catalog.blocking_read();
    let catalog = catalog.as_ref().unwrap();
    assert!(matches!(
        select(catalog, &fixture.0, &params()),
        Ok(Cover::Beside(source)) if source.path == path
    ));
    assert!(
        select(
            catalog,
            &fixture.0,
            &Parameters {
                kind: "cover".into(),
                ..params()
            }
        )
        .is_err()
    );
    std::fs::remove_file(path).unwrap();
    assert!(select(catalog, &fixture.0, &params()).is_err());
}

#[test]
fn label_logo_uses_identified_sources_but_never_a_name_match_or_uncertain_claim() {
    let fixture = fixture(None);
    let path = write_logo(&fixture);
    let guard = fixture.0.catalog.blocking_read();
    let catalog = guard.as_ref().unwrap();
    let entity = EntityRef::of(catalog, EntityKind::Label, 0).unwrap();
    for (confidence, available) in [
        (Confidence::Matched(70), false),
        (Confidence::Identified, true),
    ] {
        let mut sources = Sources::default();
        sources.set(SourceRecord {
            key: entity.key.clone(),
            source: aede_core::sources::MUSICBRAINZ.into(),
            source_id: Some(MBID.into()),
            fetched_at: 1,
            confidence,
            facts: Facts::Label(LabelFacts::default()),
        });
        let selected = label_logo(catalog, &sources, 0, &fixture.0.data_dir);
        assert_eq!(selected.is_some(), available);
        if let Some(selected) = selected {
            assert_eq!(selected.path, path);
        }
        if !available {
            let item = sources
                .review_items(catalog)
                .into_iter()
                .find(|item| item.entity.kind == EntityKind::Label)
                .unwrap();
            sources
                .decide(
                    catalog,
                    &item.id,
                    aede_core::sources::ReviewDecision::Accepted,
                    2,
                )
                .unwrap();
            assert!(label_logo(catalog, &sources, 0, &fixture.0.data_dir).is_some());
            sources
                .decide(
                    catalog,
                    &item.id,
                    aede_core::sources::ReviewDecision::Rejected,
                    2,
                )
                .unwrap();
            assert!(label_logo(catalog, &sources, 0, &fixture.0.data_dir).is_none());
        }
    }
    assert!(label_logo(catalog, &Sources::default(), 0, &fixture.0.data_dir).is_none());
}

#[test]
fn label_logo_refuses_path_shaped_identifiers() {
    let fixture = fixture(Some("../outside"));
    write_logo(&fixture);
    let guard = fixture.0.catalog.blocking_read();
    assert!(select(guard.as_ref().unwrap(), &fixture.0, &params()).is_err());
}

#[cfg(unix)]
#[test]
fn label_logo_refuses_symlinked_images_and_asset_directories() {
    let fixture = fixture(Some(MBID));
    let path = write_logo(&fixture);
    let outside = fixture.0.data_dir.join("outside.png");
    std::fs::rename(&path, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &path).unwrap();
    let guard = fixture.0.catalog.blocking_read();
    let catalog = guard.as_ref().unwrap();
    assert!(select(catalog, &fixture.0, &params()).is_err());
    std::fs::remove_file(&path).unwrap();
    let folder = path.parent().unwrap();
    std::fs::remove_dir(folder).unwrap();
    let other = fixture.0.data_dir.join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::rename(outside, other.join("logo.png")).unwrap();
    std::os::unix::fs::symlink(other, folder).unwrap();
    assert!(select(catalog, &fixture.0, &params()).is_err());
}

#[test]
fn label_logo_http_presence_and_local_image_agree_without_enrichment() {
    use tower::ServiceExt;
    let fixture = fixture(Some(MBID));
    let path = write_logo(&fixture);
    crate::test_support::test_runtime().block_on(async {
        let accounts = fixture.accounts();
        let principal = auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap())
            .unwrap()
            .0;
        let bearer = format!("Bearer {}", auth::session_token(&principal));
        let app = crate::router(fixture.0.clone(), "127.0.0.1:17919".parse().unwrap());
        for (route, listed) in [
            ("/api/v1/labels", true),
            ("/api/v1/label?ref=label:example-label", false),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(route)
                        .header(header::HOST, "127.0.0.1:17919")
                        .header("authorization", &bearer)
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap();
            let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                if listed {
                    &value["items"][0]["logo"]
                } else {
                    &value["logo"]
                },
                &serde_json::json!(true)
            );
        }
        let image = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/artwork?ref=label:example-label&kind=logo")
                    .header(header::HOST, "127.0.0.1:17919")
                    .header("authorization", &bearer)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(image.status(), StatusCode::OK);
        assert_eq!(image.headers()[header::CONTENT_TYPE], "image/png");
        let bytes = axum::body::to_bytes(image.into_body(), 1024 * 1024)
            .await
            .unwrap();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        std::fs::remove_file(path).unwrap();
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/label?ref=label:example-label")
                    .header(header::HOST, "127.0.0.1:17919")
                    .header("authorization", bearer)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["logo"],
            false
        );
    });
}

#[test]
fn missing_label_logo_can_be_imported_for_an_unidentified_label_only_by_an_admin() {
    use serde_json::{Value, json};
    use tower::ServiceExt;
    let fixture = fixture(None);
    crate::test_support::test_runtime().block_on(async {
        let accounts = fixture.accounts();
        let tokens: Vec<_> = ["operator", "alice"]
            .into_iter()
            .map(|name| {
                let principal =
                    auth::start_session(&fixture.0, &accounts, accounts.find(name).unwrap())
                        .unwrap()
                        .0;
                format!("Bearer {}", auth::session_token(&principal))
            })
            .collect();
        let app = crate::router(fixture.0.clone(), "127.0.0.1:17919".parse().unwrap());
        let send = |method, path, token: &str, body: String| {
            app.clone().oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header(header::HOST, "127.0.0.1:17919")
                    .header(header::AUTHORIZATION, token)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(body))
                    .unwrap(),
            )
        };
        let decode = |response: Response| async {
            let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap();
            serde_json::from_slice::<Value>(&bytes).unwrap()
        };
        let list = "/api/v1/label-logos/missing?limit=1";
        let library = "/api/v1/library";
        let import = "/api/admin/v1/label-logo";
        let png = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
        let body = json!({"reference":"label:example-label","bytes":png.as_slice()}).to_string();
        let before = decode(send("GET", list, &tokens[1], String::new()).await.unwrap()).await;
        let library_before = decode(
            send("GET", library, &tokens[1], String::new())
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(before["total"], 1);
        assert_eq!(
            before["items"][0],
            json!({
                "reference":"label:example-label","name":"Example Label","searchable":false
            })
        );
        assert_eq!(
            send("POST", import, &tokens[1], body.clone())
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        let bad = json!({"reference":"label:example-label","bytes":[1,2,3]}).to_string();
        assert_eq!(
            send("POST", import, &tokens[0], bad)
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        let response = send("POST", import, &tokens[0], body).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(decode(response).await, json!({"provider":"manual"}));
        let after = decode(send("GET", list, &tokens[1], String::new()).await.unwrap()).await;
        assert_eq!(after["total"], 0);
        let library_after = decode(
            send("GET", library, &tokens[1], String::new())
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(
            library_before["catalog_revision"], library_after["catalog_revision"],
            "publishing an image must not retire active playback"
        );
        assert_eq!(library_before["artwork_revision"], "0");
        assert_eq!(library_after["artwork_revision"], "1");
        let detail = decode(
            send(
                "GET",
                "/api/v1/label?ref=label:example-label",
                &tokens[1],
                String::new(),
            )
            .await
            .unwrap(),
        )
        .await;
        assert_eq!(detail["logo_origin"], json!({"provider":"manual"}));
        assert_eq!(detail["logo"], true);
        let image = send(
            "GET",
            "/api/v1/artwork?ref=label:example-label&kind=logo",
            &tokens[1],
            String::new(),
        )
        .await
        .unwrap();
        assert_eq!(image.status(), StatusCode::OK);
        assert_eq!(
            &axum::body::to_bytes(image.into_body(), 1024 * 1024)
                .await
                .unwrap()[..],
            png
        );

        let artist = {
            let guard = fixture.0.catalog.read().await;
            let catalog = guard.as_ref().unwrap();
            let id = catalog.releases[0].album_artist_id.unwrap();
            EntityRef::of(catalog, EntityKind::Artist, id).unwrap()
        };
        let artist_body = json!({"reference":artist.to_token(),"bytes":png.as_slice()}).to_string();
        let response = send("POST", import, &tokens[0], artist_body).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            aede_core::label_logo::retained_image(
                &fixture.0.data_dir,
                EntityKind::Artist,
                &artist.key,
                None
            )
            .unwrap()
            .bytes,
            png
        );
        assert!(
            aede_core::label_logo::retained_origin(
                &fixture.0.data_dir,
                EntityKind::Label,
                &artist.key
            )
            .is_none(),
            "an artist and a label with the same name use separate cache locations"
        );
    });
}

#[test]
fn artist_logo_is_readable_and_idempotent_through_a_musicbrainz_alias() {
    use tower::ServiceExt;

    let fixture = fixture(None);
    let path = store::catalog_path(&fixture.0.data_dir);
    let canonical = {
        let mut guard = fixture.0.catalog.blocking_write();
        let catalog = guard.as_mut().unwrap();
        let id = catalog.releases[0].album_artist_id.unwrap();
        catalog.artists[id as usize].mbid = Some(MBID.into());
        store::save_catalog_only(catalog, &path).unwrap();
        EntityRef::of(catalog, EntityKind::Artist, id)
            .unwrap()
            .to_token()
    };
    {
        let _lock = StoreLock::acquire(&fixture.0.data_dir).unwrap();
        assert!(store::sqlite::migrate(&fixture.0.data_dir).unwrap());
    }
    *fixture.0.loaded_stamp.blocking_write() = crate::runtime::storage_stamp(&path);
    *fixture.0.catalog.blocking_write() = None;
    let alias = format!("artist:mbid:{MBID}");
    assert_ne!(canonical, alias);
    crate::test_support::test_runtime().block_on(async {
        let accounts = fixture.accounts();
        let principal =
            auth::start_session(&fixture.0, &accounts, accounts.find("operator").unwrap())
                .unwrap()
                .0;
        let bearer = format!("Bearer {}", auth::session_token(&principal));
        let app = crate::router(fixture.0.clone(), "127.0.0.1:17919".parse().unwrap());
        let send = |method, route: &str, body| {
            app.clone().oneshot(
                Request::builder()
                    .method(method)
                    .uri(route)
                    .header(header::HOST, "127.0.0.1:17919")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(body))
                    .unwrap(),
            )
        };
        let png = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
        let body = serde_json::json!({"reference":alias,"bytes":png.as_slice()}).to_string();
        for _ in 0..2 {
            let response = send("POST", "/api/admin/v1/label-logo", body.clone())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
        }
        for reference in [canonical, alias] {
            let route = format!(
                "/api/v1/artwork?ref={}&kind=logo",
                crate::test_support::encoded(&reference)
            );
            let response = send("GET", &route, String::new()).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap();
            assert_eq!(&bytes[..], png);
        }
        assert!(fixture.0.catalog.read().await.is_none());
    });
}
