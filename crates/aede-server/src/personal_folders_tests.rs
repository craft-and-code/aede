use super::*;
use crate::accounts_test_support::{Fixture, http, login};
struct Music(PathBuf);
impl Drop for Music {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn m2_edges_audit_relative_data_paths_keep_folder_and_export_admission() {
    let fixture = Fixture::new();
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let music = Music(
        cwd.join(fixture.0.data_dir.file_name().unwrap())
            .with_extension("music"),
    );
    let album = music.0.join("Album");
    std::fs::create_dir_all(&album).unwrap();
    let root = music.0.canonicalize().unwrap();
    let private = root.join("private-data");
    std::fs::create_dir(&private).unwrap();
    aede_core::accounts::save(
        &fixture.accounts(),
        &aede_core::accounts::accounts_path(&private),
    )
    .unwrap();
    let audio = root.join("Album/opening.flac");
    let booklet = root.join("Album/booklet.txt");
    std::fs::write(
        &audio,
        include_bytes!("../../aede-core/tests/fixtures/track.flac"),
    )
    .unwrap();
    std::fs::write(&booklet, b"public booklet").unwrap();
    std::fs::write(private.join("private.txt"), b"private bytes").unwrap();
    std::fs::create_dir_all(private.join("playlists")).unwrap();
    std::fs::write(private.join("playlists/private.m3u"), b"private.flac\n").unwrap();
    std::fs::write(root.join("Album/public.m3u"), b"opening.flac\n").unwrap();
    let metadata = std::fs::metadata(&audio).unwrap();
    let mut tags = aede_core::tags::RawTags::default();
    tags.insert("title", "Opening");
    tags.insert("album", "Album");
    tags.insert("artist", "Example Player");
    tags.properties.codec = "flac".into();
    let mut catalog = aede_core::model::build(
        vec![aede_core::model::ScannedFile {
            path: audio.to_str().unwrap().into(),
            size: metadata.len(),
            mtime: aede_core::clock::mtime_seconds(&metadata),
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![root.to_str().unwrap().into()],
        42,
        &[],
    );
    catalog.file_mtime_subseconds.insert(
        audio.to_str().unwrap().into(),
        aede_core::clock::mtime_subseconds(&metadata),
    );
    let track = EntityRef::of(&catalog, EntityKind::Track, 0)
        .unwrap()
        .to_token();
    store::save_catalog_only(&catalog, &store::catalog_path(&private)).unwrap();
    *fixture.0.catalog.write().await = Some(catalog.clone());
    let relative = private.strip_prefix(&cwd).unwrap().to_path_buf();
    assert!(relative.is_relative());
    assert_eq!(relative.canonicalize().unwrap(), private);
    let scope = aede_core::folders::Scope::new(&catalog.roots, &[]).unwrap();
    let booklet_id = scope.selector_for_path(&booklet).unwrap().unwrap().0;
    let private_id = scope
        .selector_for_path(&private.join("private.txt"))
        .unwrap()
        .unwrap()
        .0;
    let original = std::fs::read(&audio).unwrap();
    for data_dir in [private.clone(), relative] {
        let relative_profile = data_dir.is_relative();
        let mut state = fixture.0.clone();
        state.data_dir = data_dir.clone();
        state.admin.as_mut().unwrap().data_dir = data_dir;
        let (address, server) = crate::test_support::start_server(state).await;
        let booklet_id = booklet_id.clone();
        let private_id = private_id.clone();
        let track = track.clone();
        tokio::task::spawn_blocking(move || {
            let token = login(address, "alice");
            let content = format!("/api/me/v1/folders/content?id={booklet_id}");
            let (roots_status, roots, _) =
                http(address, "GET", "/api/me/v1/folders", Some(&token), "");
            let (head_status, head, _) =
                http(address, "HEAD", "/api/me/v1/folders", Some(&token), "");
            let (content_status, bytes, _) = http(address, "GET", &content, Some(&token), "");
            let (content_head_status, content_head, _) =
                http(address, "HEAD", &content, Some(&token), "");
            let payload = json!({"references":[track],"extras":"all"}).to_string();
            let (plan_status, plan, _) = http(
                address,
                "POST",
                "/api/me/v1/exports/plan",
                Some(&token),
                &payload,
            );
            assert_eq!(
                (
                    roots_status,
                    head_status,
                    content_status,
                    content_head_status,
                    plan_status
                ),
                (200, 200, 200, 200, 200),
                "relative={relative_profile}, folders={roots}, content={bytes}, extras={plan}"
            );
            assert!(head.is_null());
            assert!(content_head.is_null());
            assert_eq!(bytes["bytes"], json!(b"public booklet"));
            let read = |method: &str, path: &str, expected| {
                let (status, value, _) = http(address, method, path, Some(&token), "");
                assert_eq!(
                    status, expected,
                    "relative={relative_profile}, {method} {path}: {value}"
                );
                if method == "HEAD" {
                    assert!(value.is_null());
                }
                value
            };
            let root_id = roots["roots"][0]["id"].as_str().unwrap();
            let listed = read("GET", &format!("/api/me/v1/folders?id={root_id}"), 200);
            assert_eq!(listed["entries"].as_array().unwrap().len(), 1);
            assert_eq!(listed["entries"][0]["name"], "Album");
            read("HEAD", &format!("/api/me/v1/folders?id={root_id}"), 200);
            for method in ["GET", "HEAD"] {
                read(
                    method,
                    &format!("/api/me/v1/folders?id={private_id}&resolve=true"),
                    503,
                );
                read(
                    method,
                    &format!("/api/me/v1/folders/content?id={private_id}"),
                    503,
                );
            }
            let shared = read("GET", "/api/me/v1/m3u-files", 200);
            assert_eq!(shared["total"], 1);
            assert_eq!(shared["items"][0]["filename"], "public.m3u");
            assert_eq!(plan["extras"].as_array().unwrap().len(), 1);
            assert_eq!(plan["extras"][0]["id"], booklet_id);
            assert!(!plan.to_string().contains("private.txt"));
        })
        .await
        .unwrap();
        server.abort();
    }
    assert_eq!(std::fs::read(&audio).unwrap(), original);
    assert_eq!(std::fs::read(&booklet).unwrap(), b"public booklet");
    assert_eq!(
        std::fs::read(private.join("private.txt")).unwrap(),
        b"private bytes"
    );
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
    let hidden = {
        let mut c = fixture.0.catalog.write().await;
        let c = c.as_mut().unwrap();
        c.roots = vec![music.0.to_str().unwrap().into()];
        for file in &mut c.files {
            let path = music.0.join(format!("{}.flac", file.id));
            std::fs::write(&path, b"selection metadata only").unwrap();
            file.path = path.to_str().unwrap().into();
        }
        let mut missing = c.files[0].clone();
        missing.id = 1;
        missing.path = music.0.join("missing.flac").to_str().unwrap().into();
        c.files.push(missing);
        let mut omitted = c.tracks[0].clone();
        omitted.id = 1;
        omitted.file_id = 1;
        c.tracks.push(omitted);
        c.releases[0].track_ids.push(1);
        c.recordings[0].track_ids.push(1);
        store::save_catalog_only(c, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        EntityRef::of(c, EntityKind::Track, 1).unwrap()
    };
    let owner = fixture.accounts().find("alice").unwrap().id.clone();
    let mut data = UserData::default();
    data.entry(&owner, &hidden, 1).album_hidden = true;
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    let directory = fixture.0.data_dir.clone();
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let _reader = StoreLock::try_read(&directory).unwrap();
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
        assert_eq!(value["items"].as_array().unwrap().len(), 1);
        assert_ne!(value["items"][0]["reference"], hidden.to_token());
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

#[tokio::test]
async fn a_track_names_its_file_by_selector_without_disclosing_or_guessing_a_path() {
    verify_track_file_location(false).await;
}

#[tokio::test]
async fn sqlite_track_location_works_without_loading_the_catalogue_graph() {
    verify_track_file_location(true).await;
}

async fn verify_track_file_location(sqlite: bool) {
    let fixture = Fixture::new();
    let music = Music(fixture.0.data_dir.with_extension("track-location"));
    std::fs::create_dir_all(music.0.join("Album")).unwrap();
    let root = music.0.canonicalize().unwrap();
    let audio = root.join("Album/opening.flac");
    std::fs::write(&audio, b"audio").unwrap();
    let outside = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join("elsewhere.flac");
    let scanned = |path: &Path| aede_core::model::ScannedFile {
        path: path.to_str().unwrap().into(),
        size: 5,
        mtime: 1,
        tags: Default::default(),
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    let catalog = aede_core::model::build(
        vec![scanned(&audio), scanned(&outside)],
        vec![root.to_str().unwrap().into()],
        42,
        &[],
    );
    let reference = |path: &Path| {
        let file = catalog
            .files
            .iter()
            .find(|file| Path::new(&file.path) == path);
        let track = catalog
            .tracks
            .iter()
            .find(|track| track.file_id == file.unwrap().id);
        EntityRef::of(&catalog, EntityKind::Track, track.unwrap().id)
            .unwrap()
            .to_token()
    };
    let (inside, outside) = (reference(&audio), reference(&outside));
    let catalogue_path = store::catalog_path(&fixture.0.data_dir);
    store::save_catalog_only(&catalog, &catalogue_path).unwrap();
    *fixture.0.catalog.write().await = Some(catalog);
    if sqlite {
        let mut publication = runtime::storage_stamp(&catalogue_path);
        *fixture.0.loaded_stamp.write().await = publication;
        store::sqlite::migrate(&fixture.0.data_dir).unwrap();
        runtime::refresh_catalog(&catalogue_path, &fixture.0, &mut publication, &mut None).await;
        assert!(fixture.0.catalog.read().await.is_none());
    }
    std::fs::write(
        user::user_path(&fixture.0.data_dir),
        b"invalid personal data",
    )
    .unwrap();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let read = |query: &str| {
            let route = format!("/api/me/v1/folders?{query}");
            let (status, value, _) = http(address, "GET", &route, Some(&token), "");
            (status, value)
        };
        let encoded = crate::test_support::encoded;
        let (status, found) = read(&format!("ref={}", encoded(&inside)));
        assert_eq!(status, 200, "{found}");
        assert!(
            found["path"].is_null() && found["directory"] == false,
            "{found}"
        );
        let id = found["id"].as_str().unwrap().to_owned();
        let (status, resolved) = read(&format!("id={id}&resolve=true"));
        assert_eq!(status, 200, "{resolved}");
        assert_eq!(resolved["path"].as_str(), audio.to_str());
        for query in [
            format!("ref={}&id={id}", encoded(&inside)),
            format!("ref={}&resolve=true", encoded(&inside)),
            "ref=artist%3Aanyone".into(),
        ] {
            assert_eq!(read(&query).0, 400, "{query}");
        }
        let (status, refused) = read(&format!("ref={}", encoded(&outside)));
        assert_eq!(
            (status, &refused["error"]["code"]),
            (404, &json!("library_file_missing"))
        );
        std::fs::remove_file(&audio).unwrap();
        let (status, gone) = read(&format!("ref={}", encoded(&inside)));
        assert_eq!(
            (status, &gone["error"]["code"]),
            (404, &json!("library_file_missing"))
        );
        std::fs::create_dir(&audio).unwrap();
        let (status, directory) = read(&format!("ref={}", encoded(&inside)));
        assert_eq!(
            (status, &directory["error"]["code"]),
            (404, &json!("library_file_missing"))
        );
    })
    .await
    .unwrap();
    if sqlite {
        assert!(fixture.0.catalog.read().await.is_none());
    }
    server.abort();
}
