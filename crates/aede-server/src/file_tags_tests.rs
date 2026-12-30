use super::*;
use crate::accounts_test_support::{ADMIN_TOKEN, Fixture, PASSWORD, http, login};
use crate::test_support::{start_server, test_runtime};

const ROOT: &str = "/api/admin/v1/file-tags";
fn send(address: SocketAddr, operation: &str, token: &str, body: Value) -> (u16, Value) {
    let (status, response, _) = http(
        address,
        "POST",
        &format!("{ROOT}/{operation}"),
        Some(token),
        &body.to_string(),
    );
    (status, response)
}
fn secondary(f: &Fixture) {
    let mut data = f.accounts();
    data.create("assistant", PASSWORD, accounts::Role::Administrator, 11)
        .unwrap();
    accounts::save(&data, &accounts::accounts_path(&f.0.data_dir)).unwrap();
}

#[test]
fn m2_nested_object_audit_file_tag_changes_refuse_positional_records_before_writing() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = crate::playback_test_support::install_stereo_wav(&fixture, 100).await;
        let path = track.path.canonicalize().unwrap();
        let reference = {
            let mut held = fixture.0.catalog.write().await;
            let catalog = held.as_mut().unwrap();
            catalog.files[0].path = path.to_str().unwrap().into();
            catalog.roots = vec![path.parent().unwrap().to_str().unwrap().into()];
            let reference = EntityRef::of(catalog, EntityKind::Track, 0).unwrap().to_token();
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
            reference
        };
        let original = std::fs::read(&path).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let (status, read) = send(address, "read", &admin, json!({"references":[reference]}));
        assert_eq!(status, 200, "{read}");
        let revision = read["items"][0]["snapshot"]["revision"].clone();
        let (status, reply) = send(
            address,
            "write",
            &admin,
            json!({
                "confirmed":true,
                "changes":[[reference,revision,{"title":["Reviewed song"]}]]
            }),
        );
        let after_rejected = std::fs::read(&path).unwrap();
        // Restore only the synthetic WAV before the valid named-field control.
        std::fs::write(&path, &original).unwrap();
        let (valid, accepted) = send(
            address,
            "write",
            &admin,
            json!({
                "confirmed":true,
                "changes":[{"reference":reference,"revision":revision,"fields":{"title":["Reviewed song"]}}]
            }),
        );
        server.abort();
        assert_eq!(valid, 200, "{accepted}");
        assert_eq!(status, 400, "positional file change was accepted: {reply}");
        assert_eq!(after_rejected, original, "a non-object change rewrote the WAV");
    });
}

#[test]
fn file_mutation_requires_a_named_administrator_and_secondary_primary_approval() {
    test_runtime().block_on(async {
        let f = Fixture::new();
        secondary(&f);
        let (address, server) = start_server(f.0.clone()).await;
        let user = login(address, "alice");
        let admin = login(address, "assistant");
        let primary = login(address, "operator");
        let reference = "track:/not-catalogued.wav";
        let mut body = json!({"confirmed":true,"changes":[{"reference":reference,"revision":"0".repeat(64),"fields":{"title":["Changed"]}}]});
        for token in [user.as_str(), ADMIN_TOKEN] {
            assert_ne!(send(address, "read", token, json!({"references":[reference]})).0, 200);
        }
        assert_eq!(send(address, "write", &admin, body.clone()).0, 403);
        body["approval_password"] = json!("incorrect passphrase");
        assert_eq!(send(address, "write", &admin, body.clone()).0, 403);
        body["approval_password"] = json!(PASSWORD);
        assert_eq!(send(address, "write", &admin, body.clone()).0, 400);
        assert_eq!(send(address, "write", &primary, body).0, 400);
        server.abort();
    });
}

#[test]
fn reviewed_http_write_backs_up_original_and_refuses_stale_and_unapproved_changes() {
    test_runtime().block_on(async {
        let f = Fixture::new();
        secondary(&f);
        let track = crate::playback_test_support::install_stereo_wav(&f, 100).await;
        let path = track.path.canonicalize().unwrap();
        let reference = {
            let mut guard = f.0.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.files[0].path = path.to_str().unwrap().into();
            catalog.roots = vec![path.parent().unwrap().to_str().unwrap().into()];
            let reference = EntityRef::of(catalog, EntityKind::Track, 0).unwrap().to_token();
            store::save_catalog_only(catalog, &store::catalog_path(&f.0.data_dir)).unwrap();
            reference
        };
        let original = std::fs::read(&path).unwrap();
        let (address, server) = start_server(f.0.clone()).await;
        let primary = login(address, "operator");
        let admin = login(address, "assistant");
        let (status, read) = send(address, "read", &primary, json!({"references":[reference]}));
        assert_eq!(status, 200, "{read}");
        assert_eq!(read["requires_approval"], false);
        let revision = read["items"][0]["snapshot"]["revision"].clone();
        let mut body = json!({"confirmed":true,"changes":[{"reference":reference,"revision":revision,"fields":{"title":["Reviewed song"],"comment":["Line one\nLine two"]}}]});
        assert_eq!(send(address, "write", &admin, body.clone()).0, 403);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let mut preflight = body.clone();
        preflight["changes"].as_array_mut().unwrap().push(json!({"reference":"track:missing","revision":"0".repeat(64),"fields":{"title":["Missing"]}}));
        assert_eq!(send(address, "write", &primary, preflight).0, 400);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        body["approval_password"] = json!(PASSWORD);
        let (status, result) = send(address, "write", &admin, body.clone());
        assert_eq!(status, 200, "{result}");
        assert_eq!(result["items"][0]["snapshot"]["fields"]["title"], json!(["Reviewed song"]), "{result}");
        let backup = f.0.data_dir.join("original-tag-files").join(revision.as_str().unwrap());
        assert_eq!(std::fs::read(backup).unwrap(), original);
        let written = std::fs::read(&path).unwrap();
        assert_eq!(send(address, "write", &primary, body).0, 400);
        assert_eq!(std::fs::read(&path).unwrap(), written);
        let next_revision = &result["items"][0]["snapshot"]["revision"];
        let next = json!({"confirmed":true,"changes":[{"reference":reference,
            "revision":next_revision,"fields":{"title":["A second review"]}}]});
        assert_eq!(send(address, "write", &admin, next.clone()).0, 403);
        assert_eq!(std::fs::read(&path).unwrap(), written);
        let (status, finished) = send(address, "write", &primary, next);
        assert_eq!(status, 200, "{finished}");
        assert_eq!(finished["items"][0]["snapshot"]["fields"]["title"], json!(["A second review"]));
        server.abort();
    });
}

#[test]
fn videos_are_album_scoped_stable_and_unsupported_containers_are_explicitly_read_only() {
    test_runtime().block_on(async {
        let f=Fixture::new();let track=crate::playback_test_support::install_stereo_wav(&f,100).await;
        let folder=track.path.parent().unwrap().canonicalize().unwrap();
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/tag-edit-fixtures/tag-edit-video.mp4"),folder.join("concert.mp4")).unwrap();
        std::fs::write(folder.join("bonus.webm"),b"\x1a\x45\xdf\xa3video fixture").unwrap();
        for extension in ["mkv","webm","avi","multichannel.mkv"] {
            std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../aede-core/tests/tag-edit-fixtures/tag-edit-video.{extension}")),folder.join(format!("native.{extension}"))).unwrap();
        }
        let references={
            let mut held=f.0.catalog.write().await;let catalog=held.as_mut().unwrap();
            catalog.roots=vec![folder.to_str().unwrap().into()];catalog.releases[0].folder=folder.to_str().unwrap().into();
            let album=EntityRef::of(catalog,EntityKind::Release,0).unwrap().to_token();
            let videos=aede_core::booklets::AlbumSource::new(catalog,&catalog.releases[0]).unwrap().videos().unwrap();
            store::save_catalog_only(catalog,&store::catalog_path(&f.0.data_dir)).unwrap();
            videos.into_iter().map(|video|format!("video:{album}#{}",video.selection_key)).collect::<Vec<_>>()
        };
        assert_eq!(references.len(),6);
        let(address,server)=start_server(f.0.clone()).await;let primary=login(address,"operator");
        let (status,body)=send(address,"read",&primary,json!({"references":references}));assert_eq!(status,200,"{body}");
        let rows=body["items"].as_array().unwrap();assert_eq!(rows.len(),6,"{body}");
        let movie=rows.iter().find(|r|r["file_name"]=="concert.mp4").unwrap();
        assert!(movie["read_only"].is_null());
        assert!(rows.iter().find(|r|r["file_name"]=="bonus.webm").unwrap()["read_only"].is_string());
        for movie in rows.iter().filter(|row| row["read_only"].is_null()) {
        let change=json!({"confirmed":true,"changes":[{"reference":movie["reference"],"revision":movie["snapshot"]["revision"],"fields":{"title":["Reviewed video"]}}]});
        let (status,saved)=send(address,"write",&primary,change);assert_eq!(status,200,"{saved}");assert_eq!(saved["items"][0]["snapshot"]["fields"]["title"],json!(["Reviewed video"]));
        let (status,reloaded)=send(address,"read",&primary,json!({"references":[movie["reference"]]}));
        assert_eq!(status,200);assert_eq!(reloaded["items"][0]["snapshot"]["fields"]["title"],json!(["Reviewed video"]));
        }
        server.abort();
    });
}

#[test]
fn catalogue_tag_preview_never_opens_the_media_or_supplies_a_writable_revision() {
    test_runtime().block_on(async {
        let f=Fixture::new();let track=crate::playback_test_support::install_stereo_wav(&f,100).await;
        let path=track.path.canonicalize().unwrap();
        let reference={
            let mut guard=f.0.catalog.write().await;let catalog=guard.as_mut().unwrap();
            catalog.files[0].path=path.to_string_lossy().into();catalog.roots=vec![path.parent().unwrap().to_string_lossy().into()];
            catalog.files[0].tags=std::collections::BTreeMap::from([
                ("title".into(),vec!["Cached title".into()]),("album".into(),vec!["Cached album".into()]),
                ("tracknumber".into(),vec!["3".into()]),("tracktotal".into(),vec!["12".into()])
            ]);
            let reference=EntityRef::of(catalog,EntityKind::Track,0).unwrap().to_token();
            store::save_catalog_only(catalog,&store::catalog_path(&f.0.data_dir)).unwrap();reference
        };
        // An unavailable source must still have a useful catalogue-only preview.
        std::fs::rename(&path,path.with_extension("temporarily-unavailable")).unwrap();
        let (address,server)=start_server(f.0.clone()).await;let primary=login(address,"operator");let reader=login(address,"alice");
        assert_ne!(send(address,"read",&reader,json!({"references":[reference],"cached":true})).0,200);
        let (status,result)=send(address,"read",&primary,json!({"references":[reference],"cached":true}));
        assert_eq!(status,200,"{result}");assert_eq!(result["items"][0]["cached"],true);
        assert_eq!(result["items"][0]["snapshot"]["fields"]["title"],json!(["Cached title"]));
        assert_eq!(result["items"][0]["snapshot"]["fields"]["track"],json!(["3/12"]));
        assert!(result["items"][0]["snapshot"]["revision"].is_null());
        let (_,fresh)=send(address,"read",&primary,json!({"references":[reference]}));
        assert!(fresh["items"].as_array().unwrap().is_empty());assert_eq!(fresh["errors"].as_array().unwrap().len(),1);
        let (status,_)=send(address,"write",&primary,json!({"confirmed":true,"changes":[{"reference":reference,"revision":null,"fields":{"title":["Must not write"]}}]}));
        assert_eq!(status,400);
        server.abort();
    });
}

#[test]
fn fresh_tag_reads_replace_stale_catalogue_values_and_later_changes_refuse_publication() {
    test_runtime().block_on(async {
        let f = Fixture::new();
        let track = crate::playback_test_support::install_stereo_wav(&f, 100).await;
        let path = track.path.canonicalize().unwrap();
        let reference = {
            let mut held = f.0.catalog.write().await;
            let catalog = held.as_mut().unwrap();
            catalog.files[0].path = path.to_string_lossy().into();
            catalog.files[0].tags = Fields::from([("title".into(), vec!["Stale catalogue title".into()])]);
            catalog.roots = vec![path.parent().unwrap().to_string_lossy().into()];
            let reference = EntityRef::of(catalog, EntityKind::Track, 0).unwrap().to_token();
            store::save_catalog_only(catalog, &store::catalog_path(&f.0.data_dir)).unwrap();
            reference
        };
        let current = tag_edit::read(&path).unwrap();
        let actual = tag_edit::Prepared::new(&path, &current.revision, &Fields::from([
            ("title".into(), vec!["Actual file title".into()]),
        ])).unwrap().publish(&f.0.data_dir.join("external-editor-backup"), || Ok(())).unwrap();
        let (address, server) = start_server(f.0.clone()).await;
        let primary = login(address, "operator");
        let (status, cached) = send(address, "read", &primary, json!({"references":[reference],"cached":true}));
        assert_eq!(status, 200, "{cached}");
        assert_eq!(cached["items"][0]["snapshot"]["fields"]["title"], json!(["Stale catalogue title"]));
        assert!(cached["items"][0]["snapshot"]["revision"].is_null());
        let (status, fresh) = send(address, "read", &primary, json!({"references":[reference]}));
        assert_eq!(status, 200, "{fresh}");
        assert_eq!(fresh["items"][0]["snapshot"]["fields"]["title"], json!(["Actual file title"]));
        assert_eq!(fresh["items"][0]["snapshot"]["revision"], actual.revision);
        let mut changed = std::fs::read(&path).unwrap();
        let last = changed.len() - 1;
        changed[last] ^= 1;
        std::fs::write(&path, &changed).unwrap();
        let (status, _) = send(address, "write", &primary, json!({"confirmed":true,"changes":[{
            "reference":reference,"revision":actual.revision,"fields":{"title":["Reviewed title"]}
        }]}));
        assert_eq!(status, 400);
        assert_eq!(std::fs::read(&path).unwrap(), changed);
        assert!(!f.0.data_dir.join("original-tag-files").exists());
        server.abort();
    });
}

#[cfg(feature = "fetch")]
#[test]
fn acoustic_routes_require_a_named_admin_and_refuse_invalid_requests_without_provider_access() {
    test_runtime().block_on(async {
        let f = Fixture::new();
        let (address, server) = start_server(f.0.clone()).await;
        let user = login(address, "alice");
        for token in [&user, ADMIN_TOKEN] {
            assert_ne!(
                send(
                    address,
                    "identify",
                    token,
                    json!({"operation":"editions","recording_id":"invalid"})
                )
                .0,
                200
            );
        }
        let primary = login(address, "operator");
        assert_eq!(
            send(
                address,
                "identify",
                &primary,
                json!({"operation":"editions","recording_id":"invalid"})
            )
            .0,
            400
        );
        assert_eq!(
            send(
                address,
                "identify",
                &primary,
                json!({"operation":"analyze","reference":"video:invalid"})
            )
            .0,
            400
        );
        server.abort();
    });
}

#[test]
fn reviewed_batch_rejects_repeated_paths_and_reports_only_the_committed_prefix() {
    test_runtime().block_on(async {
        let f = Fixture::new();
        let wav = crate::playback_test_support::install_stereo_wav(&f, 100).await;
        let audio = wav.path.canonicalize().unwrap();
        let folder = audio.parent().unwrap();
        let clip = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../aede-core/tests/tag-edit-fixtures/tag-edit-video.mp4");
        for name in ["first.mp4", "last.mp4"] {
            std::fs::copy(&clip, folder.join(name)).unwrap();
        }
        let references = {
            let mut held = f.0.catalog.write().await;
            let catalog = held.as_mut().unwrap();
            catalog.files[0].path = audio.to_str().unwrap().into();
            catalog.roots = vec![folder.to_str().unwrap().into()];
            catalog.releases[0].folder = folder.to_str().unwrap().into();
            let album = EntityRef::of(catalog, EntityKind::Release, 0)
                .unwrap()
                .to_token();
            let track = EntityRef::of(catalog, EntityKind::Track, 0)
                .unwrap()
                .to_token();
            let videos = aede_core::booklets::AlbumSource::new(catalog, &catalog.releases[0])
                .unwrap()
                .videos()
                .unwrap();
            let video = |name| {
                let key = &videos
                    .iter()
                    .find(|v| v.name == name)
                    .unwrap()
                    .selection_key;
                format!("video:{album}#{key}")
            };
            store::save_catalog_only(catalog, &store::catalog_path(&f.0.data_dir)).unwrap();
            [video("first.mp4"), track, video("last.mp4")]
        };
        let original = std::fs::read(&audio).unwrap();
        let movie = std::fs::read(clip).unwrap();
        let (address, server) = start_server(f.0.clone()).await;
        let admin = login(address, "operator");
        let (status, read) = send(address, "read", &admin, json!({"references":references}));
        assert_eq!(status, 200, "{read}");
        let changes: Vec<_> = read["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                json!({
                    "reference":row["reference"],"revision":row["snapshot"]["revision"],
                    "fields":{"title":["Verified title"]}
                })
            })
            .collect();
        let write = |changes: Value| {
            send(
                address,
                "write",
                &admin,
                json!({"confirmed":true,"changes":changes}),
            )
        };
        let backups = f.0.data_dir.join("original-tag-files");
        let (status, denied) = write(json!([changes[0], changes[1], changes[0]]));
        assert_eq!(status, 400, "{denied}");
        assert!(
            denied.to_string().contains("duplicate file in batch"),
            "{denied}"
        );
        assert!(!backups.exists());
        assert_eq!(std::fs::read(folder.join("first.mp4")).unwrap(), movie);

        // A damaged original for item two must stop publication before item three.
        std::fs::create_dir(&backups).unwrap();
        let damaged = backups.join(changes[1]["revision"].as_str().unwrap());
        std::fs::write(&damaged, b"damaged").unwrap();
        let (status, partial) = write(json!(changes));
        server.abort();
        assert_eq!(status, 200, "{partial}");
        assert!(partial["error"].is_string());
        assert_eq!(partial["rescan_required"], true);
        assert_eq!(partial["items"].as_array().unwrap().len(), 1);
        assert_eq!(partial["items"][0]["reference"], references[0]);
        assert_eq!(
            std::fs::read(backups.join(changes[0]["revision"].as_str().unwrap())).unwrap(),
            movie
        );
        assert_ne!(std::fs::read(folder.join("first.mp4")).unwrap(), movie);
        assert_eq!(std::fs::read(&audio).unwrap(), original);
        assert_eq!(std::fs::read(damaged).unwrap(), b"damaged");
        assert_eq!(std::fs::read(folder.join("last.mp4")).unwrap(), movie);
    });
}
