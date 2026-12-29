use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::playback_test_support::{
    ServerFrame, Socket, assert_guarded_pcm, install_wav, upgrade, upgraded_socket, wav_bytes,
};
use crate::test_support::{start_server, test_runtime};
use aede_core::clock;
use aede_core::store;
use aede_core::store_lock::StoreLock;
use aede_core::user;
use std::io::{ErrorKind, Read};
use std::time::Duration;

fn start(socket: &mut Socket, reference: &str) {
    socket.send_text(
        &serde_json::json!({
            "type": "start",
            "track": reference,
            "normalize": "off",
        })
        .to_string(),
    );
}

async fn saved_play(fixture: &Fixture) -> Play {
    for _ in 0..80 {
        if let Ok(Some(data)) = user::load(&user::user_path(&fixture.0.data_dir))
            && let Some(play) = data.plays.last()
        {
            return play.clone();
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("playback history was not saved");
}

async fn assert_no_saved_play(fixture: &Fixture) {
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        user::load(&user::user_path(&fixture.0.data_dir))
            .expect("read history")
            .is_none()
    );
}

async fn replace_catalog_source(fixture: &Fixture) {
    let path = fixture.0.data_dir.join("replacement.wav");
    std::fs::write(&path, wav_bytes(400)).expect("write replacement WAV");
    let metadata = std::fs::metadata(&path).expect("replacement WAV metadata");
    let path_text = path.to_string_lossy().into_owned();
    let mut guard = fixture.0.catalog.write().await;
    let catalog = guard.as_mut().expect("fixture catalog");
    let file = catalog.files.first_mut().expect("sample file");
    let old_path = std::mem::replace(&mut file.path, path_text.clone());
    file.size = metadata.len();
    file.mtime = clock::mtime_seconds(&metadata);
    catalog.file_mtime_subseconds.remove(&old_path);
    catalog
        .file_mtime_subseconds
        .insert(path_text, clock::mtime_subseconds(&metadata));
    store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir))
        .expect("save replacement catalog");
}

#[test]
fn m3_audit_submillisecond_streams_preserve_coverage_without_recorded_messages() {
    test_runtime().block_on(async {
        let mut failures = Vec::new();
        for queue in [false, true] {
            for source_frames in [1_u32, 8] {
                let fixture = Fixture::new();
                let installed = install_wav(&fixture, source_frames).await;
                let original = std::fs::read(&installed.path).unwrap();
                let reference = EntityRef::parse_token(&installed.reference).unwrap();
                let owner = fixture.accounts().find("alice").unwrap().id.clone();
                {
                    let catalog = fixture.0.catalog.read().await;
                    let mut data = UserData::default();
                    aede_core::listen_later::set(catalog.as_ref().unwrap(), &mut data, &owner, &reference, true, 1).unwrap();
                    let _writer = StoreLock::acquire(&fixture.0.data_dir).unwrap();
                    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
                }
                let (address, server) = start_server(fixture.0.clone()).await;
                let token = login(address, "alice");
                let mut socket = upgraded_socket(address, &token);
                let request = if queue {
                    serde_json::json!({"type":"start","tracks":[installed.reference,installed.reference],"normalize":"off"})
                } else {
                    serde_json::json!({"type":"start","track":installed.reference,"normalize":"off"})
                };
                socket.send_text(&request.to_string());
                let mut consumed = 0_u64;
                let mut eof = false;
                let mut confirmations = Vec::new();
                loop {
                    match socket.next() {
                        ServerFrame::Binary(bytes) => {
                            assert_eq!(bytes.len() % 4, 0);
                            consumed += (bytes.len() / 4) as u64;
                            socket.send_text(&serde_json::json!({"type":"ack","frames":consumed}).to_string());
                        }
                        ServerFrame::Text(frame) => match frame["type"].as_str().unwrap() {
                            "format" => {
                                assert_eq!(frame["sample_rate"], 8000);
                                assert_eq!(frame["channels"], 1);
                            }
                            "eof" => {
                                assert_eq!(frame["frames"], consumed);
                                eof = true;
                            }
                            "recorded" => {
                                assert!(eof);
                                confirmations.push(frame);
                            }
                            "track" | "track_end" => assert!(queue),
                            _ => panic!("unexpected playback message: {frame}"),
                        },
                        ServerFrame::Close => {
                            socket.close();
                            break;
                        }
                    }
                }
                assert!(eof);
                let occurrences = if queue { 2 } else { 1 };
                assert_eq!(consumed, u64::from(source_frames) * occurrences);
                let data = user::load(&user::user_path(&fixture.0.data_dir)).unwrap().unwrap();
                let expected_records = if source_frames == 1 { 0 } else { occurrences as usize };
                assert_eq!(data.plays.len(), expected_records);
                assert_eq!(data.play_count(&owner, &reference), expected_records as u32);
                assert!(data.listen_later.completed.iter().any(|entry| entry.owner == owner && entry.reference == installed.reference), "acknowledged microsecond coverage must remain persistent");
                if confirmations.len() != expected_records || confirmations.iter().any(|frame| frame["ms_played"] != 1) {
                    failures.push(format!("queue={queue}, frames={source_frames}: expected {expected_records} actual-listen confirmations, got {confirmations:?}"));
                }
                assert_eq!(std::fs::read(&installed.path).unwrap(), original);
                server.abort();
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn websocket_streams_guarded_pcm_and_records_only_fully_acknowledged_eof() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        // At 8 kHz mono, a 32 KiB transport chunk would hold 8,192 frames.
        // This fixture crosses the one-second (8,000-frame) acknowledgement
        // window, so a producer must split/back-pressure rather than deadlock.
        let installed = install_wav(&fixture, 16_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let owner = fixture
            .accounts()
            .find("alice")
            .expect("alice account")
            .id
            .clone();
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &installed.reference);

        let format = match socket.next() {
            ServerFrame::Text(frame) => frame,
            _ => panic!("format frame"),
        };
        assert_eq!(format["type"], "format");
        assert_eq!(format["encoding"], "f32le");
        assert_eq!(format["sample_rate"], 8_000);
        assert_eq!(format["channels"], 1);
        assert_eq!(format["max_unacknowledged_frames"], 8_000);
        assert_eq!(format["pcm_integrity"], "sha256");
        let mut digest = aede_audio::integrity::TransportDigest::new(0, 4).unwrap();
        let mut acknowledged = 0_u64;
        // Do not acknowledge the first full window. The server must not put a
        // 16,001st frame on the socket until this acknowledgement arrives.
        while acknowledged < 8_000 {
            let ServerFrame::Binary(bytes) = socket.next() else {
                panic!("PCM block before acknowledgement window fills");
            };
            digest.push(0, &bytes).unwrap();
            assert_guarded_pcm(&bytes);
            let frames = u64::try_from(bytes.len() / 4).expect("PCM frame count");
            assert!(acknowledged + frames <= 8_000);
            if acknowledged == 0 {
                let first = f32::from_le_bytes(bytes[..4].try_into().expect("first sample"));
                assert!((first - (8_000.0 / 32_768.0)).abs() < f32::EPSILON);
            }
            acknowledged += frames;
        }
        assert_eq!(acknowledged, 8_000);
        assert!(socket.buffered.is_empty(), "no PCM may bypass the window");
        let (status, _, _) = http(address, "GET", "/api/auth/v1/session", Some(&token), "");
        assert_eq!(
            status, 200,
            "ordinary requests stay responsive while paused"
        );
        socket
            .stream
            .set_read_timeout(Some(Duration::from_millis(750)))
            .expect("short back-pressure timeout");
        let mut probe = [0_u8; 1];
        let failure = socket
            .stream
            .read(&mut probe)
            .expect_err("server must wait for an acknowledgement");
        assert!(matches!(
            failure.kind(),
            ErrorKind::WouldBlock | ErrorKind::TimedOut
        ));
        socket
            .stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("restore read timeout");
        socket.send_text(&serde_json::json!({"type": "ack", "frames": acknowledged}).to_string());
        let mut saw_eof = false;
        loop {
            match socket.next() {
                ServerFrame::Binary(bytes) => {
                    digest.push(0, &bytes).unwrap();
                    assert_guarded_pcm(&bytes);
                    assert!(bytes.len() / 4 <= 8_000);
                    acknowledged += u64::try_from(bytes.len() / 4).unwrap();
                    socket.send_text(
                        &serde_json::json!({"type": "ack", "frames": acknowledged}).to_string(),
                    );
                }
                ServerFrame::Text(frame) if frame["type"] == "eof" => {
                    assert_eq!(frame["frames"], acknowledged);
                    assert_eq!(frame["pcm_sha256"], digest.digest());
                    if let Some(report) = frame.get("source_integrity") {
                        aede_audio::integrity::validate_source_json(report).unwrap();
                    }
                    saw_eof = true;
                }
                ServerFrame::Text(frame) if frame["type"] == "recorded" => {
                    assert!(saw_eof);
                    assert_eq!(frame["ms_played"], 2_000);
                    assert_eq!(frame["completed"], true);
                    break;
                }
                ServerFrame::Text(frame) => panic!("unexpected text frame {frame}"),
                ServerFrame::Close => panic!("closed before listen was recorded"),
            }
        }
        let play = saved_play(&fixture).await;
        assert_eq!(play.track.to_token(), installed.reference);
        assert_eq!(play.ms_played, 2_000);
        assert_eq!(play.position_ms, Some(2_000));
        assert!(play.completed);
        let history = user::load(&user::user_path(&fixture.0.data_dir))
            .expect("read history")
            .expect("saved history");
        assert_eq!(history.plays.len(), 1);
        assert_eq!(history.plays[0].owner, owner);
        assert_eq!(history.play_count(&owner, &play.track), 1);
        server.abort();
    });
}

#[test]
fn invalid_acknowledgement_stops_the_websocket_without_recording_a_listen() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 400).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &installed.reference);
        assert!(matches!(socket.next(), ServerFrame::Text(_)));
        let frames = match socket.next() {
            ServerFrame::Binary(bytes) => u64::try_from(bytes.len() / 4).unwrap(),
            _ => panic!("PCM block"),
        };
        socket.send_text(&serde_json::json!({"type": "ack", "frames": frames + 1}).to_string());
        loop {
            match socket.next() {
                ServerFrame::Text(frame) if frame["type"] == "error" => {
                    assert_eq!(frame["code"], "invalid_ack");
                    break;
                }
                ServerFrame::Text(_) | ServerFrame::Binary(_) => {}
                ServerFrame::Close => panic!("closed before invalid acknowledgement error"),
            }
        }
        assert!(
            user::load(&user::user_path(&fixture.0.data_dir))
                .expect("read history")
                .is_none()
        );
        server.abort();
    });
}

#[test]
fn partial_acknowledgement_records_an_incomplete_listen_when_the_client_closes() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 400).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &installed.reference);
        assert!(matches!(socket.next(), ServerFrame::Text(_)));
        assert!(matches!(socket.next(), ServerFrame::Binary(_)));
        socket.send_text(r#"{"type":"ack","frames":8}"#);
        // Let the server consume the ordered acknowledgement before the close
        // is sent on this raw TCP test transport.
        tokio::time::sleep(Duration::from_millis(50)).await;
        // A watcher or a concurrent personal-data write may briefly own the
        // store lock exactly when a client closes. The bounded retry keeps the
        // valid partial listen rather than dropping it immediately.
        let lock = StoreLock::acquire(&fixture.0.data_dir).expect("hold store lock");
        socket.close();
        drop(socket);
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(lock);

        let play = saved_play(&fixture).await;
        assert_eq!(play.track.to_token(), installed.reference);
        assert_eq!(play.ms_played, 1);
        assert!(!play.completed);
        server.abort();
    });
}

#[test]
fn revocation_after_a_partial_acknowledgement_stops_streaming_and_drops_the_listen() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 16_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &installed.reference);
        assert!(matches!(socket.next(), ServerFrame::Text(_)));
        assert!(matches!(socket.next(), ServerFrame::Binary(_)));
        socket.send_text(r#"{"type":"ack","frames":8}"#);
        let (status, _, _) = http(address, "DELETE", "/api/auth/v1/session", Some(&token), "");
        assert_eq!(status, 204);
        loop {
            match socket.next() {
                ServerFrame::Text(frame) if frame["type"] == "error" => {
                    assert_eq!(frame["code"], "authentication_expired");
                    break;
                }
                ServerFrame::Text(_) | ServerFrame::Binary(_) => {}
                ServerFrame::Close => panic!("closed before revocation error"),
            }
        }
        assert_no_saved_play(&fixture).await;
        server.abort();
    });
}

#[test]
fn replacement_catalog_source_is_not_attributed_after_a_partial_acknowledgement() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 400).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &installed.reference);
        assert!(matches!(socket.next(), ServerFrame::Text(_)));
        assert!(matches!(socket.next(), ServerFrame::Binary(_)));
        socket.send_text(r#"{"type":"ack","frames":8}"#);
        replace_catalog_source(&fixture).await;
        socket.close();
        drop(socket);

        assert_no_saved_play(&fixture).await;
        server.abort();
    });
}

#[test]
fn auditor_and_changed_sources_are_refused_before_pcm_is_sent() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 400).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let auditor = login(address, "auditor");
        let (_, response, _) = upgrade(address, &auditor);
        assert!(response.starts_with("HTTP/1.1 403"), "{response}");

        std::fs::write(&installed.path, [0_u8; 12]).expect("replace source");
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &installed.reference);
        match socket.next() {
            ServerFrame::Text(frame) => {
                assert_eq!(frame["type"], "error");
                assert_eq!(frame["code"], "source_changed");
            }
            _ => panic!("source change error"),
        }
        assert!(
            user::load(&user::user_path(&fixture.0.data_dir))
                .expect("read history")
                .is_none()
        );
        server.abort();
    });
}

#[test]
fn acknowledgements_cannot_regress_or_exceed_the_sent_window() {
    let now = Instant::now();
    let progressed = now + Duration::from_secs(1);
    let mut acknowledgements = Acknowledgements::with_window(10);
    acknowledgements.sent(10, now).expect("sent frames");
    assert_eq!(acknowledgements.available(), 0);
    assert_eq!(acknowledgements.deadline(), Some(now + ACK_TIMEOUT));
    assert!(
        acknowledgements
            .acknowledge(5, progressed)
            .expect("partial acknowledgement")
    );
    assert_eq!(acknowledgements.deadline(), Some(progressed + ACK_TIMEOUT));
    assert!(
        !acknowledgements
            .acknowledge(5, now + Duration::from_secs(2))
            .expect("duplicate acknowledgement")
    );
    assert_eq!(acknowledgements.deadline(), Some(progressed + ACK_TIMEOUT));
    assert_eq!(acknowledgements.available(), 5);
    assert_eq!(
        acknowledgements.acknowledge(4, now).unwrap_err().code,
        "invalid_ack"
    );
    assert_eq!(
        acknowledgements.acknowledge(11, now).unwrap_err().code,
        "invalid_ack"
    );
    assert_eq!(acknowledgements.deadline(), Some(progressed + ACK_TIMEOUT));
    acknowledgements.acknowledge(10, progressed).unwrap();
    assert!(acknowledgements.deadline().is_none());
    assert_eq!(frames_to_milliseconds(7, 8_000), 0);
    assert_eq!(frames_to_milliseconds(8, 8_000), 1);
}

#[test]
fn shutdown_interrupts_pcm_catalogue_selection_before_the_writer_releases_it() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let reference = EntityRef::parse_token(&installed.reference).unwrap();
        let references = [reference];
        let writer = fixture.0.catalog.write().await;
        let _shutdown = fixture.0.shutdown.subscribe();
        let mut selection = Box::pin(current_sources(&fixture.0, &references));
        std::future::poll_fn(|context| {
            assert!(selection.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        fixture.0.shutdown.send(()).unwrap();
        let outcome = tokio::time::timeout(Duration::from_millis(500), selection.as_mut()).await;
        // Release the writer even on the old blocking implementation, so the
        // failing regression cannot strand a worker during runtime teardown.
        drop(writer);
        if outcome.is_err() {
            let _ = selection.await;
        }
        assert!(
            matches!(
                outcome,
                Ok(Err(StreamFailure {
                    code: "server_shutdown",
                    ..
                }))
            ),
            "shutdown must interrupt a catalogue wait before any PCM source is admitted"
        );
        assert!(!user::user_path(&fixture.0.data_dir).exists());
    });
}

#[test]
fn pcm_catalogue_selection_has_a_deadline_while_the_writer_remains_active() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let references = [EntityRef::parse_token(&installed.reference).unwrap()];
        let writer = fixture.0.catalog.write().await;
        let mut selection = Box::pin(current_sources(&fixture.0, &references));
        let outcome = tokio::time::timeout(
            SOURCE_READY_TIMEOUT + Duration::from_secs(2),
            selection.as_mut(),
        )
        .await;
        drop(writer);
        if outcome.is_err() {
            let _ = selection.await;
        }
        assert!(
            matches!(
                outcome,
                Ok(Err(StreamFailure {
                    code: "source_unavailable",
                    ..
                }))
            ),
            "catalogue acquisition must observe the source-readiness budget"
        );
        assert!(!user::user_path(&fixture.0.data_dir).exists());
    });
}

#[test]
fn cancelling_pcm_catalogue_selection_does_not_leave_a_blocking_worker_waiting() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let references = [EntityRef::parse_token(&installed.reference).unwrap()];
        let writer = fixture.0.catalog.write().await;
        let mut selection = Box::pin(current_sources(&fixture.0, &references));
        std::future::poll_fn(|context| {
            assert!(selection.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        drop(selection);
        let mut probe = tokio::task::spawn_blocking(|| ());
        let available = tokio::time::timeout(Duration::from_millis(500), &mut probe).await;
        drop(writer);
        if available.is_err() {
            probe.await.unwrap();
        }
        assert!(
            matches!(available, Ok(Ok(()))),
            "a cancelled catalogue wait must not strand the blocking pool"
        );
        assert!(!user::user_path(&fixture.0.data_dir).exists());
    });
}

#[test]
fn cancelling_queued_pcm_selection_releases_the_catalogue_for_publication() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let references = [EntityRef::parse_token(&installed.reference).unwrap()];
        let (release, worker) = crate::test_support::hold_blocking_worker().await;
        let mut selection = Box::pin(current_sources(&fixture.0, &references));
        std::future::poll_fn(|context| {
            assert!(selection.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        drop(selection);
        let publication_ready = fixture.0.catalog.try_write().is_ok();
        drop(release);
        worker.await.unwrap();
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        assert!(
            publication_ready,
            "cancelled queued work must release its catalogue snapshot before a worker is available"
        );
        assert!(!user::user_path(&fixture.0.data_dir).exists());
    });
}

#[test]
fn shutdown_retires_queued_pcm_selection_without_waiting_for_a_blocking_worker() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let references = [EntityRef::parse_token(&installed.reference).unwrap()];
        let (release, worker) = crate::test_support::hold_blocking_worker().await;
        let mut selection = Box::pin(current_sources(&fixture.0, &references));
        std::future::poll_fn(|context| {
            assert!(selection.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        fixture.0.shutdown.send(()).unwrap();
        let outcome = tokio::time::timeout(Duration::from_millis(500), selection.as_mut()).await;
        let publication_ready = fixture.0.catalog.try_write().is_ok();
        // Always release and drain the held worker before asserting, including
        // when the old implementation ignores shutdown during this queue wait.
        drop(release);
        worker.await.unwrap();
        if outcome.is_err() {
            let _ = selection.await;
        }
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        assert!(
            matches!(
                outcome,
                Ok(Err(StreamFailure {
                    code: "server_shutdown",
                    ..
                }))
            ),
            "shutdown must retire queued source preparation before a worker is available"
        );
        assert!(
            publication_ready,
            "shutdown must release the queued snapshot"
        );
        assert!(!user::user_path(&fixture.0.data_dir).exists());
    });
}

#[test]
fn shutdown_refuses_prepared_pcm_sources_before_the_waiter_resumes() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let references = [EntityRef::parse_token(&installed.reference).unwrap()];
        let (release, worker) = crate::test_support::hold_blocking_worker().await;
        let mut selection = Box::pin(current_sources(&fixture.0, &references));
        std::future::poll_fn(|context| {
            assert!(selection.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        drop(release);
        worker.await.unwrap();
        // Complete preparation without polling its caller. Both the completed
        // result and shutdown must be ready when that caller resumes.
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        fixture.0.shutdown.send(()).unwrap();
        assert!(matches!(
            selection.await,
            Err(StreamFailure {
                code: "server_shutdown",
                ..
            })
        ));
        assert!(fixture.0.catalog.try_write().is_ok());
        assert!(!user::user_path(&fixture.0.data_dir).exists());
    });
}

#[test]
fn full_playback_admission_and_ack_windows_remain_cancellable_during_shutdown() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 24_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut sockets = Vec::new();
        for _ in 0..MAX_PLAYBACKS {
            let mut socket = upgraded_socket(address, &token);
            start(&mut socket, &installed.reference);
            let ServerFrame::Text(format) = socket.next() else {
                panic!("format must precede audio");
            };
            assert_eq!(format["type"], "format");
            let mut received = 0;
            while received < 8_000 {
                let ServerFrame::Binary(bytes) = socket.next() else {
                    panic!("unacknowledged audio must fill only its bounded window");
                };
                received += bytes.len() / 4;
            }
            assert_eq!(received, 8_000);
            sockets.push(socket);
        }
        assert_eq!(fixture.0.playback_slots.available_permits(), 0);
        let (refused, response, _) = upgrade(address, &token);
        assert!(response.starts_with("HTTP/1.1 503"), "{response}");
        drop(refused);
        fixture.0.shutdown.send(()).unwrap();
        for mut socket in sockets {
            let ServerFrame::Text(failure) = socket.next() else {
                panic!("shutdown must interrupt a full acknowledgement window");
            };
            assert_eq!(failure["type"], "error");
            assert_eq!(failure["code"], "server_shutdown");
            assert!(matches!(socket.next(), ServerFrame::Close));
        }
        for _ in 0..80 {
            if fixture.0.playback_slots.available_permits() == MAX_PLAYBACKS {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(fixture.0.playback_slots.available_permits(), MAX_PLAYBACKS);
        assert_no_saved_play(&fixture).await;
        server.abort();
    });
}

#[test]
fn playback_start_refuses_unknown_duplicate_and_unusable_settings() {
    for input in [
        r#"{"type":"start","track":"track:x","seek":10}"#,
        r#"{"type":"start","track":"track:x","track":"track:y"}"#,
        r#"{"type":"start","track":"track:x","type":"start"}"#,
        r#"{"type":"ack","frames":0}"#,
        r#"{"type":"start","track":"release:x"}"#,
        r#"{"type":"start","track":"track:"}"#,
        r#"{"type":"start","track":"track:x","sample_rate":7999}"#,
        r#"{"type":"start","track":"track:x","sample_rate":384001}"#,
        r#"{"type":"start","track":"track:x","sample_rate":8000.5}"#,
        r#"{"type":"start","track":"track:x","bass":12.1}"#,
        r#"{"type":"start","track":"track:x","treble":-12.1}"#,
        r#"{"type":"start","track":"track:x","bass":1e100}"#,
        r#"{"type":"start","track":"track:x","normalize":"automatic"}"#,
        r#"{"type":"start"}"#,
        r#"{"type":"start","tracks":[]}"#,
        r#"{"type":"start","tracks":["release:x"]}"#,
        r#"{"type":"start","track":"track:x","tracks":["track:x"]}"#,
        r#"{"type":"start","tracks":["track:x"],"tracks":["track:y"]}"#,
        r#"{"type":"start","track":null,"tracks":["track:x"]}"#,
        r#"{"type":"start","track":"track:x","tracks":null}"#,
    ] {
        let failure = match Start::parse(input) {
            Ok(_) => panic!("unusable start was accepted: {input}"),
            Err(failure) => failure,
        };
        assert_eq!(failure.code, "invalid_start", "{input}");
    }
    for rate in [8_000, 192_000, 352_800, 384_000] {
        let parsed = Start::parse(
            &serde_json::json!({
                "type": "start", "track": "track:x", "sample_rate": rate,
                "normalize": "album", "bass": -12, "treble": 12,
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(parsed.output_rate, Some(rate));
        assert_eq!(parsed.normalize, Mode::Album);
    }
}

#[test]
fn finite_queue_start_preserves_duplicates_and_bounds_occurrences() {
    let accepted = Start::parse(
        &serde_json::json!({
            "type": "start", "tracks": vec!["track:x"; MAX_QUEUE_TRACKS],
        })
        .to_string(),
    )
    .expect("maximum finite queue");
    assert!(accepted.queue);
    assert_eq!(accepted.references.len(), MAX_QUEUE_TRACKS);
    assert!(
        accepted
            .references
            .iter()
            .all(|reference| reference.to_token() == "track:x")
    );
    let over_limit = serde_json::json!({
        "type": "start", "tracks": vec!["track:x"; MAX_QUEUE_TRACKS + 1],
    })
    .to_string();
    assert!(Start::parse(&over_limit).is_err());
    let legacy = Start::parse(r#"{"type":"start","track":"track:x"}"#).unwrap();
    assert!(!legacy.queue);
    assert_eq!(legacy.references.len(), 1);
}

#[test]
fn client_dsp_headroom_requires_one_native_clock_pcm_source_without_saved_profile() {
    let base = serde_json::json!({"type":"start","track":"track:x","client_dsp":true});
    assert!(Start::parse(&base.to_string()).unwrap().client_dsp);
    for (key, value) in [
        ("sample_rate", serde_json::json!(48000)),
        ("bass", serde_json::json!(1)),
        ("dsd_output", serde_json::json!("dop")),
        ("profile", serde_json::json!("saved")),
        ("client_dsp", serde_json::Value::Null),
    ] {
        let mut input = base.clone();
        input[key] = value;
        assert!(Start::parse(&input.to_string()).is_err(), "{key}");
    }
    assert!(Start::parse(r#"{"type":"start","tracks":["track:x"],"client_dsp":true}"#).is_err());
}

#[test]
fn alac_layout_assumption_requires_an_explicit_boolean_and_pcm() {
    let mut input = serde_json::json!({"type":"start","track":"track:x"});
    assert!(!Start::parse(&input.to_string()).unwrap().assume_alac_layout);
    input["assume_alac_layout"] = serde_json::json!(true);
    assert!(Start::parse(&input.to_string()).unwrap().assume_alac_layout);
    input["dsd_output"] = serde_json::json!("dop");
    assert!(Start::parse(&input.to_string()).is_err());
    input["dsd_output"] = serde_json::json!("pcm");
    for invalid in [
        serde_json::Value::Null,
        serde_json::json!(1),
        serde_json::json!("true"),
        serde_json::json!([]),
    ] {
        input["assume_alac_layout"] = invalid;
        assert!(Start::parse(&input.to_string()).is_err());
    }
}

#[test]
fn playback_source_snapshots_preserve_identity_without_large_raw_tags() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 80).await;
        let mut catalog = fixture.0.catalog.write().await;
        let catalog = catalog.as_mut().unwrap();
        catalog.files[0]
            .tags
            .insert("lyrics".into(), vec!["x".repeat(1024 * 1024)]);
        let source = source_from_catalog(
            catalog,
            &EntityRef::parse_token(&installed.reference).unwrap(),
        )
        .unwrap();
        assert!(source.file.tags.is_empty());
        assert_eq!(source.file.path, catalog.files[0].path);
        assert_eq!(source.file.properties.duration_ms, Some(10));
        validate_source(&source).unwrap();
    });
}

#[test]
fn remote_playback_refuses_a_missing_member_before_announcing_container_audio() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        install_wav(&fixture, 800).await;
        let reference = {
            let mut catalog = fixture.0.catalog.write().await;
            let catalog = catalog.as_mut().unwrap();
            catalog.tracks[0].image_member = Some("missing.wav".into());
            EntityRef::of(catalog, EntityKind::Track, catalog.tracks[0].id)
                .unwrap()
                .to_token()
        };
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &reference);
        let ServerFrame::Text(frame) = socket.next() else {
            panic!("expected an explicit source refusal before audio");
        };
        assert_eq!(frame["type"], "error", "{frame}");
        assert_eq!(frame["code"], "source_changed", "{frame}");
        assert!(matches!(socket.next(), ServerFrame::Close));
        socket.close();
        server.abort();
    });
}

#[test]
fn remote_sources_refuse_relative_paths_and_parent_traversal_before_opening() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 80).await;
        let reference = EntityRef::parse_token(&installed.reference).unwrap();
        let (sources, _) = current_sources(&fixture.0, &[reference]).await.unwrap();
        let original = &sources[0];
        validate_source(original).unwrap();

        let folder = installed.path.parent().unwrap();
        std::fs::create_dir(folder.join("nested")).unwrap();
        let mut traversal = original.clone();
        traversal.path = folder
            .join("nested")
            .join("..")
            .join(installed.path.file_name().unwrap());
        traversal.file.path = traversal.path.to_string_lossy().into_owned();
        assert_eq!(
            std::fs::metadata(&traversal.path).unwrap().len(),
            original.file.size
        );
        assert_eq!(
            validate_source(&traversal).unwrap_err().code,
            "source_changed"
        );

        let path = PathBuf::from("Cargo.toml");
        let metadata = std::fs::metadata(&path).unwrap();
        let relative = TrackSource {
            album: None,
            album_dsp: None,
            image_member: None,
            sacd: None,
            reference: EntityRef::new(EntityKind::Track, "Cargo.toml"),
            path,
            file: AudioFile {
                path: "Cargo.toml".into(),
                size: metadata.len(),
                mtime: clock::mtime_seconds(&metadata),
                ..AudioFile::default()
            },
            mtime_subseconds: clock::mtime_subseconds(&metadata),
        };
        assert_eq!(
            validate_source(&relative).unwrap_err().code,
            "source_changed"
        );
    });
}

#[test]
fn playback_rate_conversion_keeps_the_converter_tail_and_history_duration() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 401).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        socket.send_text(
            &serde_json::json!({
                "type": "start", "track": installed.reference, "normalize": "off",
                "sample_rate": 16_000, "bass": 6, "treble": -3,
            })
            .to_string(),
        );
        let ServerFrame::Text(format) = socket.next() else {
            panic!("format frame");
        };
        assert_eq!(format["sample_rate"], 16_000);
        assert_eq!(format["channels"], 1);
        assert_eq!(format["max_unacknowledged_frames"], 16_000);
        let mut frames = 0_u64;
        let mut eof = false;
        loop {
            match socket.next() {
                ServerFrame::Binary(bytes) => {
                    assert_guarded_pcm(&bytes);
                    frames += u64::try_from(bytes.len() / 4).unwrap();
                    socket.send_text(
                        &serde_json::json!({"type": "ack", "frames": frames}).to_string(),
                    );
                }
                ServerFrame::Text(frame) if frame["type"] == "eof" => {
                    assert_eq!(frame["frames"], frames);
                    assert_eq!(frames, 802, "include every converted frame and tail");
                    eof = true;
                }
                ServerFrame::Text(frame) if frame["type"] == "recorded" => {
                    assert!(eof);
                    assert_eq!(frame["ms_played"], 50);
                    assert_eq!(frame["completed"], true);
                    break;
                }
                ServerFrame::Text(frame) => panic!("unexpected playback frame {frame}"),
                ServerFrame::Close => panic!("rate-converted playback closed early"),
            }
        }
        let play = saved_play(&fixture).await;
        assert_eq!(play.ms_played, 50);
        assert!(play.completed);
        server.abort();
    });
}

#[test]
fn cancelled_pcm_policy_confirmations_keep_the_shared_read_budget() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let state =
            crate::parental::scoped(fixture.0.clone(), principal.owner.clone(), false, false)
                .await
                .unwrap();
        let capacity = state.parental.read_slots.available_permits();
        let (release, worker) = crate::test_support::hold_blocking_worker().await;
        let mut confirmations = Vec::new();
        for _ in 0..capacity {
            let mut confirmation = Box::pin(check_authorized(&state, &principal, false));
            std::future::poll_fn(|context| {
                assert!(confirmation.as_mut().poll(context).is_pending());
                std::task::Poll::Ready(())
            })
            .await;
            confirmations.push(confirmation);
        }
        drop(release);
        worker.await.unwrap();
        // Drain the credential reads without resuming the waiting futures yet.
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        let (release, worker) = crate::test_support::hold_blocking_worker().await;
        for confirmation in &mut confirmations {
            std::future::poll_fn(|context| {
                assert!(confirmation.as_mut().poll(context).is_pending());
                std::task::Poll::Ready(())
            })
            .await;
        }
        drop(confirmations);
        let retained = state.parental.read_slots.available_permits();
        let excess = tokio::time::timeout(
            Duration::from_millis(100),
            crate::parental::blocking(&state, || Ok(())),
        )
        .await;
        drop(release);
        worker.await.unwrap();
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        assert!(
            matches!(excess, Ok(Err(_))),
            "cancelled PCM checks must not bypass the shared account/policy worker bound"
        );
        assert_eq!(retained, 0, "queued policy reads retain their admission");
        assert_eq!(state.parental.read_slots.available_permits(), capacity);
        assert!(check_authorized(&state, &principal, false).await);
        assert!(!user::user_path(&state.data_dir).exists());
    });
}

#[test]
fn logout_during_pcm_policy_confirmation_cannot_authorize_more_audio() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let state =
            crate::parental::scoped(fixture.0.clone(), principal.owner.clone(), false, false)
                .await
                .unwrap();
        let (release, worker) = crate::test_support::hold_blocking_worker().await;
        let mut confirmation = Box::pin(check_authorized(&state, &principal, false));
        std::future::poll_fn(|context| {
            assert!(confirmation.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        drop(release);
        worker.await.unwrap();
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        let (release, worker) = crate::test_support::hold_blocking_worker().await;
        std::future::poll_fn(|context| {
            assert!(confirmation.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        auth::end_session(&state, &principal).unwrap();
        let (successor, _) =
            auth::start_session(&state, &accounts, accounts.find("alice").unwrap()).unwrap();
        drop(release);
        worker.await.unwrap();
        let authorized = confirmation.await;
        assert!(
            !authorized,
            "a policy result cannot authorize a login that ended while it was queued"
        );
        assert!(check_authorized(&state, &successor, false).await);
        assert!(!user::user_path(&state.data_dir).exists());
    });
}

#[test]
fn policy_publication_during_final_pcm_identity_check_refuses_the_result() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let state =
            crate::parental::scoped(fixture.0.clone(), principal.owner.clone(), false, false)
                .await
                .unwrap();
        let mut confirmation = Box::pin(check_authorized(&state, &principal, false));
        // Complete the first identity read and the policy read separately.
        for _ in 0..2 {
            let (release, worker) = crate::test_support::hold_blocking_worker().await;
            std::future::poll_fn(|context| {
                assert!(confirmation.as_mut().poll(context).is_pending());
                std::task::Poll::Ready(())
            })
            .await;
            drop(release);
            worker.await.unwrap();
            tokio::task::spawn_blocking(|| ()).await.unwrap();
        }
        let (release, worker) = crate::test_support::hold_blocking_worker().await;
        std::future::poll_fn(|context| {
            assert!(confirmation.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        state.parental.invalidate();
        drop(release);
        worker.await.unwrap();
        assert!(
            !confirmation.await,
            "the policy publication changed during the final identity read"
        );
        assert!(!user::user_path(&state.data_dir).exists());
    });
}

#[test]
fn accepting_an_acknowledgement_cannot_be_cancelled_by_a_pending_account_read() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let (mut socket, mut client, server) =
            crate::playback_test_support::socket_pair(auth::session_token(&principal)).await;
        let (entered_at_worker, entered) = std::sync::mpsc::channel();
        let (release, released_to_worker) = std::sync::mpsc::channel();
        let worker = tokio::task::spawn_blocking(move || {
            entered_at_worker.send(()).unwrap();
            released_to_worker.recv().unwrap();
        });
        entered.recv_timeout(Duration::from_secs(1)).unwrap();
        let mut acknowledgements = Acknowledgements::with_window(10);
        acknowledgements.sent(10, Instant::now()).unwrap();
        client.send_text(r#"{"type":"ack","frames":4}"#);
        let received = tokio::time::timeout(
            Duration::from_millis(100),
            receive_ack(&mut socket, &mut acknowledgements),
        )
        .await;
        release.send(()).unwrap();
        worker.await.unwrap();
        server.abort();
        assert!(
            matches!(received, Ok(Ok(true))),
            "a selected receive must commit its ACK before any cancellable authorization wait"
        );
        assert_eq!(acknowledgements.consumed, 4);
    });
}

#[cfg(unix)]
#[test]
fn unavailable_precise_source_time_is_not_accepted_as_a_zero_timestamp() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let reference = EntityRef::parse_token(&installed.reference).unwrap();
        let (mut sources, _) = current_sources(&fixture.0, &[reference]).await.unwrap();
        let source = &mut sources[0];
        std::fs::File::options()
            .write(true)
            .open(&installed.path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(std::time::UNIX_EPOCH - Duration::from_secs(1)),
            )
            .unwrap();
        let metadata = std::fs::metadata(&installed.path).unwrap();
        source.file.mtime = clock::mtime_seconds(&metadata);
        source.mtime_subseconds = clock::mtime_subseconds(&metadata);
        assert_eq!(validate_source(source).unwrap_err().code, "source_changed");
    });
}

#[test]
fn dsd_source_clock_is_not_confused_with_authenticated_pcm_transport_rate() {
    test_runtime().block_on(async {
        for (name, bytes, source_rate, channels, expected_frames) in [
            (
                "tone.dsf",
                include_bytes!("../../aede-audio/tests/fixtures/tone.dsf").as_slice(),
                2_822_400,
                1,
                2048,
            ),
            (
                "tone.dff",
                include_bytes!("../../aede-audio/tests/fixtures/tone.dff").as_slice(),
                2_822_400,
                1,
                2048,
            ),
            (
                "stereo128.dsf",
                include_bytes!("../../aede-audio/tests/fixtures/stereo128.dsf").as_slice(),
                5_644_800,
                2,
                1024,
            ),
            (
                "stereo128.dff",
                include_bytes!("../../aede-audio/tests/fixtures/stereo128.dff").as_slice(),
                5_644_800,
                2,
                1024,
            ),
        ] {
            let fixture = Fixture::new();
            let _installed = install_wav(&fixture, 400).await;
            let reference;
            let path = fixture.0.data_dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            let metadata = std::fs::metadata(&path).unwrap();
            let tags = aede_core::tags::read(&path).unwrap();
            assert_eq!(tags.properties.sample_rate, Some(source_rate));
            {
                let mut guard = fixture.0.catalog.write().await;
                let catalog = guard.as_mut().unwrap();
                let file = &mut catalog.files[0];
                let old = std::mem::replace(&mut file.path, path.to_string_lossy().into_owned());
                file.properties = tags.properties;
                file.size = metadata.len();
                file.mtime = clock::mtime_seconds(&metadata);
                catalog.file_mtime_subseconds.remove(&old);
                catalog.file_mtime_subseconds.insert(
                    path.to_string_lossy().into_owned(),
                    clock::mtime_subseconds(&metadata),
                );
                reference = EntityRef::of(catalog, EntityKind::Track, 0)
                    .unwrap()
                    .to_token();
                store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir))
                    .unwrap();
            }
            let (address, server) = start_server(fixture.0.clone()).await;
            let token = login(address, "alice");
            let mut socket = upgraded_socket(address, &token);
            start(&mut socket, &reference);
            let ServerFrame::Text(format) = socket.next() else {
                panic!("format");
            };
            assert_eq!(format["type"], "format");
            assert_eq!(format["sample_rate"], 88_200);
            assert_eq!(format["channels"], channels);
            let mut frames = 0u64;
            let mut eof = false;
            loop {
                match socket.next() {
                    ServerFrame::Binary(bytes) => {
                        assert_guarded_pcm(&bytes);
                        frames += (bytes.len() / (4 * channels)) as u64;
                        socket.send_text(
                            &serde_json::json!({"type":"ack","frames":frames}).to_string(),
                        );
                    }
                    ServerFrame::Text(value) if value["type"] == "eof" => {
                        assert_eq!(frames, expected_frames, "{name}");
                        eof = true;
                    }
                    ServerFrame::Text(value) if value["type"] == "recorded" => {
                        assert!(eof);
                        break;
                    }
                    frame => panic!(
                        "unexpected DSD transport frame: {}",
                        match frame {
                            ServerFrame::Text(v) => v.to_string(),
                            _ => "closed/binary".into(),
                        }
                    ),
                }
            }
            server.abort();
        }
    });
}

#[test]
fn omitted_output_clock_preserves_admitted_high_rate_sources_without_resampling() {
    test_runtime().block_on(async {
        for rate in [352_800, 384_000] {
            let fixture = Fixture::new();
            let installed =
                crate::playback_test_support::install_wav_at_rate(&fixture, 400, 1, rate).await;
            let (address, server) = start_server(fixture.0.clone()).await;
            let token = login(address, "alice");
            let mut socket = upgraded_socket(address, &token);
            start(&mut socket, &installed.reference);
            let ServerFrame::Text(format) = socket.next() else {
                panic!("format")
            };
            assert_eq!(format["sample_rate"], rate);
            let mut decoded = Vec::new();
            loop {
                match socket.next() {
                    ServerFrame::Binary(bytes) => decoded.extend(bytes),
                    ServerFrame::Text(value) if value["type"] == "eof" => {
                        assert_eq!(value["frames"], 400);
                        break;
                    }
                    ServerFrame::Text(value) if value["type"] == "track_end" => {}
                    other => panic!("unexpected frame: {}", matches!(other, ServerFrame::Close)),
                }
            }
            assert_eq!(decoded.len(), 400 * 4);
            for (index, sample) in decoded.as_chunks::<4>().0.iter().enumerate() {
                let expected = if index.is_multiple_of(2) {
                    8000.
                } else {
                    -8000.
                };
                assert_eq!(f32::from_le_bytes(*sample), expected / 32768.);
            }
            socket.send_text(&serde_json::json!({"type":"stop","frames":0}).to_string());
            server.abort();
        }
    });
}

#[test]
fn explicit_client_dsp_retains_float_headroom_and_attributed_clipping_only_peak() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 400).await;
        let mut bytes = wav_bytes(400);
        bytes.truncate(44);
        bytes[20..22].copy_from_slice(&3_u16.to_le_bytes());
        bytes[28..32].copy_from_slice(&32000_u32.to_le_bytes());
        bytes[32..34].copy_from_slice(&4_u16.to_le_bytes());
        bytes[34..36].copy_from_slice(&32_u16.to_le_bytes());
        bytes[40..44].copy_from_slice(&1600_u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&1636_u32.to_le_bytes());
        for _ in 0..400 {
            bytes.extend_from_slice(&1.25_f32.to_le_bytes());
        }
        std::fs::write(&installed.path, bytes).unwrap();
        let metadata = std::fs::metadata(&installed.path).unwrap();
        {
            let mut catalog = fixture.0.catalog.write().await;
            let catalog = catalog.as_mut().unwrap();
            let file = &mut catalog.files[0];
            file.size = metadata.len();
            file.mtime = clock::mtime_seconds(&metadata);
            file.properties.bit_depth = Some(32);
            file.properties.codec = "pcm_float".into();
            let mut source = aede_core::json::Json::obj();
            source.set("format", "WAV".into());
            let analysis = aede_core::analysis::FileAnalysis {
                path: file.path.clone(),
                source: "flaccompagnon".into(),
                size_bytes: file.size,
                modified_unix: file.mtime,
                source_data: Some(source),
                true_peak_dbtp: Some(2.),
                ..Default::default()
            };
            catalog.file_mtime_subseconds.insert(file.path.clone(), clock::mtime_subseconds(&metadata));
            catalog.analyses.push(analysis);
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        }
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        for (client_dsp, codec) in [
            (false, "pcm_float"), (true, "pcm_float"),
            (false, "fl32"), (true, "fl32"),
            (false, "fl64"), (true, "fl64"),
        ] {
            fixture.0.catalog.write().await.as_mut().unwrap().files[0].properties.codec = codec.into();
            let mut socket = upgraded_socket(address, &token);
            socket.send_text(&serde_json::json!({"type":"start","track":installed.reference,"normalize":"off","interactive":true,"client_dsp":client_dsp}).to_string());
            let format = loop {
                if let ServerFrame::Text(value) = socket.next() && value["type"] == "format" {
                    break value;
                }
            };
            assert_eq!(format["source_precision"], serde_json::json!({"bit_depth":32,"floating":true,"lossless":true}));
            if client_dsp {
                assert_eq!(format["client_dsp"], true);
                assert!((format["pcm_peak"].as_f64().unwrap() - 10_f64.powf(2. / 20.)).abs() < 1e-6);
            } else {
                assert!(format.get("client_dsp").is_none());
                assert!(format.get("pcm_peak").is_none());
            }
            loop {
                if let ServerFrame::Binary(bytes) = socket.next() {
                    let first = f32::from_le_bytes(bytes[..4].try_into().unwrap());
                    assert_eq!(first, if client_dsp { 1.25 } else { 1. });
                    break;
                }
            }
            socket.send_text(&serde_json::json!({"type":"stop","epoch":0,"frames":0}).to_string());
        }
        server.abort();
    });
}

#[test]
fn native_dsd_pcm_profile_is_an_explicit_supported_integer_and_never_a_dop_option() {
    let mut input = serde_json::json!({"type":"start","track":"track:x","normalize":"off"});
    assert_eq!(
        Start::parse(&input.to_string()).unwrap().dsd_pcm_rate,
        88200
    );
    for rate in [88200, 176400, 352800] {
        input["dsd_pcm_rate"] = serde_json::json!(rate);
        assert_eq!(Start::parse(&input.to_string()).unwrap().dsd_pcm_rate, rate);
    }
    for value in [
        serde_json::Value::Null,
        serde_json::json!("176400"),
        serde_json::json!(192000),
        serde_json::json!(176400.0),
        serde_json::json!(-1),
    ] {
        input["dsd_pcm_rate"] = value;
        assert!(Start::parse(&input.to_string()).is_err());
    }
    input["dsd_pcm_rate"] = serde_json::json!(88200);
    input["dsd_output"] = serde_json::json!("dop");
    assert!(Start::parse(&input.to_string()).is_err());
}

#[test]
fn interactive_pcm_windows_are_bounded_and_refused_for_other_transports() {
    let base = serde_json::json!({"type":"start","track":"track:test","interactive":true,"pcm_window_ms":4500});
    assert_eq!(Start::parse(&base.to_string()).unwrap().pcm_window_ms, 4500);
    for change in [
        serde_json::json!({"pcm_window_ms":999}),
        serde_json::json!({"pcm_window_ms":5001}),
        serde_json::json!({"pcm_window_ms":null}),
        serde_json::json!({"interactive":false}),
        serde_json::json!({"dsd_output":"dop"}),
    ] {
        let mut v = base.clone();
        for (k, item) in change.as_object().unwrap() {
            v[k] = item.clone();
        }
        assert!(Start::parse(&v.to_string()).is_err());
    }
}

#[test]
fn explicit_source_channel_start_uses_the_sdk_codec_and_refuses_original_or_legacy_routes() {
    let mut profile =
        aede_dsp::multichannel::Profile::identity(aede_dsp::ChannelLayout::STEREO).unwrap();
    profile.enabled = true;
    let mut value = serde_json::json!({"type":"start","track":"track:sample","interactive":true,"client_dsp":true,"normalize":"off","pre_downmix":aede_audio::playback::pre_downmix_value(&profile).unwrap()});
    assert!(
        Start::parse(&value.to_string())
            .unwrap()
            .pre_downmix
            .unwrap()
            .enabled
    );
    value["client_dsp"] = serde_json::json!(false);
    assert!(Start::parse(&value.to_string()).is_err());
    value["client_dsp"] = serde_json::json!(true);
    value["pcm_encoding"] = serde_json::json!("s32le_v1");
    assert!(Start::parse(&value.to_string()).is_err());
    value.as_object_mut().unwrap().remove("pcm_encoding");
    value["pre_downmix"]["matrix"][0] = serde_json::json!([1]);
    assert!(Start::parse(&value.to_string()).is_err());
}

#[tokio::test]
async fn replacement_handshake_waits_for_retiring_audio_without_bypassing_its_budget() {
    let fixture = Fixture::new();
    let capacity = fixture.0.playback_slots.available_permits();
    let held = fixture
        .0
        .playback_slots
        .clone()
        .acquire_many_owned(capacity as u32)
        .await
        .unwrap();
    let mut cancelled = Box::pin(inspection::playback_slot(
        &fixture.0,
        fixture.0.playback_slots.clone(),
    ));
    std::future::poll_fn(|cx| {
        assert!(cancelled.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(cancelled);
    let mut pending = Box::pin(inspection::playback_slot(
        &fixture.0,
        fixture.0.playback_slots.clone(),
    ));
    std::future::poll_fn(|cx| {
        assert!(pending.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(held);
    let permit = pending
        .await
        .unwrap_or_else(|_| panic!("retirement must admit the replacement"));
    assert_eq!(fixture.0.playback_slots.available_permits(), capacity - 1);
    drop(permit);
    let _shutdown = fixture.0.shutdown.subscribe();
    fixture.0.shutdown.send(()).unwrap();
    assert!(matches!(
        inspection::playback_slot(&fixture.0, fixture.0.playback_slots.clone()).await,
        Err(inspection::PlaybackReadFailure::Shutdown)
    ));
    assert_eq!(fixture.0.playback_slots.available_permits(), capacity);
}

#[path = "playback_history_benchmark.rs"]
mod history_benchmark;

#[test]
fn explicit_float64_transport_keeps_double_precision_processed_samples() {
    test_runtime().block_on(async {
        for interactive in [false, true] {
            let fixture = Fixture::new();
            let installed = install_wav(&fixture, 400).await;
            let (address, server) = start_server(fixture.0.clone()).await;
            let token = login(address, "alice");
            let mut socket = upgraded_socket(address, &token);
            socket.send_text(
                &serde_json::json!({
                    "type": "start", "track": installed.reference,
                    "normalize": "off", "bass": 6, "pcm_encoding": "f64le",
                    "interactive": interactive
                })
                .to_string(),
            );
            let format = loop {
                match socket.next() {
                    ServerFrame::Text(value) if value["type"] == "format" => break value,
                    ServerFrame::Text(value) => assert_ne!(value["type"], "error", "{value}"),
                    _ => panic!("PCM or close before format"),
                }
            };
            assert_eq!(format["encoding"], "f64le");
            // Interactive queues retain their existing unadvertised checksum contract.
            let checksummed = format["pcm_integrity"] == "sha256";
            assert_eq!(checksummed, !interactive);
            let epoch = format["epoch"].as_u64().unwrap_or(0);
            let mut digest = aede_audio::integrity::TransportDigest::new(epoch, 8).unwrap();
            let mut frames = 0_u64;
            let mut double_precision = false;
            let mut eof = false;
            loop {
                match socket.next() {
                    ServerFrame::Binary(bytes) => {
                        assert!(bytes.len() <= 32 * 1024);
                        assert_eq!(bytes.len() % 8, 0);
                        for word in bytes.as_chunks::<8>().0 {
                            let sample = f64::from_le_bytes(*word);
                            assert!(sample.is_finite() && sample.abs() <= 1.);
                            double_precision |= sample != f64::from(sample as f32);
                        }
                        digest.push(epoch, &bytes).unwrap();
                        frames += (bytes.len() / 8) as u64;
                        let mut ack = serde_json::json!({"type": "ack", "frames": frames});
                        if interactive {
                            ack["epoch"] = epoch.into();
                        }
                        socket.send_text(&ack.to_string());
                    }
                    ServerFrame::Text(value) if value["type"] == "eof" => {
                        assert_eq!(value["frames"], frames);
                        if checksummed {
                            assert_eq!(value["pcm_sha256"], digest.digest());
                        } else {
                            assert!(value["pcm_sha256"].is_null());
                        }
                        eof = true;
                    }
                    ServerFrame::Text(value) => assert_ne!(value["type"], "error", "{value}"),
                    ServerFrame::Close => {
                        assert!(eof, "closed before EOF");
                        socket.close();
                        break;
                    }
                }
            }
            assert_eq!(frames, 400);
            assert_eq!(digest.frames(), frames);
            assert!(double_precision, "processed PCM was narrowed to float32");
            server.abort();
        }
    });
}

// A protocol-size refusal may close TCP without sending a JSON error first.
// Preserve Socket's normal framing checks; timeouts and malformed frames still fail.
fn native_control_frame_or_disconnect(socket: &mut Socket) -> Option<ServerFrame> {
    if socket.buffered.is_empty() {
        let mut byte = [0];
        match socket.stream.read(&mut byte) {
            Ok(0) => return None,
            Ok(_) => socket.buffered.push(byte[0]),
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
                ) =>
            {
                return None;
            }
            Err(error) => panic!("expected a protocol response or transport refusal: {error}"),
        }
    }
    Some(socket.next())
}

async fn native_control_slots_released(fixture: &Fixture) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while fixture.0.playback_slots.available_permits() != MAX_PLAYBACKS {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("a closed control test must release its audio admission");
}

#[test]
fn native_websocket_controls_enforce_four_kib_before_start_and_acknowledgement() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 400).await;
        let original = std::fs::read(&installed.path).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let user_path = user::user_path(&fixture.0.data_dir);
        let padded = |frame: serde_json::Value, bytes: usize| {
            let mut text = frame.to_string();
            assert!(text.len() <= bytes);
            text.push_str(&" ".repeat(bytes - text.len()));
            assert_eq!(text.len(), bytes);
            text
        };
        let mut failures = Vec::new();
        for bytes in [4096, 4097] {
            let before = std::fs::read(&user_path).ok();
            let mut socket = upgraded_socket(address, &token);
            socket.send_text(&padded(
                serde_json::json!({"type":"start","track":installed.reference,"normalize":"off"}),
                bytes,
            ));
            let admitted = match native_control_frame_or_disconnect(&mut socket) {
                Some(ServerFrame::Text(frame)) if frame["type"] == "format" => true,
                Some(ServerFrame::Text(frame)) => {
                    assert_eq!(frame["type"], "error", "{frame}");
                    false
                }
                Some(ServerFrame::Close) | None => false,
                Some(ServerFrame::Binary(_)) => panic!("PCM preceded its format"),
            };
            if admitted != (bytes == 4096) {
                failures.push(format!("start bytes={bytes}: admitted={admitted}"));
            }
            drop(socket);
            native_control_slots_released(&fixture).await;
            assert_eq!(
                std::fs::read(&user_path).ok(),
                before,
                "an unacknowledged start creates no private evidence"
            );
        }
        for bytes in [4096, 4097] {
            let before = std::fs::read(&user_path).ok();
            let mut socket = upgraded_socket(address, &token);
            start(&mut socket, &installed.reference);
            assert!(matches!(socket.next(), ServerFrame::Text(frame) if frame["type"] == "format"));
            let mut received = 0;
            while received < 400 {
                match socket.next() {
                    ServerFrame::Binary(data) => received += data.len() / 4,
                    _ => panic!("the admitted ordinary source must send its complete PCM"),
                }
            }
            assert_eq!(received, 400);
            socket.send_text(&padded(
                serde_json::json!({"type":"ack","frames":400}),
                bytes,
            ));
            let recorded = loop {
                match native_control_frame_or_disconnect(&mut socket) {
                    Some(ServerFrame::Text(frame)) if frame["type"] == "eof" => {
                        assert_eq!(frame["frames"], 400)
                    }
                    Some(ServerFrame::Text(frame)) if frame["type"] == "recorded" => {
                        assert_eq!(frame["ms_played"], 50);
                        assert_eq!(frame["completed"], true);
                        break true;
                    }
                    Some(ServerFrame::Text(frame)) => {
                        assert_eq!(frame["type"], "error", "{frame}");
                        break false;
                    }
                    Some(ServerFrame::Close) | None => break false,
                    Some(ServerFrame::Binary(_)) => panic!("no audio remains after this ACK"),
                }
            };
            if recorded != (bytes == 4096) {
                failures.push(format!(
                    "ACK bytes={bytes}: listening record accepted={recorded}"
                ));
            }
            drop(socket);
            native_control_slots_released(&fixture).await;
            if bytes > 4096 && std::fs::read(&user_path).ok() != before {
                failures.push("oversized ACK rewrote private listening evidence".into());
            }
        }
        server.abort();
        assert_eq!(std::fs::read(&installed.path).unwrap(), original);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn native_websocket_input_limit_keeps_large_album_documents_in_output() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = crate::playback_test_support::install_stereo_wav(&fixture, 400).await;
        let original = std::fs::read(&installed.path).unwrap();
        let owner = fixture.accounts().find("alice").unwrap().id.clone();
        let album = {
            let catalog = fixture.0.catalog.read().await;
            let catalog = catalog.as_ref().unwrap();
            let track = EntityRef::parse_token(&installed.reference).unwrap().resolve(catalog).unwrap();
            EntityRef::of(catalog, EntityKind::Release, catalog.track(track).unwrap().release_id.unwrap()).unwrap()
        };
        let mut profile = aede_audio::playback::PlaybackProfile::neutral();
        profile.preamp = -3.;
        profile.effects.equalizer.enabled = true;
        profile.effects.equalizer.band_count = 32;
        profile.effects.equalizer.bands = vec![aede_audio::dsp::equalizer::Band::default(); 32];
        profile.effects.equalizer.right = Some(Box::new(profile.effects.equalizer.clone()));
        profile.effects.equalizer.channels_linked = false;
        let correction = user::AlbumProfile::from_profile(&profile).unwrap();
        let document = correction.document();
        assert!(document.len() > 4096);
        assert!(document.len() <= aede_audio::playback::MAX_ALBUM_PROFILE_BYTES);
        let mut data = UserData::default();
        data.entry(&owner, &album, 1).album_dsp = Some(Arc::new(correction));
        let user_path = user::user_path(&fixture.0.data_dir);
        user::save(&data, &user_path).unwrap();
        let before = std::fs::read(&user_path).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        let request = serde_json::json!({"type":"start","track":installed.reference,"interactive":true,"normalize":"off","album_dsp":"client"}).to_string();
        assert!(request.len() < 4096);
        socket.send_text(&request);
        assert!(matches!(socket.next(), ServerFrame::Text(frame) if frame["type"] == "queue"));
        let ServerFrame::Text(format) = socket.next() else { panic!("album format before PCM") };
        assert_eq!(format["type"], "format");
        assert_eq!(format["client_dsp"], true);
        assert_eq!(format["album_dsp"].as_str(), Some(document.as_str()));
        assert!(format.to_string().len() > 4096);
        drop(socket);
        native_control_slots_released(&fixture).await;
        server.abort();
        assert_eq!(std::fs::read(&user_path).unwrap(), before);
        assert_eq!(std::fs::read(&installed.path).unwrap(), original);
    });
}
#[test]
fn native_source_channel_profile_duplicates_are_refused_before_queue_or_pcm() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = crate::playback_test_support::install_stereo_wav(&fixture, 400).await;
        let original = std::fs::read(&installed.path).unwrap();
        let mut profile = aede_dsp::multichannel::Profile::identity(aede_dsp::ChannelLayout::STEREO).unwrap();
        profile.enabled = true;
        let profile = aede_audio::playback::pre_downmix_value(&profile).unwrap();
        // Complete portable profiles retain real arrays and neutral zero/false/null values.
        assert_eq!(profile["matrix"][0][1], 0.);
        assert_eq!(profile["channels"][0]["gain_db"], 0.);
        assert_eq!(profile["channels"][0]["inverted"], false);
        assert!(profile["channels"][0]["impulse"].is_null());
        assert!(profile["channels"][0]["equalizer"]["right"].is_null());
        let canonical = serde_json::json!({"type":"start","track":installed.reference,"interactive":true,"client_dsp":true,"normalize":"off","pre_downmix":profile}).to_string();
        let duplicate = |input: &str, key: &str, first: &str| {
            let needle = format!("\"{key}\":");
            assert!(input.contains(&needle));
            input.replacen(&needle, &format!("{needle}{first},{needle}"), 1)
        };
        // A unique scalar selects the channel gain independently of JSON map ordering.
        let mut channel_request: serde_json::Value = serde_json::from_str(&canonical).unwrap();
        channel_request["pre_downmix"]["channels"][0]["gain_db"] = serde_json::json!(-0.25);
        let channel_request = channel_request.to_string();
        assert!(channel_request.contains("\"gain_db\":-0.25"));
        let channel_duplicate = channel_request.replacen("\"gain_db\":-0.25", "\"gain_db\":0.0,\"gain_db\":-0.25", 1);
        let escaped_duplicate = canonical.replacen("\"version\":", r#""vers\u0069on":2,"version":"#, 1);
        let mut integer_gain: serde_json::Value = serde_json::from_str(&canonical).unwrap();
        integer_gain["pre_downmix"]["channels"][0]["gain_db"] = serde_json::json!(-3);
        assert_eq!(integer_gain["pre_downmix"]["channels"][0]["gain_db"].as_i64(), Some(-3));
        let mut no_profile: serde_json::Value = serde_json::from_str(&canonical).unwrap();
        no_profile["pre_downmix"] = serde_json::Value::Null;
        let cases = [
            ("complete source profile", canonical.clone(), false),
            ("signed integer gain", integer_gain.to_string(), false),
            ("whole null source profile", no_profile.to_string(), false),
            ("outer field", duplicate(&canonical, "client_dsp", "true"), true),
            ("profile version", duplicate(&canonical, "version", "2"), true),
            ("escaped equivalent key", escaped_duplicate, true),
            ("channel gain", channel_duplicate, true),
            ("equalizer band", duplicate(&canonical, "q", "2.0"), true),
            ("null impulse", duplicate(&canonical, "impulse", "null"), true),
            ("false polarity", duplicate(&canonical, "inverted", "false"), true),
        ];
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let user_path = user::user_path(&fixture.0.data_dir);
        let before = std::fs::read(&user_path).ok();
        let mut failures = Vec::new();
        for (name, request, must_refuse) in cases {
            assert!(request.len() <= MAX_CONTROL_MESSAGE_BYTES, "{name}: unrelated control-size boundary");
            let mut socket = upgraded_socket(address, &token);
            socket.send_text(&request);
            let ServerFrame::Text(first) = socket.next() else {
                panic!("a source profile must produce its admission or refusal before PCM")
            };
            if must_refuse {
                if first["type"] != "error" || first["code"] != "invalid_start" {
                    failures.push(format!("{name}: got type={} code={}, expected invalid_start before queue/format", first["type"], first["code"]));
                }
            } else {
                assert_eq!(first["type"], "queue", "{first}");
                let ServerFrame::Text(format) = socket.next() else { panic!("source format before PCM") };
                assert_eq!(format["type"], "format", "{format}");
                assert_eq!(format["client_dsp"], true);
                assert_eq!(format["channels"], 2);
            }
            socket.close();
            drop(socket);
            tokio::time::timeout(Duration::from_secs(5), async {
                while fixture.0.playback_slots.available_permits() != MAX_PLAYBACKS {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("a closed source-profile request must release its audio admission");
            assert_eq!(std::fs::read(&user_path).ok(), before, "{name}: rejected/unacknowledged input creates no private evidence");
        }
        server.abort();
        assert_eq!(std::fs::read(&installed.path).unwrap(), original);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn quota_settlement_failure_prevents_control_success_and_retains_acknowledged_frames() {
    for control in [
        interactive::Control::Stop,
        interactive::Control::Seek(600),
        interactive::Control::Edit {
            revision: 1,
            items: Vec::new(),
        },
    ] {
        let mut end = DriveEnd {
            acknowledged_frames: 80,
            sample_rate: Some(8_000),
            completed: false,
            failure: None,
            notify: false,
            control: Some(control),
        };
        end.settle_quota(Ok(()));
        assert!(end.control.is_some());
        assert!(end.failure.is_none());

        end.settle_quota(Err(StreamFailure::parental("parental_policy_unavailable")));
        assert!(
            end.control.is_none(),
            "a failed epoch must not apply a control"
        );
        assert_eq!(end.failure.unwrap().code, "parental_policy_unavailable");
        assert!(end.notify);
        assert!(!end.completed);
        assert_eq!(end.acknowledged_frames, 80);
        assert_eq!(end.sample_rate, Some(8_000));
    }
}

#[test]
fn pcm_quota_activation_and_settlement_do_not_hold_shutdown_behind_the_blocking_pool() {
    let mut failures = Vec::new();
    for (closing, stop_server) in [(false, true), (true, true), (false, false)] {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(if closing { 2 } else { 1 })
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let fixture = Fixture::new();
            let installed = install_wav(&fixture, 128_000).await;
            let accounts = fixture.accounts();
            let (principal, _) =
                auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap())
                    .unwrap();
            let mut rules = aede_core::parental::Policy {
                enabled: true,
                ..Default::default()
            };
            for day in &mut rules.days {
                day.limit_seconds = Some(60);
            }
            let policy_path = aede_core::parental::path(&fixture.0.data_dir);
            let mut policies = aede_core::parental::ParentalStore::default();
            policies.set_policy(&principal.owner, rules, 0).unwrap();
            policies.save(&policy_path).unwrap();
            let state =
                crate::parental::scoped(fixture.0.clone(), principal.owner.clone(), false, false)
                    .await
                    .unwrap();
            let before = std::fs::read(&policy_path).unwrap();
            let reference = EntityRef::parse_token(&installed.reference).unwrap();
            let (sources, catalog) = current_sources(&state, &[reference]).await.unwrap();
            let start = Start::parse(
                &serde_json::json!({
                    "type":"start", "track":installed.reference, "normalize":"off"
                })
                .to_string(),
            )
            .unwrap();
            let settings = settings(catalog, state.data_dir.clone(), &start);
            let (mut socket, client, server) =
                crate::playback_test_support::socket_pair(auth::session_token(&principal)).await;
            let mut client = Some(client);
            let (sender, mut receiver) = mpsc::channel(PRODUCER_EVENTS);
            let pressure = sender.clone();
            let mut shutdown = state.shutdown.subscribe();
            let mut timeline = ListeningTimeline::default();
            let mut playback = Box::pin(drive(
                &mut socket,
                &state,
                &principal,
                &mut receiver,
                &mut shutdown,
                &sources,
                DriveMode {
                    album_preparation: false,
                    queue: false,
                    interactive: None,
                    // Isolate quota publication from the periodic authorization
                    // tick. Checks at the format and audio boundaries still run.
                    check_authorization_on_tick: false,
                },
                &mut timeline,
            ));
            let cancelled = Arc::new(AtomicBool::new(false));
            let for_producer = cancelled.clone();
            let producer_sources = sources.clone();
            let producer = tokio::task::spawn_blocking(move || {
                producer::produce(producer_sources, settings, sender, for_producer)
            });
            let saturated = tokio::time::timeout(Duration::from_secs(2), async {
                while pressure.capacity() > 0 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .is_ok();
            let mut held = None;
            let mut reader = None;
            let mut reader_release = None;
            let mut received_frames = 0;
            let mut premature_end = None;
            let reached_boundary = if closing {
                let (ready, received) = tokio::sync::oneshot::channel();
                let (release, wait) = std::sync::mpsc::channel::<()>();
                reader_release = Some(release);
                let mut client = client.take().unwrap();
                reader = Some(std::thread::spawn(move || {
                    let mut saw_format = false;
                    let frames = loop {
                        match client.next() {
                            ServerFrame::Text(value) if value["type"] == "format" => {
                                saw_format = true;
                            }
                            ServerFrame::Binary(bytes) if saw_format => {
                                break bytes.len() as u64 / 4;
                            }
                            other => panic!(
                                "expected admitted PCM, got {}",
                                match other {
                                    ServerFrame::Text(value) => value.to_string(),
                                    ServerFrame::Binary(_) => "binary before format".into(),
                                    ServerFrame::Close => "close".into(),
                                }
                            ),
                        }
                    };
                    let _ = ready.send(frames);
                    let _ = wait.recv_timeout(Duration::from_secs(15));
                }));
                let ready = tokio::select! {
                    ready = received => ready.ok(),
                    end = playback.as_mut() => { premature_end = Some(end); None },
                    _ = tokio::time::sleep(Duration::from_secs(3)) => None,
                };
                if let Some(frames) = ready {
                    received_frames = frames;
                    let full = tokio::time::timeout(Duration::from_secs(2), async {
                        while pressure.capacity() > 0 {
                            tokio::task::yield_now().await;
                        }
                    })
                    .await
                    .is_ok();
                    held = Some(crate::test_support::hold_blocking_worker().await);
                    full
                } else {
                    false
                }
            } else {
                // The queued format starts quota activation behind the real producer.
                std::future::poll_fn(|context| {
                    assert!(playback.as_mut().poll(context).is_pending());
                    std::task::Poll::Ready(())
                })
                .await;
                true
            };
            if stop_server {
                state.shutdown.send(()).unwrap();
            }
            let outcome = match premature_end {
                Some(end) => Ok(end),
                None => tokio::time::timeout(
                    if stop_server { Duration::from_millis(500) } else { Duration::from_secs(5) },
                    playback.as_mut(),
                ).await,
            };
            let expected = if stop_server { "server_shutdown" } else { "parental_policy_unavailable" };
            let stopped = matches!(outcome, Ok(DriveEnd { completed: false, sample_rate: Some(8_000), failure: Some(failure), .. }) if failure.code == expected);
            // Release every real worker before inspecting/asserting: even the
            // old driver's unbounded wait must not strand this test runtime.
            drop(playback);
            cancelled.store(true, AtomicOrdering::Release);
            receiver.close();
            drop(receiver);
            if let Some((release, worker)) = held {
                drop(release);
                worker.await.unwrap();
            }
            let _ = producer.await.unwrap();
            if closing {
                // A noop can finish on the other worker while settlement is
                // still writing. Occupy both workers after earlier jobs before
                // reading the ledger or dropping its fixture.
                let (first_release, first_worker) =
                    crate::test_support::hold_blocking_worker().await;
                let (second_release, second_worker) =
                    crate::test_support::hold_blocking_worker().await;
                drop(first_release);
                drop(second_release);
                first_worker.await.unwrap();
                second_worker.await.unwrap();
            } else {
                tokio::task::spawn_blocking(|| ()).await.unwrap();
            }
            drop(socket);
            let mut abandoned_wire = Vec::new();
            if let Some(mut client) = client {
                abandoned_wire = std::mem::take(&mut client.buffered);
                client.stream.read_to_end(&mut abandoned_wire).unwrap();
            }
            drop(reader_release);
            if let Some(reader) = reader {
                reader.join().unwrap();
            }
            server.abort();
            if !saturated || !reached_boundary {
                failures.push(format!(
                    "closing={closing}: real producer/quota boundary was not reached"
                ));
            }
            if !stopped {
                let observed = match outcome {
                    Ok(end) => format!("sample_rate={:?}, completed={}, failure={:?}", end.sample_rate, end.completed, end.failure),
                    Err(_) => "playback did not return before the test deadline".to_owned(),
                };
                failures.push(format!(
                    "closing={closing}, shutdown={stop_server}: expected {expected}, observed {observed}"
                ));
            }
            if closing {
                let settled = aede_core::parental::ParentalStore::load_optional(&policy_path)
                    .unwrap()
                    .unwrap();
                let status = settled
                    .status(
                        &principal.owner,
                        clock::now_seconds(),
                        &aede_core::parental::Media::Music { track: None },
                    )
                    .unwrap();
                if status.day_used_seconds * 1000 < frames_to_milliseconds(received_frames, 8000) {
                    failures
                        .push("closing=true: transmitted PCM was refunded during shutdown".into());
                }
            } else if std::fs::read(&policy_path).unwrap() != before {
                failures.push(
                    "closing=false: abandoned activation published a late quota reservation".into(),
                );
            }
            if !closing && !abandoned_wire.is_empty() {
                failures.push("closing=false: abandoned activation published format/audio".into());
            }
            if user::user_path(&state.data_dir).exists() {
                failures.push(format!(
                    "closing={closing}: unacknowledged PCM invented private listening data"
                ));
            }
        });
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
