use super::*;
use crate::accounts_test_support::{Fixture, http, login};
struct Music(PathBuf);
impl Drop for Music {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn sqlite_folder_metadata_and_contents_leave_the_catalogue_cold() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let music = Music(state.data_dir.with_extension("music"));
    let excluded = music.0.join("Excluded");
    std::fs::create_dir_all(&excluded).unwrap();
    std::fs::write(music.0.join("booklet.txt"), b"booklet").unwrap();
    std::fs::write(excluded.join("private.txt"), b"private").unwrap();
    let legacy = store::catalog_path(&state.data_dir);
    {
        let mut catalog = state.catalog.blocking_write();
        let catalog = catalog.as_mut().unwrap();
        catalog.roots = vec![music.0.to_str().unwrap().into()];
        catalog.excluded = vec![excluded.to_str().unwrap().into()];
        store::save_catalog_only(catalog, &legacy).unwrap();
    }
    let mut publication = runtime::storage_stamp(&legacy);
    *state.loaded_stamp.blocking_write() = publication;
    store::sqlite::migrate(&state.data_dir).unwrap();
    runtime.block_on(runtime::refresh_catalog(
        &legacy,
        state,
        &mut publication,
        &mut None,
    ));
    assert!(state.catalog.blocking_read().is_none());
    let (address, server) = runtime.block_on(crate::test_support::start_server(state.clone()));
    let alice = login(address, "alice");
    let (status, roots, _) = http(address, "GET", "/api/me/v1/folders", Some(&alice), "");
    assert_eq!(status, 200, "{roots}");
    assert!(state.catalog.blocking_read().is_none());
    let root = roots["roots"][0]["id"].as_str().unwrap();
    let (status, page, _) = http(
        address,
        "GET",
        &format!("/api/me/v1/folders?id={root}"),
        Some(&alice),
        "",
    );
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["entries"].as_array().unwrap().len(), 1);
    let file = page["entries"][0]["id"].as_str().unwrap();
    let content = format!("/api/me/v1/folders/content?id={file}");
    let (status, bytes, _) = http(address, "GET", &content, Some(&alice), "");
    assert_eq!(status, 200, "{bytes}");
    assert_eq!(bytes["bytes"], json!(b"booklet"));
    assert!(state.catalog.blocking_read().is_none());
    let revision = bytes["revision"].as_str().unwrap();
    std::fs::write(music.0.join("booklet.txt"), b"revised booklet").unwrap();
    let (status, changed, _) = http(
        address,
        "GET",
        &format!("{content}&offset=1&revision={revision}"),
        Some(&alice),
        "",
    );
    assert_eq!(status, 409, "{changed}");
    let (status, fresh, _) = http(address, "GET", &content, Some(&alice), "");
    assert_eq!(status, 200, "{fresh}");
    assert_ne!(fresh["revision"], revision);
    assert_eq!(fresh["bytes"], json!(b"revised booklet"));
    assert!(state.catalog.blocking_read().is_none());
    let owner = fixture.accounts().find("alice").unwrap().id.clone();
    let mut rules = aede_core::parental::ParentalStore::default();
    rules
        .set_policy(
            &owner,
            serde_json::from_value(crate::parental_test_support::policy(vec!["artist:ac/dc"]))
                .unwrap(),
            0,
        )
        .unwrap();
    rules
        .save(&aede_core::parental::path(&state.data_dir))
        .unwrap();
    for route in ["/api/me/v1/folders", &content] {
        let (status, value, _) = http(address, "GET", route, Some(&alice), "");
        assert_eq!(status, 403, "{value}");
        assert_eq!(value["error"]["code"], "parental_artist_blocked");
        assert!(state.catalog.blocking_read().is_none());
    }
    server.abort();
}

#[tokio::test]
async fn queued_folder_play_waits_for_preparation_capacity_and_refuses_retired_owners() {
    for revoke in [false, true] {
        let fixture = Fixture::new();
        let music = Music(fixture.0.data_dir.with_extension("music"));
        std::fs::create_dir_all(&music.0).unwrap();
        let roots = {
            let mut guard = fixture.0.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.roots = vec![music.0.to_str().unwrap().into()];
            for file in &mut catalog.files {
                let path = music.0.join(format!("{}.flac", file.id));
                std::fs::write(&path, b"selection metadata only").unwrap();
                file.path = path.to_str().unwrap().into();
            }
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
            catalog.roots.clone()
        };
        let root = folders::Scope::new(&roots, &[]).unwrap().roots()[0]
            .id
            .clone();
        let mut accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let mut request = Request::builder()
            .uri("/api/me/v1/folders/playback")
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(json!({"ids":[root]}).to_string()))
            .unwrap();
        request.extensions_mut().insert(principal);
        let capacity = fixture.0.playback_preparation_slots.available_permits();
        let held = fixture
            .0
            .playback_preparation_slots
            .clone()
            .acquire_many_owned(capacity.try_into().unwrap())
            .await
            .unwrap();
        let mut pending = Box::pin(playback(State(fixture.0.clone()), request));
        std::future::poll_fn(|cx| {
            assert!(pending.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        if revoke {
            accounts.revoke("alice", 20).unwrap();
            aede_core::accounts::save(
                &accounts,
                &aede_core::accounts::accounts_path(&fixture.0.data_dir),
            )
            .unwrap();
        }
        drop(held);
        let result = pending.await;
        if revoke {
            assert_eq!(result.unwrap_err().code, "unauthorized");
        } else {
            assert!(!result.unwrap().0["items"].as_array().unwrap().is_empty());
        }
        assert_eq!(
            fixture.0.playback_preparation_slots.available_permits(),
            capacity
        );
    }
}

#[tokio::test]
async fn authenticated_folders_list_real_auxiliary_files_and_resolve_current_paths() {
    let fixture = Fixture::new();
    let music = Music(fixture.0.data_dir.with_extension("music"));
    std::fs::create_dir_all(music.0.join("Album")).unwrap();
    std::fs::write(music.0.join("Album/Digital Booklet.pdf"), b"unchanged").unwrap();
    fixture.0.catalog.write().await.as_mut().unwrap().roots =
        vec![music.0.to_str().unwrap().into()];
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        assert_eq!(http(address, "GET", "/api/me/v1/folders", None, "").0, 401);
        let token = login(address, "alice");
        let (status, value, _) = http(address, "GET", "/api/me/v1/folders", Some(&token), "");
        assert_eq!(status, 200, "{value}");
        let root = value["roots"][0]["id"].as_str().unwrap();
        let (status, page, _) = http(
            address,
            "GET",
            &format!("/api/me/v1/folders?id={root}"),
            Some(&token),
            "",
        );
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["entries"][0]["kind"], "directory");
        assert!(page["entries"][0].get("size").is_none());
        let album = page["entries"][0]["id"].as_str().unwrap();
        let (status, page, _) = http(
            address,
            "GET",
            &format!("/api/me/v1/folders?id={album}"),
            Some(&token),
            "",
        );
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["entries"][0]["kind"], "pdf");
        let pdf = page["entries"][0]["id"].as_str().unwrap();
        let (status, target, _) = http(
            address,
            "GET",
            &format!("/api/me/v1/folders?id={pdf}&resolve=true"),
            Some(&token),
            "",
        );
        assert_eq!(status, 200, "{target}");
        let (status, content, _) = http(
            address,
            "GET",
            &format!("/api/me/v1/folders/content?id={pdf}"),
            Some(&token),
            "",
        );
        assert_eq!(status, 200, "{content}");
        assert_eq!(content["bytes"], serde_json::json!(b"unchanged".to_vec()));
        assert!(content["nextOffset"].is_null());
        assert_eq!(
            http(
                address,
                "GET",
                &format!("/api/me/v1/folders/content?id={pdf}"),
                None,
                ""
            )
            .0,
            401
        );
        assert_eq!(
            http(
                address,
                "GET",
                &format!("/api/me/v1/folders/content?id={root}"),
                Some(&token),
                ""
            )
            .0,
            400
        );
        assert_eq!(
            std::fs::read(target["path"].as_str().unwrap()).unwrap(),
            b"unchanged"
        );
        assert_eq!(
            http(
                address,
                "GET",
                &format!("/api/me/v1/folders?id={root}.2e2e2f736563726574"),
                Some(&token),
                ""
            )
            .0,
            400
        );
        assert_eq!(
            http(
                address,
                "GET",
                "/api/me/v1/folders?path=/private",
                Some(&token),
                ""
            )
            .0,
            400
        );
    })
    .await
    .unwrap();
    server.abort();
}
#[tokio::test]
async fn directory_playback_uses_indexed_references_without_returning_arbitrary_files() {
    let fixture = Fixture::new();
    let music = Music(fixture.0.data_dir.with_extension("music"));
    std::fs::create_dir_all(&music.0).unwrap();
    {
        let mut c = fixture.0.catalog.write().await;
        let c = c.as_mut().unwrap();
        c.roots = vec![music.0.to_str().unwrap().into()];
        for file in &mut c.files {
            let path = music.0.join(format!("{}.flac", file.id));
            std::fs::write(&path, b"selection metadata only").unwrap();
            file.path = path.to_str().unwrap().into();
        }
        store::save_catalog_only(c, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    }
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let (_, roots, _) = http(address, "GET", "/api/me/v1/folders", Some(&token), "");
        let root = roots["roots"][0]["id"].as_str().unwrap();
        let body = json!({"ids":[root]}).to_string();
        let (status, value, _) = http(
            address,
            "POST",
            "/api/me/v1/folders/playback",
            Some(&token),
            &body,
        );
        assert_eq!(status, 200, "{value}");
        assert!(!value["items"].as_array().unwrap().is_empty());
        assert!(
            value["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["reference"].as_str().unwrap().starts_with("track:"))
        );
        assert_eq!(
            http(
                address,
                "POST",
                "/api/me/v1/folders/playback",
                Some(&token),
                r#"{"ids":[],"path":"/private"}"#
            )
            .0,
            400
        );
    })
    .await
    .unwrap();
    server.abort();
}

#[tokio::test]
async fn private_application_data_and_supervised_accounts_cannot_be_browsed() {
    let fixture = Fixture::new();
    fixture.0.catalog.write().await.as_mut().unwrap().roots =
        vec![fixture.0.data_dir.to_str().unwrap().into()];
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let (_, roots, _) = http(address, "GET", "/api/me/v1/folders", Some(&token), "");
        let root = roots["roots"][0]["id"].as_str().unwrap();
        assert_eq!(
            http(
                address,
                "GET",
                &format!("/api/me/v1/folders?id={root}"),
                Some(&token),
                ""
            )
            .0,
            503
        );
        let admin = login(address, "operator");
        crate::parental_test_support::save_policy(
            address,
            &admin,
            "alice",
            crate::parental_test_support::policy(vec![]),
        );
        assert_eq!(
            http(address, "GET", "/api/me/v1/folders", Some(&token), "").0,
            403
        );
    })
    .await
    .unwrap();
    server.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn denied_directory_is_locked_in_its_parent_and_returns_a_specific_forbidden_error() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    let music = Music(fixture.0.data_dir.with_extension("music"));
    let denied = music.0.join("Denied");
    std::fs::create_dir_all(&denied).unwrap();
    fixture.0.catalog.write().await.as_mut().unwrap().roots =
        vec![music.0.to_str().unwrap().into()];
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let (_, roots, _) = http(address, "GET", "/api/me/v1/folders", Some(&token), "");
        let root = roots["roots"][0]["id"].as_str().unwrap();
        std::fs::set_permissions(&denied, std::fs::Permissions::from_mode(0o000)).unwrap();
        let actually_denied = std::fs::read_dir(&denied).is_err();
        let (status, parent, _) = http(
            address,
            "GET",
            &format!("/api/me/v1/folders?id={root}"),
            Some(&token),
            "",
        );
        let id = parent["entries"][0]["id"].as_str().unwrap();
        let (refused, detail, _) = http(
            address,
            "GET",
            &format!("/api/me/v1/folders?id={id}"),
            Some(&token),
            "",
        );
        std::fs::set_permissions(&denied, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(status, 200);
        if actually_denied {
            assert_eq!(parent["entries"][0]["readable"], false);
            assert_eq!(refused, 403, "{detail}");
            assert_eq!(detail["error"]["code"], "library_folder_denied");
        }
    })
    .await
    .unwrap();
    server.abort();
}
