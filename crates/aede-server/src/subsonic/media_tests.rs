use super::*;

#[test]
fn image_member_song_properties_match_the_original_bytes_served_to_subsonic_clients() {
    use crate::subsonic::test_support::{json_request, key, request};
    use aede_core::{model::EntityKind, user};

    let runtime = crate::test_support::test_runtime();
    let mut differences = Vec::new();
    for image in [false, true] {
        let fixture = crate::accounts_test_support::Fixture::new();
        let path = if image {
            runtime
                .block_on(crate::playback_test_support::install_native_fixture(
                    &fixture,
                    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("../aede-core/tests/data-images/bridge.iso"),
                    "album.iso",
                ))
                .0
        } else {
            runtime
                .block_on(crate::playback_test_support::install_wav(&fixture, 400))
                .path
        };
        let source_bytes = std::fs::read(&path).unwrap();
        let rows = runtime.block_on(async {
            let catalog = fixture.0.catalog.read().await;
            let catalog = catalog.as_ref().unwrap();
            assert_eq!(catalog.tracks.len(), if image { 2 } else { 1 });
            catalog
                .tracks
                .iter()
                .map(|track| {
                    let file = catalog.file(track.file_id).unwrap();
                    let (bytes, properties) = if image {
                        let member = catalog.image_entry(track).unwrap();
                        let mut reader =
                            aede_core::data_image::Reader::open(&path, &member.selection())
                                .unwrap();
                        let mut bytes = Vec::new();
                        reader.read_to_end(&mut bytes).unwrap();
                        assert_eq!(bytes.len() as u64, member.size);
                        assert_ne!(member.size, file.size);
                        (bytes, member.tags.properties.clone())
                    } else {
                        (source_bytes.clone(), file.properties.clone())
                    };
                    let (content_type, suffix) = match properties.container.as_str() {
                        "flac" => ("audio/flac", "flac"),
                        "wav" => ("audio/wav", "wav"),
                        other => panic!("unexpected fixture container: {other}"),
                    };
                    (
                        super::super::opaque_id(catalog, EntityKind::Track, track.id).unwrap(),
                        user::EntityRef::of(catalog, EntityKind::Track, track.id).unwrap(),
                        bytes,
                        content_type,
                        suffix,
                        properties.bitrate_kbps,
                        track.duration_ms.map(|duration| duration / 1000),
                    )
                })
                .collect::<Vec<_>>()
        });
        let token = key(&fixture, "alice");
        let owner = fixture.accounts().find("alice").unwrap().id.clone();
        let user_path = user::user_path(&fixture.0.data_dir);
        let mut data = user::UserData::default();
        data.entry(&owner, &rows[0].1, 1).note = Some("Retained private note".into());
        user::save(&data, &user_path).unwrap();
        let original_user = std::fs::read(&user_path).unwrap();
        let (address, server) =
            runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
        for (id, _, bytes, mime, suffix, bitrate, duration) in rows {
            let value = json_request(
                address,
                &format!("/rest/getSong?apiKey={token}&v=1.16.1&c=test&f=json&id={id}"),
            );
            assert_eq!(value["subsonic-response"]["status"], "ok");
            let song = &value["subsonic-response"]["song"];
            let expected = serde_json::json!({
                "size":bytes.len(), "contentType":mime, "suffix":suffix,
                "bitRate":bitrate, "duration":duration,
            });
            for field in ["size", "contentType", "suffix", "bitRate", "duration"] {
                if song[field] != expected[field] {
                    differences.push(format!(
                        "image={image}, {suffix}, {field}: expected {}, got {}",
                        expected[field], song[field]
                    ));
                }
            }
            for operation in ["stream", "download"] {
                let (status, headers, body) = request(
                    address,
                    "GET",
                    &format!("/rest/{operation}?apiKey={token}&v=1.16.1&c=test&id={id}&format=raw"),
                    "",
                    "",
                );
                assert_eq!(status, 200, "{headers}");
                let headers = headers.to_ascii_lowercase();
                assert!(
                    headers
                        .lines()
                        .any(|line| line == format!("content-type: {mime}"))
                );
                assert!(
                    headers
                        .lines()
                        .any(|line| line == format!("content-length: {}", bytes.len()))
                );
                assert!(
                    headers
                        .lines()
                        .any(|line| line == "cache-control: no-store")
                );
                assert_eq!(body, bytes);
            }
        }
        assert_eq!(std::fs::read(&path).unwrap(), source_bytes);
        assert_eq!(std::fs::read(&user_path).unwrap(), original_user);
        server.abort();
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn shutdown_during_catalogue_preparation_cannot_start_an_original_transfer() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut late = Vec::new();
        for bearer in [true, false] {
            let fixture = crate::accounts_test_support::Fixture::new();
            let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
            let identity = if bearer {
                let accounts = fixture.accounts();
                let (principal, _) = crate::auth::start_session(
                    &fixture.0,
                    &accounts,
                    accounts.find("alice").unwrap(),
                )
                .unwrap();
                MediaIdentity::Session(principal)
            } else {
                let token = crate::subsonic::test_support::key(&fixture, "alice");
                let identity = authentication::authenticate(
                    &fixture.0,
                    &super::super::Parameters::from_pairs(&[("apiKey", &token)]),
                )
                .await
                .unwrap();
                MediaIdentity::Key(identity)
            };
            let _shutdown_observer = fixture.0.shutdown.subscribe();
            let catalog = fixture.0.catalog.write().await;
            let mut response = Box::pin(response_for(
                fixture.0.clone(),
                identity,
                EntityRef::parse_token(&installed.reference).unwrap(),
                HeaderMap::new(),
                true,
                None,
            ));
            let (release, worker) = crate::test_support::hold_blocking_worker().await;
            std::future::poll_fn(|context| {
                assert!(response.as_mut().poll(context).is_pending());
                Poll::Ready(())
            })
            .await;
            // Complete admission, then leave the transfer waiting for the catalogue.
            drop(release);
            worker.await.unwrap();
            tokio::task::spawn_blocking(|| ()).await.unwrap();
            std::future::poll_fn(|context| {
                assert!(response.as_mut().poll(context).is_pending());
                Poll::Ready(())
            })
            .await;
            fixture.0.shutdown.send(()).unwrap();
            drop(catalog);
            if let Ok(response) = response.await {
                let bytes = axum::body::to_bytes(response.into_body(), 1_000_000)
                    .await
                    .unwrap();
                late.push((bearer, bytes.len()));
            }
            tokio::time::timeout(Duration::from_secs(1), async {
                while fixture.0.playback_slots.available_permits() != crate::MAX_PLAYBACKS {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            assert!(!aede_core::user::user_path(&fixture.0.data_dir).exists());
        }
        assert!(
            late.is_empty(),
            "transfers started after server shutdown: {late:?}"
        );
    });
}

#[test]
fn cancelled_export_confirmations_retain_bounded_worker_admission() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = crate::accounts_test_support::Fixture::new();
        let accounts = fixture.accounts();
        let (principal, _) =
            crate::auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap())
                .unwrap();
        let identity = MediaIdentity::Session(principal);
        let capacity = fixture.0.parental.read_slots.available_permits();
        let (release, worker) = crate::test_support::hold_blocking_worker().await;
        let mut pending = Vec::new();
        for _ in 0..capacity {
            let mut confirmation = Box::pin(identity.recheck(&fixture.0));
            std::future::poll_fn(|context| {
                assert!(confirmation.as_mut().poll(context).is_pending());
                Poll::Ready(())
            })
            .await;
            pending.push(confirmation);
        }
        // Retiring HTTP waiters must not retire their queued filesystem reads.
        drop(pending);
        let retained = fixture.0.parental.read_slots.available_permits();
        let excess =
            tokio::time::timeout(Duration::from_millis(100), identity.recheck(&fixture.0)).await;
        drop(release);
        worker.await.unwrap();
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        assert!(
            matches!(excess, Ok(Err(_))),
            "excess confirmations must be refused instead of queueing more workers"
        );
        assert_eq!(retained, 0, "cancelled reads must retain their admission");
        assert_eq!(fixture.0.parental.read_slots.available_permits(), capacity);
        assert!(identity.recheck(&fixture.0).await.is_ok());
        assert!(!aede_core::user::user_path(&fixture.0.data_dir).exists());
    });
}

#[test]
fn revocation_and_shutdown_stop_full_queues_without_releasing_the_slot_early() {
    crate::test_support::test_runtime().block_on(async {
        for (revoke, frames) in [(true, 400), (true, 131_072), (false, 131_072)] {
            let fixture = crate::accounts_test_support::Fixture::new();
            let installed = crate::playback_test_support::install_wav(&fixture, frames).await;
            let token = crate::subsonic::test_support::key(&fixture, "alice");
            let accounts = fixture.accounts();
            let account = accounts.find("alice").unwrap();
            let identity = Identity {
                owner: account.id.clone(),
                username: account.username.clone(),
                role: account.role,
                key_id: token.split_once('.').unwrap().0.into(),
                epoch: accounts.epoch().into(),
                revision: account.revision(),
            };
            let source = {
                let catalog = fixture.0.catalog.read().await;
                source_from_catalog(
                    catalog.as_ref().unwrap(),
                    &EntityRef::parse_token(&installed.reference).unwrap(),
                )
                .unwrap()
            };
            let size = source.file.size;
            let queued = usize::try_from(size.div_ceil(CHUNK_BYTES as u64))
                .unwrap()
                .min(QUEUED_CHUNKS);
            let before = std::fs::read(&source.path).unwrap();
            let permit = fixture
                .0
                .playback_slots
                .clone()
                .try_acquire_owned()
                .unwrap();
            let opened = open_source(source, permit).unwrap();
            let body = original_body(
                opened,
                ByteRange {
                    start: 0,
                    length: size,
                    partial: false,
                },
                fixture.0.clone(),
                identity.clone(),
                fixture.0.shutdown.subscribe(),
            );
            tokio::time::timeout(Duration::from_secs(1), async {
                while body.receiver.len() != queued {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("the bounded HTTP queue must fill while its consumer pauses");
            assert_eq!(
                fixture.0.playback_slots.available_permits(),
                crate::MAX_PLAYBACKS - 1
            );
            if revoke {
                let mut accounts = fixture.accounts();
                accounts.revoke_api_key("alice", &identity.key_id).unwrap();
                aede_core::accounts::save(
                    &accounts,
                    &aede_core::accounts::accounts_path(&fixture.0.data_dir),
                )
                .unwrap();
            } else {
                fixture.0.shutdown.send(()).unwrap();
            }
            tokio::time::timeout(Duration::from_secs(2), async {
                while !body.cancelled.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("revocation and shutdown must be observed even with a full queue");
            assert_eq!(
                fixture.0.playback_slots.available_permits(),
                crate::MAX_PLAYBACKS - 1,
                "buffered response lifetime keeps its admission slot"
            );
            assert!(
                axum::body::to_bytes(Body::new(body), 1_000_000)
                    .await
                    .is_err(),
                "queued original bytes must not be released after access stops"
            );
            tokio::time::timeout(Duration::from_secs(2), async {
                while fixture.0.playback_slots.available_permits() != crate::MAX_PLAYBACKS {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("the cancelled producer must release its slot after it exits");
            assert_eq!(std::fs::read(&installed.path).unwrap(), before);
            assert!(
                aede_core::user::load(&aede_core::user::user_path(&fixture.0.data_dir))
                    .unwrap()
                    .is_none()
            );
        }
    });
}

#[cfg(unix)]
#[test]
fn replacing_the_path_during_a_transfer_is_detected_even_with_matching_size_and_mtime() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = crate::accounts_test_support::Fixture::new();
        let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
        let source = {
            let catalog = fixture.0.catalog.read().await;
            source_from_catalog(
                catalog.as_ref().unwrap(),
                &EntityRef::parse_token(&installed.reference).unwrap(),
            )
            .unwrap()
        };
        let size = source.file.size;
        let permit = fixture
            .0
            .playback_slots
            .clone()
            .try_acquire_owned()
            .unwrap();
        let mut opened = open_source(source, permit).unwrap();
        let bytes = std::fs::read(&installed.path).unwrap();
        let modified = opened.file.metadata().unwrap().modified().unwrap();
        std::fs::rename(&installed.path, fixture.0.data_dir.join("original.wav")).unwrap();
        std::fs::write(&installed.path, bytes).unwrap();
        File::options()
            .write(true)
            .open(&installed.path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert!(validate_source(&opened.source).is_ok());
        let (sender, mut receiver) = mpsc::channel(1);
        let result = tokio::task::spawn_blocking(move || {
            read_original(
                &mut opened,
                ByteRange {
                    start: 0,
                    length: size,
                    partial: false,
                },
                sender,
                Arc::new(AtomicBool::new(false)),
            )
        })
        .await
        .unwrap();
        assert!(
            result.is_err(),
            "the original descriptor must still identify the catalogued path"
        );
        assert!(receiver.recv().await.is_none());
    });
}

#[test]
fn opening_an_original_refuses_changed_files_and_source_links() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = crate::accounts_test_support::Fixture::new();
        let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
        let source = {
            let catalog = fixture.0.catalog.read().await;
            source_from_catalog(
                catalog.as_ref().unwrap(),
                &EntityRef::parse_token(&installed.reference).unwrap(),
            )
            .unwrap()
        };
        let reserve = || {
            fixture
                .0
                .playback_slots
                .clone()
                .try_acquire_owned()
                .unwrap()
        };
        assert!(open_source(source.clone(), reserve()).is_ok());
        let original = std::fs::read(&installed.path).unwrap();
        std::fs::write(&installed.path, b"changed").unwrap();
        assert!(open_source(source.clone(), reserve()).is_err());
        #[cfg(unix)]
        {
            let replacement = fixture.0.data_dir.join("replacement.wav");
            std::fs::write(&replacement, original).unwrap();
            std::fs::remove_file(&installed.path).unwrap();
            std::os::unix::fs::symlink(&replacement, &installed.path).unwrap();
            assert!(open_source(source, reserve()).is_err());
        }
        #[cfg(not(unix))]
        let _ = original;
        assert_eq!(
            fixture.0.playback_slots.available_permits(),
            crate::MAX_PLAYBACKS
        );
    });
}
