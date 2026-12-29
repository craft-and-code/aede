use super::*;
use crate::accounts_test_support::{ADMIN_TOKEN, Fixture, http, login};
use crate::playback_test_support::install_wav;
use crate::test_support::{encoded, start_server, test_runtime};
use aede_core::accounts;

async fn set_words(fixture: &Fixture, tag: Option<&str>, sidecar: Option<&Path>) {
    let mut guard = fixture.0.catalog.write().await;
    let file = &mut guard.as_mut().unwrap().files[0];
    file.tags.remove("lyrics");
    if let Some(tag) = tag {
        file.tags.insert("lyrics".into(), vec![tag.into()]);
    }
    file.lyrics_path = sidecar.map(|path| path.to_string_lossy().into_owned());
}

fn path(reference: &str) -> String {
    format!("/api/v1/lyrics?track={}", encoded(reference))
}

fn failure(address: SocketAddr, path: &str, token: Option<&str>, status: u16, code: &str) {
    let (actual, body, _) = http(address, "GET", path, token, "");
    assert_eq!(actual, status, "{body}");
    assert_eq!(body["error"]["code"], code, "{body}");
}

#[test]
fn native_lyrics_are_complete_own_clock_data_and_do_not_expose_a_filesystem_origin() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        std::fs::remove_file(accounts::accounts_path(&fixture.0.data_dir)).unwrap();
        let track = install_wav(&fixture, 8000).await;
        set_words(
            &fixture,
            Some("[offset:250]\n[00:03]third\n[00:01][00:02]chorus\n[00:04]\n"),
            None,
        )
        .await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let (status, body, headers) = http(address, "GET", &path(&track.reference), None, "");
        assert_eq!(status, 200, "{body}");
        assert!(headers.contains("application/json"));
        assert!(headers.contains("no-store"));
        assert_eq!(body["track"], track.reference);
        assert_eq!(body["lyrics"]["source"], "tag");
        assert_eq!(body["lyrics"]["synced"], true);
        assert_eq!(
            body["lyrics"]["lines"],
            serde_json::json!([
                {"at_ms":3250,"text":"third"},
                {"at_ms":1250,"text":"chorus"},
                {"at_ms":2250,"text":"chorus"},
                {"at_ms":4250,"text":""}
            ])
        );
        assert!(body["lyrics"].get("origin").is_none());
        assert_eq!(body["lyrics"].as_object().unwrap().len(), 3);
        server.abort();
    });
}

#[test]
fn native_lyrics_allow_all_read_roles_and_protect_the_route_when_accounts_exist() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 8000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        failure(address, &path(&track.reference), None, 401, "unauthorized");
        for username in ["operator", "alice", "auditor"] {
            let token = login(address, username);
            let (status, body, _) = http(address, "GET", &path(&track.reference), Some(&token), "");
            assert_eq!(status, 200, "{body}");
            assert_eq!(body["track"], track.reference);
            assert!(body["lyrics"].is_null());
        }
        assert_eq!(
            http(
                address,
                "GET",
                &path(&track.reference),
                Some(ADMIN_TOKEN),
                ""
            )
            .0,
            200
        );
        server.abort();
    });
}

#[test]
fn native_lyrics_refuse_unknown_duplicate_missing_and_non_track_parameters() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 8000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let valid = path(&track.reference);
        for invalid in [
            "/api/v1/lyrics".to_string(),
            "/api/v1/lyrics?track=".into(),
            "/api/v1/lyrics?track=artist:ac%2Fdc".into(),
            "/api/v1/lyrics?track=not-a-reference".into(),
            format!("{valid}&track={}", encoded(&track.reference)),
            format!("{valid}&offset=0"),
            format!("{valid}&ignored=true"),
        ] {
            failure(address, &invalid, Some(&token), 400, "invalid_query");
        }
        failure(
            address,
            "/api/v1/lyrics?track=track:missing",
            Some(&token),
            404,
            "entity_not_found",
        );
        assert_eq!(http(address, "HEAD", &valid, Some(&token), "").0, 200);
        for uri in [&valid, &format!("{valid}&summary=true")] {
            let (status, body, _) = http(address, "GET", uri, Some(&token), "{}");
            assert_eq!(status, 400, "{body}");
            assert_eq!(body["error"]["code"], "invalid_body");
        }
        let (status, body, _) = http(address, "POST", &valid, Some(&token), "{}");
        assert_eq!(status, 405, "{body}");
        assert_eq!(body["error"]["code"], "method_not_allowed");
        server.abort();
    });
}

#[test]
fn native_lyrics_read_current_adjacent_sidecars_with_tag_precedence_and_explicit_absence() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 8000).await;
        let sidecar = track.path.with_extension("LRC");
        std::fs::write(&sidecar, b"first\n\nsecond\xff").unwrap();
        set_words(&fixture, None, Some(&sidecar)).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let (_, body, _) = http(address, "GET", &path(&track.reference), Some(&token), "");
        assert_eq!(body["lyrics"]["source"], "sidecar");
        assert_eq!(body["lyrics"]["synced"], false);
        assert_eq!(
            body["lyrics"]["lines"],
            serde_json::json!([
                {"at_ms":null,"text":"first"},
                {"at_ms":null,"text":""},
                {"at_ms":null,"text":"second\u{fffd}"}
            ])
        );
        set_words(&fixture, Some("[00:01]tag words"), Some(&sidecar)).await;
        let (_, body, _) = http(address, "GET", &path(&track.reference), Some(&token), "");
        assert_eq!(body["lyrics"]["source"], "tag");
        assert_eq!(body["lyrics"]["lines"][0]["text"], "tag words");
        set_words(&fixture, Some("[ar:metadata]"), Some(&sidecar)).await;
        std::fs::write(&sidecar, "[ar:metadata]\n\n").unwrap();
        let (_, body, _) = http(address, "GET", &path(&track.reference), Some(&token), "");
        assert!(body["lyrics"].is_null());
        std::fs::remove_file(&sidecar).unwrap();
        failure(
            address,
            &path(&track.reference),
            Some(&token),
            404,
            "lyrics_unavailable",
        );
        server.abort();
    });
}

#[test]
fn native_lyrics_reject_stale_audio_and_legacy_imprecise_catalogs() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 8000).await;
        set_words(&fixture, Some("words"), None).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let expected = {
            let mut guard = fixture.0.catalog.write().await;
            guard
                .as_mut()
                .unwrap()
                .file_mtime_subseconds
                .remove(&track.path.to_string_lossy().into_owned())
                .unwrap()
        };
        failure(
            address,
            &path(&track.reference),
            Some(&token),
            409,
            "source_changed",
        );
        fixture
            .0
            .catalog
            .write()
            .await
            .as_mut()
            .unwrap()
            .file_mtime_subseconds
            .insert(
                track.path.to_string_lossy().into_owned(),
                expected.wrapping_add(1),
            );
        failure(
            address,
            &path(&track.reference),
            Some(&token),
            409,
            "source_changed",
        );
        std::fs::remove_file(&track.path).unwrap();
        failure(
            address,
            &path(&track.reference),
            Some(&token),
            404,
            "source_unavailable",
        );
        server.abort();
    });
}

#[test]
fn native_lyrics_reject_non_adjacent_or_non_regular_sidecars() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 8000).await;
        let other = fixture.0.data_dir.join("private.lrc");
        std::fs::write(&other, "private words").unwrap();
        set_words(&fixture, None, Some(&other)).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        failure(
            address,
            &path(&track.reference),
            Some(&token),
            409,
            "lyrics_changed",
        );
        std::fs::remove_file(&other).unwrap();
        for url in [
            path(&track.reference),
            format!("{}&summary=true", path(&track.reference)),
        ] {
            failure(address, &url, Some(&token), 409, "lyrics_changed");
        }
        let sidecar = track.path.with_extension("lrc");
        std::fs::create_dir(&sidecar).unwrap();
        set_words(&fixture, None, Some(&sidecar)).await;
        failure(
            address,
            &path(&track.reference),
            Some(&token),
            409,
            "lyrics_changed",
        );
        #[cfg(unix)]
        {
            std::fs::write(&other, "private words").unwrap();
            std::fs::remove_dir(&sidecar).unwrap();
            std::os::unix::fs::symlink(&other, &sidecar).unwrap();
            failure(
                address,
                &path(&track.reference),
                Some(&token),
                409,
                "lyrics_changed",
            );
        }
        server.abort();
    });
}

#[test]
fn native_lyrics_bound_input_timestamp_expansion_and_json_overhead() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 8000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        for words in [
            "x".repeat(MAX_INPUT_BYTES + 1),
            format!("{}{}", "[00:01]".repeat(1000), "x".repeat(2000)),
            format!("{}\n[00:01]Words", "[0:0]".repeat(52_000)),
        ] {
            set_words(&fixture, Some(&words), None).await;
            failure(
                address,
                &path(&track.reference),
                Some(&token),
                413,
                "lyrics_too_large",
            );
        }
        let sidecar = track.path.with_extension("lrc");
        std::fs::write(&sidecar, "x".repeat(MAX_INPUT_BYTES + 1)).unwrap();
        set_words(&fixture, None, Some(&sidecar)).await;
        failure(
            address,
            &path(&track.reference),
            Some(&token),
            413,
            "lyrics_too_large",
        );
        server.abort();
    });
}

#[test]
fn native_lyrics_share_bounded_workers_and_recheck_revocation_and_account_activation() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 8000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let identity = auth::SocketIdentity {
            session: Some(
                auth::principal(
                    &fixture.0,
                    &fixture.accounts(),
                    &token,
                    false,
                    Instant::now(),
                )
                .unwrap(),
            ),
            administrative: false,
        };
        assert!(confirm_access(&fixture.0, &identity).is_ok());
        let held = fixture.0.inspection_slots.try_acquire_many(2).unwrap();
        failure(
            address,
            &path(&track.reference),
            Some(&token),
            429,
            "inspection_busy",
        );
        assert_eq!(
            http(address, "GET", "/api/v1/status", Some(&token), "").0,
            200
        );
        drop(held);
        assert_eq!(
            http(address, "DELETE", "/api/auth/v1/session", Some(&token), "").0,
            204
        );
        assert_eq!(
            confirm_access(&fixture.0, &identity).unwrap_err().status,
            StatusCode::UNAUTHORIZED
        );
        failure(
            address,
            &path(&track.reference),
            Some(&token),
            401,
            "unauthorized",
        );
        fixture.0.catalog.write().await.take();
        failure(
            address,
            &path(&track.reference),
            Some(ADMIN_TOKEN),
            503,
            "catalog_unavailable",
        );
        server.abort();

        let anonymous = Fixture::new();
        let accounts_path = accounts::accounts_path(&anonymous.0.data_dir);
        let configured = anonymous.accounts();
        std::fs::remove_file(&accounts_path).unwrap();
        assert!(confirm_access(&anonymous.0, &auth::SocketIdentity::default()).is_ok());
        accounts::save(&configured, &accounts_path).unwrap();
        assert_eq!(
            confirm_access(&anonymous.0, &auth::SocketIdentity::default())
                .unwrap_err()
                .status,
            StatusCode::UNAUTHORIZED
        );
    });
}

#[test]
fn newly_fetched_adjacent_lyrics_are_visible_without_a_catalog_rescan() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 8000).await;
        set_words(&fixture, None, None).await;
        let original = std::fs::read(&track.path).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let detail = format!("/api/v1/track?ref={}", encoded(&track.reference));
        let summary = format!("{}&summary=true", path(&track.reference));
        assert!(
            http(address, "GET", &path(&track.reference), Some(&token), "").1["lyrics"].is_null()
        );
        for extension in ["lrc", "LRC", "LrC"] {
            let sidecar = track.path.with_extension(extension);
            std::fs::write(&sidecar, "[00:01]Fetched words").unwrap();
            let (status, body, _) = http(address, "GET", &path(&track.reference), Some(&token), "");
            assert_eq!(status, 200, "{extension}: {body}");
            assert_eq!(body["lyrics"]["source"], "sidecar", "{extension}: {body}");
            assert_eq!(body["lyrics"]["lines"][0]["text"], "Fetched words");
            for url in [&summary, &detail] {
                let (status, body, _) = http(address, "GET", url, Some(&token), "");
                assert_eq!(status, 200, "{extension}: {body}");
                let field = if url == &summary {
                    "synced"
                } else {
                    "lyrics_synced"
                };
                assert_eq!(body[field], true, "{extension}: {body}");
            }
            if extension == "lrc" {
                // Later downloads may use a different spelling while the
                // catalogue still remembers this original lowercase sidecar.
                set_words(&fixture, None, Some(&sidecar)).await;
            }
            std::fs::remove_file(sidecar).unwrap();
            let (_, body, _) = http(address, "GET", &summary, Some(&token), "");
            assert_eq!(body["available"], false, "{extension}");
        }
        assert_eq!(std::fs::read(&track.path).unwrap(), original);
        server.abort();
    });
}

#[test]
fn native_lyrics_report_an_invalid_discovered_sidecar_unless_the_track_has_words() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 8000).await;
        set_words(&fixture, None, None).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let complete = path(&track.reference);
        let summary = format!("{complete}&summary=true");
        let (_, absent, _) = http(address, "GET", &summary, Some(&token), "");
        assert_eq!(absent["available"], false);

        let sidecar = lyrics::sidecar_of(&track.path);
        std::fs::create_dir(&sidecar).unwrap();
        for url in [&complete, &summary] {
            failure(address, url, Some(&token), 409, "lyrics_changed");
        }

        set_words(&fixture, Some("[00:01]Tag words"), None).await;
        let (status, words, _) = http(address, "GET", &complete, Some(&token), "");
        assert_eq!(status, 200, "{words}");
        assert_eq!(words["lyrics"]["source"], "tag");
        let (status, timing, _) = http(address, "GET", &summary, Some(&token), "");
        assert_eq!(status, 200, "{timing}");
        assert_eq!(timing["synced"], true);

        set_words(&fixture, Some("[ar:metadata only]"), None).await;
        for url in [&complete, &summary] {
            failure(address, url, Some(&token), 409, "lyrics_changed");
        }
        std::fs::remove_dir(&sidecar).unwrap();
        std::fs::write(&sidecar, "[00:01]Sidecar words").unwrap();
        let (status, words, _) = http(address, "GET", &complete, Some(&token), "");
        assert_eq!(status, 200, "{words}");
        assert_eq!(words["lyrics"]["source"], "sidecar");
        let (status, timing, _) = http(address, "GET", &summary, Some(&token), "");
        assert_eq!(status, 200, "{timing}");
        assert_eq!(timing["synced"], true);
        server.abort();
    });
}

#[test]
fn album_and_track_report_current_lyric_timing_before_opening_words() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 8000).await;
        set_words(&fixture, None, None).await;
        let release = {
            let held = fixture.0.catalog.read().await;
            let catalog = held.as_ref().unwrap();
            let id = catalog.tracks[0].release_id.unwrap();
            EntityRef::of(catalog, EntityKind::Release, id)
                .unwrap()
                .to_token()
        };
        let album_path = format!("/api/v1/presentation/tracks?ref={}", encoded(&release));
        let track_path = format!("/api/v1/track?ref={}", encoded(&track.reference));
        let sidecar = lyrics::sidecar_of(&track.path);
        std::fs::write(&sidecar, "[00:00.25]Timed words").unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        for (tag, expected) in [(None, true), (Some("Plain tag takes precedence"), false)] {
            set_words(&fixture, tag, None).await;
            let (status, album, _) = http(address, "GET", &album_path, Some(&token), "");
            assert_eq!(status, 200, "{album}");
            let row = album["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["reference"] == track.reference)
                .unwrap();
            assert_eq!(row["lyrics_available"], true);
            assert_eq!(row["lyrics_synced"], expected);
            assert!(row.get("lyrics").is_none());
            let (status, detail, _) = http(address, "GET", &track_path, Some(&token), "");
            assert_eq!(status, 200, "{detail}");
            assert_eq!(detail["lyrics_synced"], expected);
            let (_, opened, _) = http(address, "GET", &path(&track.reference), Some(&token), "");
            assert_eq!(opened["lyrics"]["synced"], expected);
            let status_path = format!("{}&summary=true", path(&track.reference));
            let (status, summary, _) = http(address, "GET", &status_path, Some(&token), "");
            assert_eq!(status, 200);
            assert_eq!(
                summary,
                serde_json::json!({"track":track.reference, "available":true, "synced":expected})
            );
        }
        set_words(&fixture, None, Some(&sidecar)).await;
        let (_, album, _) = http(address, "GET", &album_path, Some(&token), "");
        assert_eq!(album["items"][0]["lyrics_synced"], true);
        std::fs::write(&sidecar, "Plain replacement with a different length").unwrap();
        let (_, album, _) = http(address, "GET", &album_path, Some(&token), "");
        assert_eq!(album["items"][0]["lyrics_synced"], false);
        std::fs::remove_file(sidecar).unwrap();
        let (_, detail, _) = http(address, "GET", &track_path, Some(&token), "");
        assert_eq!(detail["lyrics_available"], false);
        let status_path = format!("{}&summary=true", path(&track.reference));
        let (status, summary, _) = http(address, "GET", &status_path, Some(&token), "");
        assert_eq!(status, 200);
        assert_eq!(summary["available"], false);
        assert!(summary["synced"].is_null());
        server.abort();
    });
}

#[test]
fn a_missing_image_member_has_no_container_lyrics_in_any_view() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/data-images/bridge.iso");
        crate::playback_test_support::install_native_fixture(&fixture, source, "disc.iso").await;
        let (reference, release) = {
            let mut held = fixture.0.catalog.write().await;
            let catalog = held.as_mut().unwrap();
            let track = catalog
                .tracks
                .iter()
                .find(|track| {
                    track
                        .image_member
                        .as_ref()
                        .is_some_and(|member| member.to_ascii_lowercase().ends_with(".flac"))
                })
                .unwrap();
            let id = track.id;
            let reference = EntityRef::of(catalog, EntityKind::Track, id).unwrap();
            let member = track.image_member.clone().unwrap();
            let release = EntityRef::of(catalog, EntityKind::Release, track.release_id.unwrap())
                .unwrap()
                .to_token();
            let file_id = track.file_id;
            let file = catalog
                .files
                .iter_mut()
                .find(|file| file.id == file_id)
                .unwrap();
            file.data_image
                .as_mut()
                .unwrap()
                .entries
                .retain(|entry| entry.path != member);
            file.tags
                .insert("lyrics".into(), vec!["[00:00]Container words".into()]);
            assert!(catalog.image_entry(catalog.track(id).unwrap()).is_none());
            assert!(catalog.lyrics_of_track(id).is_none());
            (reference, release)
        };
        let (address, server) = start_server(fixture.0.clone()).await;
        let ref_token = reference.to_token();
        let request = path(&ref_token);
        let summary = format!("{request}&summary=true");
        for request in [&request, &summary] {
            failure(address, request, Some(ADMIN_TOKEN), 409, "source_changed");
        }
        for request in [
            "/api/v1/presentation/tracks?limit=200".to_owned(),
            format!("/api/v1/presentation/tracks?ref={}", encoded(&release)),
        ] {
            let (status, page, _) = http(address, "GET", &request, Some(ADMIN_TOKEN), "");
            assert_eq!(status, 200, "{page}");
            let row = page["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["reference"] == ref_token)
                .unwrap();
            assert_eq!(row["lyrics_available"], false, "{row}");
            assert!(row["lyrics_synced"].is_null(), "{row}");
        }
        server.abort();
    });
}

#[test]
fn m3_audit_image_member_lyric_hints_never_discover_the_containers_sidecar() {
    test_runtime().block_on(async {
        let mut actual = Vec::new();
        let mut expected = Vec::new();
        for (case, tag) in [
            ("absent", None),
            ("metadata", Some("[ar:Metadata only]\n[ti:No words]")),
            ("blank", Some("\n \t\n")),
            ("timed blanks", Some("[00:01]\n[00:02]")),
        ] {
            let fixture = Fixture::new();
            let state = fixture.0.clone();
            let root = state.data_dir.join("native-fixture");
            std::fs::create_dir_all(&root).unwrap();
            let ordinary = root.join("ordinary.wav");
            std::fs::write(&ordinary, crate::playback_test_support::wav_bytes(8000)).unwrap();
            let source = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../aede-core/tests/data-images/bridge.iso");
            let (image, _) =
                crate::playback_test_support::install_native_fixture(&fixture, source, "disc.iso")
                    .await;
            let (references, album) = {
                let mut held = state.catalog.write().await;
                let catalog = held.as_mut().unwrap();
                assert_eq!(catalog.tracks.len(), 3);
                let image_file = catalog
                    .files
                    .iter_mut()
                    .find(|f| f.data_image.is_some())
                    .unwrap();
                let members = &mut image_file.data_image.as_mut().unwrap().entries;
                assert_eq!(members.len(), 2);
                let mut selected = None;
                let mut with_words = None;
                for member in members {
                    member.tags.fields.remove("lyrics");
                    if member.path.to_ascii_lowercase().ends_with(".flac") {
                        selected = Some(member.path.clone());
                        if let Some(tag) = tag {
                            member.tags.insert("lyrics", tag);
                        }
                    } else {
                        with_words = Some(member.path.clone());
                        member.tags.insert("lyrics", "[00:00.25]Member words");
                    }
                }
                let selected = selected.unwrap();
                let with_words = with_words.unwrap();
                let first = catalog
                    .tracks
                    .iter()
                    .find(|t| t.image_member.as_deref() == Some(selected.as_str()))
                    .unwrap();
                let second = catalog
                    .tracks
                    .iter()
                    .find(|t| t.image_member.as_deref() == Some(with_words.as_str()))
                    .unwrap();
                let ordinary = catalog
                    .tracks
                    .iter()
                    .find(|t| t.image_member.is_none())
                    .unwrap();
                let references = [first, second, ordinary].map(|track| {
                    EntityRef::of(catalog, EntityKind::Track, track.id)
                        .unwrap()
                        .to_token()
                });
                // The real FLAC member supplies the fixture's Kind of Blue release.
                let album = EntityRef::of(catalog, EntityKind::Release, first.release_id.unwrap())
                    .unwrap()
                    .to_token();
                store::save_catalog_only(catalog, &store::catalog_path(&state.data_dir)).unwrap();
                (references, album)
            };
            // Neither sidecar was present at scan time: ordinary lookup may discover
            // its own words, while member lookup must never discover disc.lrc.
            let container_words = image.with_extension("lrc");
            let ordinary_words = ordinary.with_extension("lrc");
            std::fs::write(&container_words, "[00:00.25]Container words must not leak").unwrap();
            std::fs::write(&ordinary_words, "[00:00.25]Ordinary words").unwrap();
            let sources = [&image, &ordinary, &container_words, &ordinary_words]
                .map(|path| (path.clone(), std::fs::read(path).unwrap()));
            let legacy = store::catalog_path(&state.data_dir);
            let mut known = crate::runtime::storage_stamp(&legacy);
            let (address, server) = start_server(state.clone()).await;
            let token = login(address, "alice");
            let read = |request: &str| {
                let (status, answer, _) = http(address, "GET", request, Some(&token), "");
                assert_eq!(status, 200, "{case} {request}: {answer}");
                answer
            };
            for sqlite in [false, true] {
                if sqlite {
                    {
                        let _lock =
                            aede_core::store_lock::StoreLock::acquire(&state.data_dir).unwrap();
                        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
                    }
                    crate::runtime::refresh_catalog(&legacy, &state, &mut known, &mut None).await;
                    assert!(state.catalog.read().await.is_none());
                }
                let retained = [
                    store::catalog_path(&state.data_dir),
                    aede_core::conclusions::conclusions_path(&state.data_dir),
                    aede_core::user::user_path(&state.data_dir),
                ]
                .map(|path| {
                    let bytes = std::fs::read(&path).ok();
                    (path, bytes)
                });
                let page = read("/api/v1/presentation/tracks?limit=200");
                for (index, available) in [false, true, true].into_iter().enumerate() {
                    let row = page["items"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|row| row["reference"] == references[index])
                        .unwrap();
                    actual.push((
                        format!("{case}/sqlite={sqlite}/general/{index}"),
                        row["lyrics_available"].clone(),
                    ));
                    expected.push((
                        format!("{case}/sqlite={sqlite}/general/{index}"),
                        serde_json::json!(available),
                    ));
                    let answer = read(&path(&references[index]));
                    assert_eq!(
                        !answer["lyrics"].is_null(),
                        available,
                        "{case} sqlite={sqlite}: {answer}"
                    );
                    if available {
                        let (source, words) = if index == 1 {
                            ("tag", "Member words")
                        } else {
                            ("sidecar", "Ordinary words")
                        };
                        assert_eq!(answer["lyrics"]["source"], source);
                        assert_eq!(answer["lyrics"]["lines"][0]["text"], words);
                    }
                }
                let page = read(&format!(
                    "/api/v1/presentation/tracks?ref={}",
                    encoded(&album)
                ));
                let row = page["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| row["reference"] == references[0])
                    .unwrap();
                assert_eq!(
                    row["lyrics_available"], false,
                    "{case} sqlite={sqlite}: {row}"
                );
                assert!(row["lyrics_synced"].is_null());
                if sqlite {
                    assert!(
                        state.catalog.read().await.is_none(),
                        "indexed reads stay cold"
                    );
                }
                for (path, bytes) in retained {
                    assert_eq!(
                        std::fs::read(path).ok(),
                        bytes,
                        "read-only lyric hints preserve stores"
                    );
                }
            }
            server.abort();
            for (path, bytes) in sources {
                assert_eq!(std::fs::read(path).unwrap(), bytes);
            }
        }
        assert_eq!(actual, expected);
    });
}
