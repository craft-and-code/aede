use super::*;

use crate::accounts_test_support::{Fixture, http, login};
use crate::playback_test_support::{ServerFrame, Socket, install_wav, upgrade, upgraded_socket};
use crate::test_support::{sample_state, start_server, test_runtime};
use std::io::ErrorKind;

#[test]
fn interactive_stop_is_accepted_while_waiting_for_format() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let accounts = fixture.accounts();
        let (captured, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let start = Start::parse(
            &serde_json::json!({"type":"start", "track":installed.reference, "interactive":true})
                .to_string(),
        )
        .unwrap();
        let base = initial_state(&fixture.0, &captured, &start).await.unwrap();
        let (sources, _) = current_sources(&fixture.0, &start.references)
            .await
            .unwrap();
        let epoch = Epoch {
            number: 0,
            dsd_output: start.dsd_output,
            position_samples: None,
            entries: base.entries.clone(),
            base,
            sender: None,
            failed: Arc::new(AtomicBool::new(false)),
        };
        let (mut socket, mut client, server) =
            crate::playback_test_support::socket_pair(auth::session_token(&captured)).await;
        let (producer, mut receiver) = mpsc::channel(PRODUCER_EVENTS);
        let mut shutdown = fixture.0.shutdown.subscribe();
        let mut timeline = ListeningTimeline::default();
        // Keep the producer open without publishing a format, independently of
        // the decoder's speed and the order in which the socket is polled.
        client.send_text(r#"{"type":"stop","epoch":0,"frames":0}"#);
        let end = tokio::time::timeout(
            Duration::from_secs(2),
            drive_inner(
                &mut socket,
                &fixture.0,
                &captured,
                &mut receiver,
                &mut shutdown,
                &sources,
                DriveMode {
                    album_preparation: false,
                    queue: true,
                    interactive: Some(&epoch),
                    check_authorization_on_tick: true,
                },
                &mut timeline,
            ),
        )
        .await
        .expect("Stop should retire a pending format");
        drop(producer);
        assert!(end.failure.is_none());
        assert!(matches!(end.control, Some(Control::Stop)));
        assert_eq!(end.acknowledged_frames, 0);
        assert!(end.sample_rate.is_none());
        assert!(timeline.coverage(0, &sources).is_empty());
        server.abort();
    });
}

#[test]
fn logout_during_volatile_initialization_cannot_publish_a_queue_to_a_replacement_login() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let accounts = fixture.accounts();
        let (captured, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let (socket, mut client, server) =
            crate::playback_test_support::socket_pair(auth::session_token(&captured)).await;
        let start = Start::parse(
            &serde_json::json!({"type":"start", "track":installed.reference,
                "interactive":true, "normalize":"off"})
            .to_string(),
        )
        .unwrap();
        let permit = fixture
            .0
            .playback_slots
            .clone()
            .try_acquire_owned()
            .unwrap();
        let shutdown = fixture.0.shutdown.subscribe();
        let writer = fixture.0.catalog.write().await;
        let mut running = Box::pin(run(
            socket,
            fixture.0.clone(),
            captured.clone(),
            permit,
            shutdown,
            start,
        ));
        std::future::poll_fn(|context| {
            assert!(running.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        auth::end_session(&fixture.0, &captured).unwrap();
        let (successor, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        drop(writer);
        let task = tokio::spawn(running);
        let first = client.next();
        let finished = tokio::time::timeout(Duration::from_secs(5), task).await;
        server.abort();
        assert!(matches!(finished, Ok(Ok(()))));
        let ServerFrame::Text(frame) = first else {
            panic!("expected expired-session failure")
        };
        assert_eq!(
            frame["type"], "error",
            "no queue may precede the expired-session response"
        );
        assert_eq!(frame["code"], "authentication_expired");
        assert!(auth::recheck(&fixture.0, &successor).is_ok());
        assert!(!user::user_path(&fixture.0.data_dir).exists());
    });
}

fn send(socket: &mut Socket, frame: serde_json::Value) {
    socket.send_text(&frame.to_string());
}

fn start(socket: &mut Socket, tracks: &[&str], profile: Option<&str>) {
    let mut frame = serde_json::json!({
        "type":"start", "tracks":tracks, "interactive":true,
        "normalize":"off", "sample_rate":8000,
    });
    if let Some(profile) = profile {
        frame["profile"] = profile.into();
    }
    send(socket, frame);
}

fn next_text(socket: &mut Socket, kind: &str) -> serde_json::Value {
    match socket.next() {
        ServerFrame::Text(frame) => {
            assert_eq!(frame["type"], kind, "{frame}");
            frame
        }
        ServerFrame::Binary(_) => panic!("expected {kind}, received PCM"),
        ServerFrame::Close => panic!("closed before {kind}"),
    }
}

fn first_audio(socket: &mut Socket, epoch: u64) -> usize {
    loop {
        match socket.next() {
            ServerFrame::Binary(bytes) => return bytes.len() / 4,
            ServerFrame::Text(frame) => {
                assert_eq!(frame["epoch"], epoch, "{frame}");
                assert_eq!(frame["type"], "track", "{frame}");
            }
            ServerFrame::Close => panic!("closed before PCM"),
        }
    }
}

fn receive_audio(socket: &mut Socket, epoch: u64, minimum_frames: usize) {
    let mut received = 0;
    while received < minimum_frames {
        received += first_audio(socket, epoch);
    }
}

fn await_reset(socket: &mut Socket, epoch: u64) -> serde_json::Value {
    loop {
        match socket.next() {
            ServerFrame::Text(frame) if frame["type"] == "reset" => {
                assert_eq!(frame["epoch"], epoch, "{frame}");
                return frame;
            }
            // Old sent PCM and markers are discarded, never acknowledged as heard.
            ServerFrame::Text(frame) => assert_ne!(frame["type"], "error", "{frame}"),
            ServerFrame::Binary(_) => {}
            ServerFrame::Close => panic!("closed before reset"),
        }
    }
}

fn finish(socket: &mut Socket, epoch: u64) -> Vec<serde_json::Value> {
    let mut frames = 0_u64;
    let mut records = Vec::new();
    loop {
        match socket.next() {
            ServerFrame::Binary(bytes) => {
                frames += bytes.len() as u64 / 4;
                send(
                    socket,
                    serde_json::json!({"type":"ack","epoch":epoch,"frames":frames}),
                );
            }
            ServerFrame::Text(frame) => match frame["type"].as_str().unwrap() {
                "track" | "track_end" | "format" => assert_eq!(frame["epoch"], epoch),
                "eof" => assert_eq!(frame["frames"], frames),
                "recorded" => records.push(frame),
                "saved" => {}
                _ => panic!("unexpected interactive frame: {frame}"),
            },
            ServerFrame::Close => return records,
        }
    }
}

fn stopped(socket: &mut Socket, epoch: u64, frames: u64) -> Vec<serde_json::Value> {
    send(
        socket,
        serde_json::json!({"type":"stop","epoch":epoch,"frames":frames}),
    );
    let mut records = Vec::new();
    loop {
        match socket.next() {
            ServerFrame::Text(frame) if frame["type"] == "recorded" => records.push(frame),
            ServerFrame::Text(frame) if frame["type"] == "saved" => {}
            ServerFrame::Text(frame) => assert_ne!(frame["type"], "error", "{frame}"),
            ServerFrame::Binary(_) => {}
            ServerFrame::Close => return records,
        }
    }
}

fn private_data(fixture: &Fixture) -> UserData {
    user::load(&user::user_path(&fixture.0.data_dir))
        .unwrap()
        .unwrap_or_default()
}

#[test]
fn repeated_dsp_starts_and_stops_do_not_compete_with_background_inspections() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 24_000).await;
        let album = {
            let catalog = fixture.0.catalog.read().await;
            EntityRef::of(catalog.as_ref().unwrap(), EntityKind::Release, 0)
                .unwrap()
                .to_token()
        };
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        // Exercise the HTTPS router's admission, also used by the desktop
        // loopback engine. TLS wrapping does not change these route policies.
        let app = crate::routing::remote_router(
            fixture.0.clone(),
            crate::security::RemoteAuthority::parse(&address.to_string()).unwrap(),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let token = login(address, "alice");
        let routed = fixture.0.remote_request_slots.try_acquire_many(2).unwrap();
        // Complete-track waveforms and ordinary catalogue reads can retain
        // these workers for much longer than the playback preparation deadline.
        let background = fixture.0.inspection_slots.try_acquire_many(2).unwrap();
        for visit in 0..12 {
            let (status, selection, _) = http(
                address,
                "GET",
                &format!(
                    "/api/me/v1/presentation/playback?ref={}",
                    crate::test_support::encoded(&album)
                ),
                Some(&token),
                "",
            );
            assert_eq!(status, 200, "visit {visit}: {selection}");
            assert_eq!(selection["items"][0]["reference"], installed.reference);
            let mut socket = upgraded_socket(address, &token);
            send(
                &mut socket,
                serde_json::json!({
                    "type":"start", "track":installed.reference,
                    "interactive":true, "normalize":"off", "client_dsp":true,
                    "album_dsp":"client",
                }),
            );
            assert_eq!(next_text(&mut socket, "queue")["epoch"], 0);
            assert_eq!(next_text(&mut socket, "format")["sample_rate"], 8000);
            assert!(first_audio(&mut socket, 0) >= 80);
            let records = stopped(&mut socket, 0, 80);
            assert_eq!(records.len(), 1, "visit {visit}");
            assert_eq!(records[0]["ms_played"], 10);
            assert_eq!(records[0]["completed"], false);
            drop(socket);
            tokio::time::timeout(Duration::from_secs(1), async {
                while fixture.0.playback_slots.available_permits() != MAX_PLAYBACKS {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("a stopped visit must release its playback slot");
        }
        assert_eq!(private_data(&fixture).plays.len(), 12);
        assert_eq!(fixture.0.inspection_slots.available_permits(), 0);
        assert_eq!(fixture.0.remote_request_slots.available_permits(), 0);
        drop(routed);
        drop(background);
        server.abort();
    });
}

fn owner(fixture: &Fixture, name: &str) -> String {
    fixture.accounts().find(name).unwrap().id.clone()
}

#[test]
fn interactive_submillisecond_consumption_keeps_coverage_without_recorded_events() {
    test_runtime().block_on(async {
        let mut differences = Vec::new();
        for frames in [1, 8] {
            let fixture = Fixture::new();
            let installed = install_wav(&fixture, frames).await;
            let (address, server) = start_server(fixture.0.clone()).await;
            let token = login(address, "alice");
            let alice = owner(&fixture, "alice");
            let selection = serde_json::json!({"reference":installed.reference,"selected":true});
            let (status, reply, _) = http(
                address,
                "POST",
                "/api/me/v1/listen-later",
                Some(&token),
                &selection.to_string(),
            );
            assert_eq!(status, 200, "{reply}");
            let mut socket = upgraded_socket(address, &token);
            start(&mut socket, &[&installed.reference], None);
            next_text(&mut socket, "queue");
            next_text(&mut socket, "format");
            let recorded = finish(&mut socket, 0);
            let data = private_data(&fixture);
            assert!(
                data.listen_later.is_empty(),
                "the acknowledged source is covered"
            );
            assert_eq!(data.listen_later.completed.len(), 1);
            assert_eq!(data.listen_later.completed[0].owner, alice);
            assert_eq!(
                data.listen_later.completed[0].reference,
                installed.reference
            );
            if frames == 1 {
                assert!(data.plays.is_empty());
                assert!(data.counts.is_empty());
                if !recorded.is_empty() {
                    differences.push(format!(
                        "one frame at 8 kHz is not a recorded millisecond: {recorded:?}"
                    ));
                }
            } else {
                assert_eq!(recorded.len(), 1);
                assert_eq!(recorded[0]["ms_played"], 1);
                assert_eq!(recorded[0]["completed"], true);
                assert_eq!(data.plays.len(), 1);
                assert_eq!(data.plays[0].ms_played, 1);
                assert_eq!(data.plays[0].position_ms, Some(1));
                assert!(data.plays[0].completed);
            }
            server.abort();
        }
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    });
}

#[test]
fn pcm_seek_at_a_join_targets_the_last_heard_occurrence_and_preserves_resume() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 800).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let alice = owner(&fixture, "alice");
        for (profile, successor_frames, target, saved_position, replace_tail) in [
            ("at-join", 0, 1, 0, false),
            ("past-join", 16, 2, 2, false),
            ("at-join-with-edit", 0, 1, 0, true),
        ] {
            let mut socket = upgraded_socket(address, &token);
            start(
                &mut socket,
                &[&installed.reference, &installed.reference],
                Some(profile),
            );
            next_text(&mut socket, "queue");
            assert_eq!(next_text(&mut socket, "format")["sample_rate"], 8_000);
            let boundary = loop {
                match socket.next() {
                    ServerFrame::Text(frame) if frame["type"] == "track_end" => {
                        assert_eq!(frame["occurrence"], 1);
                        break frame["end_frame"].as_u64().unwrap();
                    }
                    ServerFrame::Text(frame) => assert_eq!(frame["type"], "track"),
                    ServerFrame::Binary(_) => {}
                    ServerFrame::Close => panic!("closed before the first track ended"),
                }
            };
            assert_eq!(boundary, 800);
            assert_eq!(next_text(&mut socket, "track")["occurrence"], 2);
            assert!(first_audio(&mut socket, 0) >= 16);
            send(
                &mut socket,
                serde_json::json!({
                    "type":"seek", "epoch":0, "frames":boundary + successor_frames, "position_ms":40,
                }),
            );
            let reset = await_reset(&mut socket, 1);
            assert_eq!(reset["current_occurrence"], target);
            assert_eq!(reset["position_ms"], 40);
            send(&mut socket, serde_json::json!({"type":"reset_ack","epoch":1}));
            let format = next_text(&mut socket, "format");
            assert_eq!(format["occurrence"], target);
            assert_eq!(format["position_ms"], 40);
            let records = if replace_tail {
                send(
                    &mut socket,
                    serde_json::json!({
                        "type":"edit_queue", "epoch":1, "frames":0, "revision":reset["revision"],
                        "items":[{"track":installed.reference}],
                    }),
                );
                let reset = await_reset(&mut socket, 2);
                assert_eq!(reset["current_occurrence"], 1);
                assert_eq!(reset["items"][1]["occurrence"], 3);
                send(&mut socket, serde_json::json!({"type":"reset_ack","epoch":2}));
                stopped(&mut socket, 2, 0)
            } else {
                stopped(&mut socket, 1, 0)
            };
            assert_eq!(records[0]["occurrence"], 1);
            assert_eq!(records[0]["ms_played"], 100);
            assert_eq!(
                records[0]["completed"], true,
                "an abandoned seek must preserve the occurrence already heard to its end"
            );

            let data = private_data(&fixture);
            let saved = data.playback_state(&alice, profile).unwrap();
            assert_eq!(saved.current_occurrence, Some(if replace_tail { 3 } else { 2 }));
            assert_eq!(saved.position_ms, saved_position);
        }
        server.abort();
    });
}

#[test]
fn seek_resets_buffers_only_after_client_confirmation_and_counts_only_consumed_audio() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 24_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &[&installed.reference], None);
        let queue = next_text(&mut socket, "queue");
        assert_eq!(queue["epoch"], 0);
        assert_eq!(queue["items"][0]["occurrence"], 1);
        assert_eq!(next_text(&mut socket, "format")["position_ms"], 0);
        assert!(first_audio(&mut socket, 0) >= 80);
        send(
            &mut socket,
            serde_json::json!({
                "type":"seek","epoch":0,"frames":80,"position_ms":1250,
            }),
        );
        let reset = await_reset(&mut socket, 1);
        assert_eq!(reset["position_ms"], 1250);
        assert_eq!(reset["current_occurrence"], 1);
        assert!(
            socket.buffered.is_empty(),
            "no new PCM may follow an unconfirmed reset"
        );
        socket
            .stream
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let mut byte = [0_u8];
        assert!(matches!(socket.stream.peek(&mut byte), Err(error)
            if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)));
        socket
            .stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        send(
            &mut socket,
            serde_json::json!({"type":"reset_ack","epoch":1}),
        );
        let format = next_text(&mut socket, "format");
        assert_eq!(format["epoch"], 1);
        assert_eq!(format["position_ms"], 1250);
        let records = finish(&mut socket, 1);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["occurrence"], 1);
        assert_eq!(records[0]["ms_played"], 1760);
        assert_eq!(records[0]["completed"], false);
        let data = private_data(&fixture);
        assert_eq!(data.plays.len(), 1, "seeks retain one visit");
        assert_eq!(data.plays[0].ms_played, 1760);
        assert!(!data.plays[0].completed);
        let forward_position = data.plays[0].position_ms;
        server.abort();

        // A backward seek must move the source cursor backwards even though
        // consumed duration continues to grow across both epochs.
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 24_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &[&installed.reference], None);
        next_text(&mut socket, "queue");
        next_text(&mut socket, "format");
        receive_audio(&mut socket, 0, 8000);
        send(
            &mut socket,
            serde_json::json!({"type":"seek","epoch":0,"frames":8000,"position_ms":250}),
        );
        let reset = await_reset(&mut socket, 1);
        assert_eq!(reset["position_ms"], 250);
        send(
            &mut socket,
            serde_json::json!({"type":"reset_ack","epoch":1}),
        );
        assert_eq!(next_text(&mut socket, "format")["position_ms"], 250);
        receive_audio(&mut socket, 1, 80);
        let records = stopped(&mut socket, 1, 80);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["ms_played"], 1010);
        assert_eq!(records[0]["completed"], false);
        let data = private_data(&fixture);
        assert_eq!(data.plays.len(), 1);
        assert_eq!(data.plays[0].ms_played, 1010);
        assert!(!data.plays[0].completed);
        let backward_position = data.plays[0].position_ms;
        server.abort();
        assert_eq!(
            (forward_position, backward_position),
            (Some(3000), Some(260)),
            "history retains the last consumed source cursor, not the first or maximum cursor"
        );
    });
}

#[test]
fn future_queue_edit_discards_buffered_removed_tracks_and_preserves_stable_occurrences() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 4_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(
            &mut socket,
            &[
                &installed.reference,
                &installed.reference,
                &installed.reference,
                &installed.reference,
            ],
            None,
        );
        let queue = next_text(&mut socket, "queue");
        next_text(&mut socket, "format");
        assert!(first_audio(&mut socket, 0) >= 800);
        send(
            &mut socket,
            serde_json::json!({
                "type":"edit_queue", "epoch":0, "frames":800, "revision":queue["revision"],
                "items":[{"occurrence":4},{"occurrence":3},{"track":installed.reference}],
            }),
        );
        let reset = await_reset(&mut socket, 1);
        assert_eq!(reset["position_ms"], 100);
        let ids: Vec<_> = reset["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["occurrence"].as_u64().unwrap())
            .collect();
        assert_eq!(ids, [1, 4, 3, 5]);
        assert_eq!(reset["revision"], queue["revision"].as_u64().unwrap() + 1);
        send(
            &mut socket,
            serde_json::json!({"type":"reset_ack","epoch":1}),
        );
        assert_eq!(next_text(&mut socket, "format")["position_ms"], 100);
        let records = finish(&mut socket, 1);
        let ids: Vec<_> = records
            .iter()
            .map(|frame| frame["occurrence"].as_u64().unwrap())
            .collect();
        assert_eq!(ids, [1, 4, 3, 5]);
        assert!(
            records
                .iter()
                .all(|frame| frame["ms_played"] == 500 && frame["completed"] == true)
        );
        let data = private_data(&fixture);
        assert_eq!(data.plays.len(), 4);
        assert!(
            data.plays
                .iter()
                .all(|listen| listen.ms_played == 500 && listen.completed)
        );
        assert_eq!(
            data.counts[0].count, 4,
            "removed buffered occurrence never became a listen"
        );
        server.abort();
    });
}

#[test]
fn native_clock_speaker_stream_refuses_future_queue_additions_and_keeps_consumed_audio() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 24_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        send(
            &mut socket,
            serde_json::json!({"type":"start", "track":installed.reference,
                "interactive":true, "normalize":"off", "native_channels":true}),
        );
        let queue = next_text(&mut socket, "queue");
        assert_eq!(queue["items"].as_array().unwrap().len(), 1);
        assert_eq!(next_text(&mut socket, "format")["sample_rate"], 8000);
        receive_audio(&mut socket, 0, 80);
        send(
            &mut socket,
            serde_json::json!({"type":"edit_queue", "epoch":0, "frames":80,
                "revision":queue["revision"], "items":[{"track":installed.reference}]}),
        );

        let mut recorded = Vec::new();
        loop {
            match socket.next() {
                ServerFrame::Text(frame) => match frame["type"].as_str().unwrap() {
                    "error" => {
                        assert_eq!(frame["code"], "invalid_control", "{frame}");
                        break;
                    }
                    "recorded" => recorded.push(frame),
                    "reset" | "saved" => panic!("the native-clock edit was accepted: {frame}"),
                    _ => {}
                },
                ServerFrame::Binary(_) => {}
                ServerFrame::Close => panic!("the rejected edit must be reported"),
            }
        }
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0]["occurrence"], 1);
        assert_eq!(recorded[0]["ms_played"], 10);
        assert_eq!(recorded[0]["completed"], false);
        let data = private_data(&fixture);
        assert_eq!(data.plays.len(), 1);
        assert!(data.playback_states.is_empty());
        server.abort();
    });
}

#[test]
fn unavailable_queue_additions_preserve_the_named_queue_and_its_acknowledged_cursor() {
    test_runtime().block_on(async {
        for missing in [true, false] {
            let fixture = Fixture::new();
            let installed = install_wav(&fixture, 24_000).await;
            let added =
                crate::playback_test_support::additional_flac(&fixture, "added.flac", false).await;
            let (address, server) = start_server(fixture.0.clone()).await;
            let token = login(address, "alice");
            let alice = owner(&fixture, "alice");
            let mut socket = upgraded_socket(address, &token);
            start(&mut socket, &[&installed.reference], Some("desktop"));
            let queue = next_text(&mut socket, "queue");
            next_text(&mut socket, "format");
            receive_audio(&mut socket, 0, 80);
            let before = private_data(&fixture)
                .playback_state(&alice, "desktop")
                .unwrap()
                .clone();

            let expected = if missing {
                std::fs::remove_file(&added.path).unwrap();
                "source_unavailable"
            } else {
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(&added.path)
                    .unwrap()
                    .set_len(0)
                    .unwrap();
                "source_changed"
            };
            send(
                &mut socket,
                serde_json::json!({"type":"edit_queue", "epoch":0, "frames":80,
                    "revision":queue["revision"], "items":[{"track":added.reference}]}),
            );

            let mut records = Vec::new();
            loop {
                match socket.next() {
                    ServerFrame::Text(frame) => match frame["type"].as_str().unwrap() {
                        "error" => {
                            assert_eq!(frame["code"], expected);
                            break;
                        }
                        "recorded" => records.push(frame),
                        "reset" | "saved" => panic!("the invalid edit was accepted: {frame}"),
                        _ => {}
                    },
                    ServerFrame::Binary(_) => {}
                    ServerFrame::Close => panic!("the failed edit must be reported"),
                }
            }
            assert_eq!(records.len(), 1);
            assert_eq!(records[0]["occurrence"], 1);
            assert_eq!(records[0]["ms_played"], 10);
            assert_eq!(records[0]["completed"], false);
            let data = private_data(&fixture);
            let saved = data.playback_state(&alice, "desktop").unwrap();
            assert_eq!(saved.entries, before.entries);
            assert_eq!(saved.revision, before.revision);
            assert_eq!(saved.current_occurrence, Some(1));
            assert_eq!(saved.position_ms, 10);
            assert_eq!(data.plays.len(), 1);
            server.abort();
        }
    });
}

#[test]
fn named_resume_survives_server_state_recreation_and_stays_private_to_its_owner() {
    check_named_resume(false);
}

#[test]
fn named_resume_accepts_a_source_cursor_beyond_the_manual_seek_limit() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        // A one-Hz source gives a real recording longer than one day without
        // storing or streaming a day's worth of ordinary audio for the test.
        let installed =
            crate::playback_test_support::install_wav_at_rate(&fixture, 86_403, 1, 1).await;
        let accounts = fixture.accounts();
        let (captured, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let profile = "long-source";
        let start = Start::parse(
            &serde_json::json!({
                "type":"start", "track":installed.reference, "interactive":true,
                "profile":profile, "normalize":"off",
            })
            .to_string(),
        )
        .unwrap();
        let mut saved = initial_state(&fixture.0, &captured, &start).await.unwrap();
        saved.position_ms = MAX_SEEK_POSITION_MS + 1000;
        saved.settings.sample_rate = Some(1);
        let mut data = private_data(&fixture);
        data.set_playback_state(saved.clone()).unwrap();
        user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();

        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        send(
            &mut socket,
            serde_json::json!({"type":"resume", "profile":profile}),
        );
        assert_eq!(
            next_text(&mut socket, "queue")["position_ms"],
            saved.position_ms
        );
        let format = next_text(&mut socket, "format");
        assert_eq!(format["position_ms"], saved.position_ms);
        assert_eq!(format["sample_rate"], 1);
        let records = finish(&mut socket, 0);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["ms_played"], 2000);
        assert_eq!(records[0]["completed"], false);
        let after = private_data(&fixture);
        let checkpoint = after.playback_state(&captured.owner, profile).unwrap();
        assert_eq!(checkpoint.current_occurrence, None);
        assert_eq!(checkpoint.position_ms, 0);
        server.abort();
    });
}

#[test]
fn named_resume_survives_sqlite_publication_without_loading_the_graph() {
    check_named_resume(true);
}

fn check_named_resume(sqlite: bool) {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 24_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(
            &mut socket,
            &[&installed.reference, &installed.reference],
            Some("desktop"),
        );
        next_text(&mut socket, "queue");
        next_text(&mut socket, "format");
        assert!(first_audio(&mut socket, 0) >= 800);
        assert_eq!(stopped(&mut socket, 0, 800)[0]["ms_played"], 100);
        let alice = owner(&fixture, "alice");
        let saved = private_data(&fixture)
            .playback_state(&alice, "desktop")
            .unwrap()
            .clone();
        assert_eq!(saved.position_ms, 100);
        assert_eq!(saved.entries.len(), 2);
        assert_eq!(saved.settings.normalize, Mode::Off);
        assert_eq!(saved.settings.sample_rate, Some(8_000));
        server.abort();
        let mut restarted = sample_state();
        restarted.data_dir = fixture.0.data_dir.clone();
        if sqlite {
            let legacy = store::catalog_path(&restarted.data_dir);
            let mut publication = runtime::storage_stamp(&legacy);
            *restarted.loaded_stamp.write().await = publication;
            {
                let _writer = StoreLock::try_acquire(&restarted.data_dir).unwrap();
                assert!(store::sqlite::migrate(&restarted.data_dir).unwrap());
            }
            let path = store::catalog_path(&restarted.data_dir);
            runtime::refresh_catalog(&path, &restarted, &mut publication, &mut None).await;
            assert!(restarted.catalog.read().await.is_none());
        } else {
            *restarted.catalog.write().await =
                store::load(&store::catalog_path(&restarted.data_dir)).unwrap();
        }
        let (address, server) = start_server(restarted.clone()).await;
        let token = login(address, "bob");
        let mut foreign = upgraded_socket(address, &token);
        send(
            &mut foreign,
            serde_json::json!({"type":"resume","profile":"desktop"}),
        );
        assert_eq!(next_text(&mut foreign, "error")["code"], "state_failed");
        let auditor = login(address, "auditor");
        let (_, response, _) = upgrade(address, &auditor);
        assert!(response.starts_with("HTTP/1.1 403"));
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        send(
            &mut socket,
            serde_json::json!({"type":"resume","profile":"desktop"}),
        );
        let queue = next_text(&mut socket, "queue");
        assert_eq!(queue["position_ms"], 100);
        assert_eq!(queue["revision"], saved.revision + 1);
        assert_eq!(next_text(&mut socket, "format")["position_ms"], 100);
        receive_audio(&mut socket, 0, 400);
        let records = stopped(&mut socket, 0, 400);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["ms_played"], 50);
        assert_eq!(records[0]["completed"], false);
        let data = private_data(&fixture);
        assert_eq!(
            data.playback_state(&alice, "desktop").unwrap().position_ms,
            150
        );
        assert_eq!(
            data.plays.len(),
            2,
            "resuming does not submit the previous listen twice"
        );
        assert_eq!(
            data.plays
                .iter()
                .map(|listen| listen.ms_played)
                .sum::<u64>(),
            150
        );
        assert!(data.plays.iter().all(|listen| listen.owner == alice));
        if sqlite {
            assert!(restarted.catalog.read().await.is_none());
        }
        server.abort();
    });
}

#[test]
fn stale_resume_identity_and_duplicate_live_profile_are_refused_without_overwriting_checkpoint() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 24_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &[&installed.reference], Some("desktop"));
        next_text(&mut socket, "queue");
        next_text(&mut socket, "format");
        first_audio(&mut socket, 0);
        let mut duplicate = upgraded_socket(address, &token);
        send(
            &mut duplicate,
            serde_json::json!({"type":"resume","profile":"desktop"}),
        );
        assert_eq!(next_text(&mut duplicate, "error")["code"], "state_conflict");
        stopped(&mut socket, 0, 800);
        let alice = owner(&fixture, "alice");
        let before = private_data(&fixture)
            .playback_state(&alice, "desktop")
            .unwrap()
            .clone();
        std::fs::write(&installed.path, [0_u8; 12]).unwrap();
        let metadata = std::fs::metadata(&installed.path).unwrap();
        {
            let mut guard = fixture.0.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            let file = &mut catalog.files[0];
            file.size = metadata.len();
            file.mtime = clock::mtime_seconds(&metadata);
            catalog
                .file_mtime_subseconds
                .insert(file.path.clone(), clock::mtime_subseconds(&metadata));
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        }
        let mut socket = upgraded_socket(address, &token);
        send(
            &mut socket,
            serde_json::json!({"type":"resume","profile":"desktop"}),
        );
        assert_eq!(next_text(&mut socket, "error")["code"], "source_changed");
        let after = private_data(&fixture);
        assert_eq!(after.playback_state(&alice, "desktop"), Some(&before));
        assert_eq!(after.plays.len(), 1);
        server.abort();
    });
}

#[test]
fn a_disc_chapter_streams_resumes_and_draws_its_waveform_until_its_clip_changes() {
    macro_rules! disc {
        ($name:literal) => {
            include_bytes!(concat!("../../aede-audio/tests/fixtures/bluray/", $name)).as_slice()
        };
    }
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let music = fixture.0.data_dir.join("disc-music");
        let bdmv = music.join("Example Concert/BDMV");
        std::fs::create_dir_all(bdmv.join("PLAYLIST")).unwrap();
        std::fs::create_dir_all(bdmv.join("STREAM")).unwrap();
        std::fs::write(bdmv.join("PLAYLIST/00001.mpls"), disc!("album.mpls")).unwrap();
        let clip = bdmv.join("STREAM/00001.m2ts");
        std::fs::write(&clip, disc!("stereo24.m2ts")).unwrap();
        let (catalog, report) =
            aede_core::scan::scan(&[music], None, &Default::default(), |_| {}).unwrap();
        assert!(report.failures.is_empty(), "{report:?}");
        let chapter = |name| {
            let mut tracks = catalog.tracks.iter();
            let track = tracks
                .find(|track| track.image_member.as_deref() == Some(name))
                .unwrap();
            EntityRef::of(&catalog, EntityKind::Track, track.id)
                .unwrap()
                .to_token()
        };
        let reference = chapter("chapter-002");
        store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        *fixture.0.catalog.write().await = Some(catalog.clone());
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");

        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &[&reference], Some("disc-profile"));
        next_text(&mut socket, "queue");
        let format = next_text(&mut socket, "format");
        let channels = format["channels"].as_u64().unwrap() as usize;
        assert_eq!((format["sample_rate"].as_u64(), channels), (Some(8000), 2));
        let mut received = 0;
        while received < 200 {
            match socket.next() {
                ServerFrame::Binary(bytes) => received += bytes.len() / (channels * 4),
                ServerFrame::Text(frame) => assert_eq!(frame["type"], "track", "{frame}"),
                ServerFrame::Close => panic!("the chapter closed before its checkpoint"),
            }
        }
        assert_eq!(stopped(&mut socket, 0, 200)[0]["ms_played"], 25);

        let mut socket = upgraded_socket(address, &token);
        let resume = serde_json::json!({"type":"resume","profile":"disc-profile"});
        send(&mut socket, resume.clone());
        assert_eq!(next_text(&mut socket, "queue")["position_ms"], 25);
        assert_eq!(next_text(&mut socket, "format")["position_ms"], 25);
        assert!(stopped(&mut socket, 0, 0).is_empty());

        let path = format!(
            "/api/v1/waveform?ref={}",
            crate::test_support::encoded(&reference)
        );
        let waveform = || http(address, "GET", &path, Some(&token), "");
        let (status, body, _) = waveform();
        assert_eq!((status, &body["duration_ms"]), (200, &50.into()), "{body}");

        std::fs::write(&clip, &disc!("stereo24.m2ts")[192..]).unwrap();
        assert_eq!(
            waveform().0,
            409,
            "a cached drawing cannot outlive its clip"
        );
        let mut socket = upgraded_socket(address, &token);
        send(&mut socket, resume);
        let ServerFrame::Text(first) = socket.next() else {
            panic!("a replaced clip must be refused explicitly");
        };
        assert_eq!(first["type"], "error", "{first}");
        server.abort();
    });
}

#[test]
fn cue_profile_resume_refuses_timing_changes_before_and_after_a_rescan() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let music = fixture.0.data_dir.join("cue-music");
        std::fs::create_dir(&music).unwrap();
        let audio = music.join("programme.ape");
        let cue = music.join("programme.cue");
        let original_audio = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
        std::fs::write(&audio, original_audio).unwrap();
        let sheet = "TITLE \"Example Edition\"\nPERFORMER \"Example Artist\"\nFILE \"programme.ape\" WAVE\nTRACK 01 AUDIO\nTITLE \"First\"\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nTITLE \"Second\"\nINDEX 01 00:01:00\n";
        std::fs::write(&cue, sheet).unwrap();
        let roots = [music];
        let (catalog, report) = aede_core::scan::scan(&roots, None, &Default::default(), |_| {}).unwrap();
        assert!(report.failures.is_empty(), "{report:?}");
        assert_eq!(catalog.tracks.len(), 2);
        let selected = catalog.tracks.iter().find(|track| track.image_member.as_deref() == Some("cue-track-02")).unwrap();
        let original_frames = catalog.image_entry(selected).unwrap().cue_frames().unwrap();
        let reference = EntityRef::of(&catalog, EntityKind::Track, selected.id).unwrap();
        store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        *fixture.0.catalog.write().await = Some(catalog.clone());
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let alice = owner(&fixture, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &[&reference.to_token()], Some("cue-profile"));
        next_text(&mut socket, "queue");
        let format = next_text(&mut socket, "format");
        assert_eq!(format["sample_rate"], 8000);
        let channels = format["channels"].as_u64().unwrap() as usize;
        let mut received = 0;
        while received < 800 {
            match socket.next() {
                ServerFrame::Binary(bytes) => received += bytes.len() / (channels * 4),
                ServerFrame::Text(frame) => assert_eq!(frame["type"], "track", "{frame}"),
                ServerFrame::Close => panic!("CUE source closed before the partial checkpoint"),
            }
        }
        let recorded = stopped(&mut socket, 0, 800);
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0]["ms_played"], 100);
        let saved = private_data(&fixture).playback_state(&alice, "cue-profile").unwrap().clone();
        assert_eq!(saved.position_ms, 100);
        assert_eq!(saved.entries[0].cue_frames, Some(original_frames));

        // Sheet text alone is not the selected programme identity.
        let retitled = sheet.replace("TITLE \"Second\"", "TITLE \"Retitled Second\"");
        std::fs::write(&cue, &retitled).unwrap();
        let (retagged, report) = aede_core::scan::scan(&roots, Some(&catalog), &Default::default(), |_| {}).unwrap();
        assert!(report.failures.is_empty(), "{report:?}");
        let track = retagged.track(reference.resolve(&retagged).unwrap()).unwrap();
        assert_eq!(track.title, "Retitled Second");
        assert_eq!(retagged.image_entry(track).unwrap().cue_frames(), Some(original_frames));
        store::save_catalog_only(&retagged, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        *fixture.0.catalog.write().await = Some(retagged.clone());
        let mut socket = upgraded_socket(address, &token);
        send(&mut socket, serde_json::json!({"type":"resume","profile":"cue-profile"}));
        assert_eq!(next_text(&mut socket, "queue")["position_ms"], 100);
        assert_eq!(next_text(&mut socket, "format")["position_ms"], 100);
        assert!(stopped(&mut socket, 0, 0).is_empty());
        let retained = private_data(&fixture);
        assert_eq!(retained.plays.len(), 1);
        let confirmed = retained.playback_state(&alice, "cue-profile").unwrap();
        assert_eq!(confirmed.position_ms, 100);

        // A legacy CUE checkpoint cannot establish that the selected interval is unchanged.
        let user_path = user::user_path(&fixture.0.data_dir);
        let proved = std::fs::read(&user_path).unwrap();
        let mut legacy: serde_json::Value = serde_json::from_slice(&proved).unwrap();
        assert!(legacy["playback_states"][0]["entries"][0].as_object_mut().unwrap().remove("cue_frames").is_some());
        std::fs::write(&user_path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let before = std::fs::read(&user_path).unwrap();
        let mut socket = upgraded_socket(address, &token);
        send(&mut socket, serde_json::json!({"type":"resume","profile":"cue-profile"}));
        let failure = next_text(&mut socket, "error");
        assert_eq!(failure["code"], "source_changed", "{failure}");
        assert!(matches!(socket.next(), ServerFrame::Close));
        socket.close();
        let profile = (alice.clone(), "cue-profile".to_owned());
        tokio::time::timeout(Duration::from_secs(5), async {
            while fixture.0.player_profiles.lock().unwrap().contains(&profile) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("a refused resume must release its profile after the close handshake");
        assert_eq!(std::fs::read(&user_path).unwrap(), before, "legacy refusal must preserve its checkpoint and history");
        std::fs::write(&user_path, proved).unwrap();

        std::fs::write(&cue, retitled.replace("INDEX 01 00:01:00", "INDEX 01 00:01:01")).unwrap();
        let before = std::fs::read(&user_path).unwrap();
        let mut socket = upgraded_socket(address, &token);
        send(&mut socket, serde_json::json!({"type":"resume","profile":"cue-profile"}));
        let ServerFrame::Text(first) = socket.next() else {
            panic!("a stale CUE interval must be refused explicitly before rescanning");
        };
        assert_eq!(first["type"], "error", "resume announced a stale interval: {first}");
        assert_eq!(first["code"], "source_changed", "{first}");
        assert!(matches!(socket.next(), ServerFrame::Close));
        socket.close();
        tokio::time::timeout(Duration::from_secs(5), async {
            while fixture.0.player_profiles.lock().unwrap().contains(&profile) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("a refused resume must release its profile after the close handshake");
        assert_eq!(std::fs::read(&user_path).unwrap(), before);

        let (changed, report) = aede_core::scan::scan(&roots, Some(&retagged), &Default::default(), |_| {}).unwrap();
        assert!(report.failures.is_empty(), "{report:?}");
        let track = changed.track(reference.resolve(&changed).unwrap()).unwrap();
        assert_eq!(EntityRef::of(&changed, EntityKind::Track, track.id), Some(reference.clone()));
        assert_ne!(changed.image_entry(track).unwrap().cue_frames(), Some(original_frames));
        let file = changed.file(track.file_id).unwrap();
        assert_eq!(file.size, saved.entries[0].source.size);
        assert_eq!(file.mtime, saved.entries[0].source.mtime);
        assert_eq!(changed.file_mtime_subseconds.get(&file.path).copied(), saved.entries[0].source.mtime_ns);
        store::save_catalog_only(&changed, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        *fixture.0.catalog.write().await = Some(changed);
        let before = std::fs::read(&user_path).unwrap();
        let mut socket = upgraded_socket(address, &token);
        send(&mut socket, serde_json::json!({"type":"resume","profile":"cue-profile"}));
        let first = match socket.next() {
            ServerFrame::Text(frame) => frame,
            ServerFrame::Binary(_) => panic!("changed CUE resume emitted PCM"),
            ServerFrame::Close => panic!("changed CUE resume closed without an explicit refusal"),
        };
        socket.close();
        let after = std::fs::read(&user_path).unwrap();
        server.abort();
        assert_eq!(first["type"], "error", "changed timing must refuse before any queue or format: {first}");
        assert_eq!(first["code"], "source_changed", "{first}");
        assert_eq!(after, before, "refused resume must retain the saved checkpoint and history bytes");
        assert_eq!(std::fs::read(&audio).unwrap(), original_audio);
    });
}

#[test]
fn revoked_session_cannot_publish_a_later_checkpoint_or_listen() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 24_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &[&installed.reference], Some("desktop"));
        next_text(&mut socket, "queue");
        next_text(&mut socket, "format");
        receive_audio(&mut socket, 0, 1600);
        assert_eq!(
            private_data(&fixture)
                .playback_state(&owner(&fixture, "alice"), "desktop")
                .unwrap()
                .position_ms,
            0,
            "receipt and buffering never advance the saved cursor"
        );
        tokio::time::sleep(Duration::from_millis(5_200)).await;
        send(
            &mut socket,
            serde_json::json!({"type":"ack","epoch":0,"frames":800}),
        );
        let alice = owner(&fixture, "alice");
        let mut checkpointed = false;
        for _ in 0..120 {
            if private_data(&fixture)
                .playback_state(&alice, "desktop")
                .is_some_and(|state| state.position_ms == 100)
            {
                checkpointed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(checkpointed, "growing ACK is a durable bounded checkpoint");
        let before = private_data(&fixture)
            .playback_state(&alice, "desktop")
            .unwrap()
            .clone();
        assert_eq!(
            http(address, "DELETE", "/api/auth/v1/session", Some(&token), "").0,
            204
        );
        send(
            &mut socket,
            serde_json::json!({"type":"stop","epoch":0,"frames":1600}),
        );
        loop {
            match socket.next() {
                ServerFrame::Text(frame) if frame["type"] == "error" => {
                    assert_eq!(frame["code"], "authentication_expired");
                    break;
                }
                ServerFrame::Text(_) | ServerFrame::Binary(_) => {}
                ServerFrame::Close => panic!("closed without authorization error"),
            }
        }
        let after = private_data(&fixture);
        assert_eq!(after.playback_state(&alice, "desktop"), Some(&before));
        assert!(
            after.plays.is_empty(),
            "revocation blocks pending batch publication"
        );
        server.abort();
    });
}

#[test]
fn abandoned_or_invalid_seek_keeps_the_last_consumed_resume_cursor() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 24_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let alice = owner(&fixture, "alice");
        for (confirm, profile) in [(false, "abandoned"), (true, "invalid")] {
            let mut socket = upgraded_socket(address, &token);
            start(&mut socket, &[&installed.reference], Some(profile));
            next_text(&mut socket, "queue");
            next_text(&mut socket, "format");
            receive_audio(&mut socket, 0, 80);
            send(
                &mut socket,
                serde_json::json!({
                    "type":"seek","epoch":0,"frames":80,"position_ms":9000,
                }),
            );
            let reset = await_reset(&mut socket, 1);
            assert_eq!(reset["position_ms"], 9000);
            if confirm {
                send(
                    &mut socket,
                    serde_json::json!({"type":"reset_ack","epoch":1}),
                );
                let recorded = next_text(&mut socket, "recorded");
                assert_eq!(recorded["ms_played"], 10);
                assert_eq!(recorded["completed"], false);
                assert_eq!(next_text(&mut socket, "error")["code"], "invalid_seek");
            } else {
                socket.close();
            }
            drop(socket);
            let mut saved = None;
            for _ in 0..120 {
                let data = {
                    // Closing the socket can still leave a history write in progress.
                    let _read =
                        playback_read_lock(&fixture.0.data_dir, Duration::from_secs(3)).unwrap();
                    private_data(&fixture)
                };
                if data.plays.len() == if confirm { 2 } else { 1 } {
                    saved = data.playback_state(&alice, profile).cloned();
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            let saved =
                saved.expect("failed seeks retain the confirmed bookmark and partial listen");
            assert_eq!(
                saved.position_ms, 10,
                "requested seek is not a verified cursor"
            );
            assert_eq!(saved.current_occurrence, Some(1));
            assert_eq!(saved.revision, reset["revision"].as_u64().unwrap());
        }
        server.abort();
    });
}

#[test]
fn named_seek_keeps_the_saved_cursor_until_new_pcm_is_consumed() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 24_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let alice = owner(&fixture, "alice");
        for (profile, consumed, edit_tail, expected_position) in [
            ("buffered", 0, false, 10),
            ("buffered-and-edited", 0, true, 10),
            ("acknowledged", 80, false, 510),
        ] {
            let mut socket = upgraded_socket(address, &token);
            start(
                &mut socket,
                &[&installed.reference, &installed.reference],
                Some(profile),
            );
            next_text(&mut socket, "queue");
            next_text(&mut socket, "format");
            receive_audio(&mut socket, 0, 80);
            send(
                &mut socket,
                serde_json::json!({"type":"seek","epoch":0,"frames":80,"position_ms":500}),
            );
            let reset = await_reset(&mut socket, 1);
            send(
                &mut socket,
                serde_json::json!({"type":"reset_ack","epoch":1}),
            );
            assert_eq!(next_text(&mut socket, "format")["position_ms"], 500);
            receive_audio(&mut socket, 1, 80);

            let (epoch, future_occurrence) = if edit_tail {
                send(
                    &mut socket,
                    serde_json::json!({
                        "type":"edit_queue", "epoch":1, "frames":0, "revision":reset["revision"],
                        "items":[{"track":installed.reference}],
                    }),
                );
                let reset = await_reset(&mut socket, 2);
                assert_eq!(reset["position_ms"], 500);
                assert_eq!(reset["items"][1]["occurrence"], 3);
                send(
                    &mut socket,
                    serde_json::json!({"type":"reset_ack","epoch":2}),
                );
                assert_eq!(next_text(&mut socket, "format")["position_ms"], 500);
                receive_audio(&mut socket, 2, 80);
                (2, 3)
            } else {
                (1, 2)
            };
            let records = stopped(&mut socket, epoch, consumed);
            assert_eq!(records.len(), 1);
            assert_eq!(records[0]["ms_played"], 10 + consumed / 8);
            let data = private_data(&fixture);
            let saved = data.playback_state(&alice, profile).unwrap();
            assert_eq!(saved.current_occurrence, Some(1));
            assert_eq!(saved.position_ms, expected_position);
            assert_eq!(saved.entries[1].occurrence, future_occurrence);
        }
        server.abort();
    });
}

#[test]
fn previous_epoch_ack_cannot_complete_a_new_buffer_reset() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 24_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &[&installed.reference], None);
        next_text(&mut socket, "queue");
        next_text(&mut socket, "format");
        first_audio(&mut socket, 0);
        send(
            &mut socket,
            serde_json::json!({"type":"seek","epoch":0,"frames":80,"position_ms":500}),
        );
        await_reset(&mut socket, 1);
        send(
            &mut socket,
            serde_json::json!({"type":"reset_ack","epoch":0}),
        );
        let frame = next_text(&mut socket, "recorded");
        assert_eq!(frame["ms_played"], 10);
        assert_eq!(next_text(&mut socket, "error")["code"], "invalid_control");
        server.abort();
    });
}

#[test]
fn malformed_controls_and_start_profiles_cannot_relax_the_public_contract() {
    for input in [
        r#"{"type":"ack","epoch":0,"frames":1,"frames":2}"#,
        r#"{"type":"ack","epoch":0,"frames":1,"extra":true}"#,
        r#"{"type":"seek","epoch":0,"frames":1,"position_ms":-1}"#,
        r#"{"type":"edit_queue","epoch":0,"frames":1,"revision":1,"items":[{"occurrence":2,"extra":true}]}"#,
        r#"{"type":"stop","epoch":null,"frames":0}"#,
        r#"{"type":"pause","epoch":0,"frames":0}"#,
    ] {
        assert!(
            serde_json::from_str::<Frame>(input).is_err(),
            "accepted {input}"
        );
    }
    assert!(
        Start::parse(r#"{"type":"start","track":"track:sample","profile":"desktop"}"#).is_err()
    );
    assert!(Start::parse(r#"{"type":"resume","profile":"desktop","sample_rate":48000}"#).is_err());
}

#[test]
fn invalid_future_edits_leave_queue_identity_and_next_occurrence_counter_unchanged() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let reference = EntityRef::parse_token(&installed.reference).unwrap();
        let (sources, _) = current_sources(&fixture.0, &[reference]).await.unwrap();
        let original = PlaybackState {
            owner: "local".into(),
            profile: "desktop".into(),
            session_id: "test_session".into(),
            revision: 1,
            entries: (1..=3).map(|id| entry(&sources[0], id)).collect(),
            current_occurrence: Some(1),
            position_ms: 0,
            settings: PlaybackSettings::default(),
            updated_at: 0,
        };
        for (revision, items) in [
            (
                2,
                vec![Item {
                    occurrence: Some(2),
                    track: None,
                }],
            ),
            (
                1,
                vec![Item {
                    occurrence: Some(1),
                    track: None,
                }],
            ),
            (
                1,
                vec![
                    Item {
                        occurrence: Some(2),
                        track: None,
                    },
                    Item {
                        occurrence: Some(2),
                        track: None,
                    },
                ],
            ),
            (
                1,
                vec![Item {
                    occurrence: Some(2),
                    track: Some(installed.reference.clone()),
                }],
            ),
            (
                1,
                vec![Item {
                    occurrence: None,
                    track: None,
                }],
            ),
            (
                1,
                vec![Item {
                    occurrence: None,
                    track: Some("artist:sample".into()),
                }],
            ),
            (
                1,
                (0..MAX_QUEUE_TRACKS)
                    .map(|_| Item {
                        occurrence: None,
                        track: Some(installed.reference.clone()),
                    })
                    .collect(),
            ),
        ] {
            let mut snapshot = original.clone();
            let mut next_id = 3;
            assert_eq!(
                edit(&fixture.0, &mut snapshot, revision, items, &mut next_id)
                    .await
                    .unwrap_err()
                    .code,
                "invalid_control"
            );
            assert_eq!(snapshot, original);
            assert_eq!(next_id, 3);
        }
        let mut snapshot = original.clone();
        let mut next_id = MAX_EXACT_INTEGER;
        assert!(
            edit(
                &fixture.0,
                &mut snapshot,
                1,
                vec![Item {
                    occurrence: None,
                    track: Some(installed.reference)
                }],
                &mut next_id
            )
            .await
            .is_err()
        );
        assert_eq!(snapshot, original);
        assert_eq!(next_id, MAX_EXACT_INTEGER);
        let mut finished = original.clone();
        finished.current_occurrence = None;
        let mut next_id = 3;
        edit(
            &fixture.0,
            &mut finished,
            1,
            vec![Item {
                occurrence: None,
                track: Some(original.entries[0].track.to_token()),
            }],
            &mut next_id,
        )
        .await
        .unwrap();
        assert_eq!(
            finished.current_occurrence,
            Some(4),
            "an appended track after the consumed last boundary must actually become playable"
        );
        assert_eq!(finished.entries.len(), 4);
        assert_eq!(next_id, 4);
    });
}

#[test]
fn future_edit_refuses_a_missing_retained_source_and_allows_its_removal() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let current = install_wav(&fixture, 24_000).await;
        let missing =
            crate::playback_test_support::additional_flac(&fixture, "retained.flac", false).await;
        let references = [
            EntityRef::parse_token(&current.reference).unwrap(),
            EntityRef::parse_token(&missing.reference).unwrap(),
        ];
        let (sources, _) = current_sources(&fixture.0, &references).await.unwrap();
        let original = PlaybackState {
            owner: "local".into(),
            profile: "desktop".into(),
            session_id: "test_session".into(),
            revision: 1,
            entries: vec![
                entry(&sources[0], 1),
                entry(&sources[1], 2),
                entry(&sources[0], 3),
            ],
            current_occurrence: Some(1),
            position_ms: 10,
            settings: PlaybackSettings::default(),
            updated_at: 0,
        };
        std::fs::remove_file(missing.path).unwrap();

        let mut snapshot = original.clone();
        let mut next_id = 3;
        assert_eq!(
            edit(
                &fixture.0,
                &mut snapshot,
                1,
                vec![
                    Item {
                        occurrence: None,
                        track: Some(current.reference)
                    },
                    Item {
                        occurrence: Some(2),
                        track: None
                    },
                ],
                &mut next_id,
            )
            .await
            .unwrap_err()
            .code,
            "source_unavailable"
        );
        assert_eq!(snapshot, original);
        assert_eq!(next_id, 3);

        edit(
            &fixture.0,
            &mut snapshot,
            1,
            vec![Item {
                occurrence: Some(3),
                track: None,
            }],
            &mut next_id,
        )
        .await
        .unwrap();
        let mut expected = original;
        expected.entries.remove(1);
        assert_eq!(snapshot, expected);
        assert_eq!(next_id, 3);
    });
}

#[test]
fn exhausted_revision_refuses_queue_edits_without_persisting_the_rejected_tail() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 4_000).await;
        let reference = EntityRef::parse_token(&installed.reference).unwrap();
        let (sources, _) = current_sources(&fixture.0, &[reference]).await.unwrap();
        let alice = owner(&fixture, "alice");
        let imported = PlaybackState {
            owner: alice.clone(),
            profile: "revision_limit".into(),
            session_id: "imported_session".into(),
            revision: MAX_EXACT_INTEGER - 1,
            entries: (1..=2).map(|id| entry(&sources[0], id)).collect(),
            current_occurrence: Some(1),
            position_ms: 0,
            settings: PlaybackSettings {
                normalize: Mode::Off,
                sample_rate: Some(8000),
                ..PlaybackSettings::default()
            },
            updated_at: 0,
        };
        let mut data = UserData::default();
        data.set_playback_state(imported.clone()).unwrap();
        let mut stoppable = imported.clone();
        stoppable.profile = "revision_stop".into();
        data.set_playback_state(stoppable.clone()).unwrap();
        user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
        assert_eq!(private_data(&fixture).playback_state(&alice, &imported.profile), Some(&imported));
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        send(&mut socket, serde_json::json!({"type":"resume","profile":imported.profile}));
        let queue = next_text(&mut socket, "queue");
        assert_eq!(queue["revision"], MAX_EXACT_INTEGER);
        assert_eq!(queue["items"].as_array().unwrap().len(), 2);
        next_text(&mut socket, "format");
        first_audio(&mut socket, 0);
        assert_eq!(private_data(&fixture).playback_state(&alice, &imported.profile).unwrap().revision, MAX_EXACT_INTEGER);
        send(&mut socket, serde_json::json!({"type":"edit_queue","epoch":0,"frames":0,"revision":MAX_EXACT_INTEGER,"items":[]}));
        let failure = loop {
            match socket.next() {
                ServerFrame::Text(frame) if frame["type"] == "error" => break frame,
                ServerFrame::Text(frame) => assert!(matches!(frame["type"].as_str(), Some("track" | "track_end" | "eof")), "rejected edit must not announce a reset: {frame}"),
                ServerFrame::Binary(_) => {}
                ServerFrame::Close => panic!("exhausted revision closed without an explicit refusal"),
            }
        };
        assert_eq!(failure["code"], "invalid_control", "{failure}");
        assert!(matches!(socket.next(), ServerFrame::Close));
        socket.close();
        let profile = (alice.clone(), imported.profile.clone());
        tokio::time::timeout(Duration::from_secs(5), async {
            while fixture.0.player_profiles.lock().unwrap().contains(&profile) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("a refused edit must release its profile after the close handshake");
        let data = private_data(&fixture);
        let saved = data.playback_state(&alice, &imported.profile).unwrap();
        assert_eq!(saved.entries, imported.entries, "a refused edit must preserve both saved occurrences");
        assert_eq!(saved.revision, MAX_EXACT_INTEGER);
        assert_eq!(saved.current_occurrence, Some(1));
        assert_eq!(saved.position_ms, 0);
        assert!(data.plays.is_empty() && data.counts.is_empty(), "unacknowledged PCM creates no listening evidence");

        let mut socket = upgraded_socket(address, &token);
        send(&mut socket, serde_json::json!({"type":"resume","profile":stoppable.profile}));
        assert_eq!(next_text(&mut socket, "queue")["revision"], MAX_EXACT_INTEGER);
        next_text(&mut socket, "format");
        first_audio(&mut socket, 0);
        send(&mut socket, serde_json::json!({"type":"stop","epoch":0,"frames":0}));
        let mut confirmed = false;
        loop {
            match socket.next() {
                ServerFrame::Text(frame) if frame["type"] == "saved" => {
                    assert_eq!(frame["revision"], MAX_EXACT_INTEGER);
                    assert_eq!(frame["completed"], false);
                    confirmed = true;
                }
                ServerFrame::Text(frame) => assert!(matches!(frame["type"].as_str(), Some("track" | "track_end" | "eof")), "Stop must remain possible without a reset or error at the revision limit: {frame}"),
                ServerFrame::Binary(_) => {}
                ServerFrame::Close => break,
            }
        }
        socket.close();
        server.abort();
        assert!(confirmed, "Stop must confirm the unchanged revision");
        let data = private_data(&fixture);
        let saved = data.playback_state(&alice, &stoppable.profile).unwrap();
        assert_eq!(saved.entries, stoppable.entries);
        assert_eq!(saved.revision, MAX_EXACT_INTEGER);
        assert!(data.plays.is_empty() && data.counts.is_empty());
    });
}

#[test]
fn short_acknowledged_segments_accumulate_before_one_duration_rounding() {
    let source = TrackSource {
        album: None,
        album_dsp: None,
        image_member: None,
        sacd: None,
        reference: EntityRef::new(EntityKind::Track, "sample.wav"),
        path: PathBuf::from("sample.wav"),
        file: AudioFile::default(),
        mtime_subseconds: 0,
    };
    let entries = vec![entry(&source, 1)];
    let snapshot = PlaybackState {
        owner: "local".into(),
        profile: "desktop".into(),
        session_id: "test".into(),
        revision: 1,
        entries: entries.clone(),
        current_occurrence: Some(1),
        position_ms: 0,
        settings: PlaybackSettings::default(),
        updated_at: 0,
    };
    let epoch = Epoch {
        dsd_output: DsdOutput::Pcm,
        position_samples: None,
        number: 0,
        entries,
        base: snapshot,
        sender: None,
        failed: Arc::new(AtomicBool::new(false)),
    };
    let mut visits = BTreeMap::new();
    let sources = vec![source];
    for segment in 1..=8 {
        let mut timeline = ListeningTimeline::default();
        timeline
            .begin(
                &TrackFrame {
                    kind: "track",
                    index: 0,
                    track: "track:sample.wav".into(),
                    start_frame: 0,
                    duration_ms: None,
                    position_ms: Some(0),
                    source_position: None,
                },
                0,
                8000,
                None,
                &sources,
            )
            .unwrap();
        assert!(
            timeline.listens(1, &sources).is_empty(),
            "legacy sub-millisecond contract remains unchanged"
        );
        accumulate(
            &mut visits,
            &epoch,
            &timeline,
            1,
            &sources,
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(visits[&1].listen.ms_played, u64::from(segment == 8));
        assert_eq!(visits[&1].frames, segment);
    }
    assert_eq!(visits.len(), 1);
    assert!(!visits[&1].listen.completed);
}

#[test]
fn saved_and_resumed_queues_retain_the_explicit_alac_layout_policy() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let accounts = fixture.accounts();
        let (captured, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let start = Start::parse(
            &serde_json::json!({
                "type":"start", "track":installed.reference, "interactive":true,
                "profile":"alac-policy", "normalize":"off", "assume_alac_layout":true,
            })
            .to_string(),
        )
        .unwrap();
        let snapshot = initial_state(&fixture.0, &captured, &start).await.unwrap();
        assert!(snapshot.settings.assume_alac_layout);
        let resume = Start::parse(r#"{"type":"resume","profile":"alac-policy"}"#).unwrap();
        let restored = initial_state(&fixture.0, &captured, &resume).await.unwrap();
        assert!(restored.settings.assume_alac_layout);
        assert_eq!(restored.entries, snapshot.entries);
    });
}

#[test]
fn resuming_a_named_single_track_retains_its_negotiated_pcm_window() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        send(
            &mut socket,
            serde_json::json!({
                "type":"start", "track":installed.reference, "interactive":true,
                "profile":"buffer", "normalize":"off", "sample_rate":8000, "pcm_window_ms":4000,
            }),
        );
        next_text(&mut socket, "queue");
        assert_eq!(
            next_text(&mut socket, "format")["max_unacknowledged_frames"],
            32_000
        );
        assert!(stopped(&mut socket, 0, 0).is_empty());

        let mut socket = upgraded_socket(address, &token);
        send(
            &mut socket,
            serde_json::json!({"type":"resume", "profile":"buffer"}),
        );
        next_text(&mut socket, "queue");
        assert_eq!(
            next_text(&mut socket, "format")["max_unacknowledged_frames"],
            32_000
        );
        assert!(stopped(&mut socket, 0, 0).is_empty());
        server.abort();
    });
}

#[test]
fn a_custom_single_track_window_cannot_be_extended_to_a_queue() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8_000).await;
        let reference = EntityRef::parse_token(&installed.reference).unwrap();
        let (sources, _) = current_sources(&fixture.0, &[reference]).await.unwrap();
        let mut snapshot = PlaybackState {
            owner: "local".into(),
            profile: "desktop".into(),
            session_id: "test_session".into(),
            revision: 1,
            entries: vec![entry(&sources[0], 1)],
            current_occurrence: Some(1),
            position_ms: 10,
            settings: PlaybackSettings {
                pcm_window_ms: 4000,
                ..PlaybackSettings::default()
            },
            updated_at: 0,
        };
        let original = snapshot.clone();
        let successor = || {
            vec![Item {
                occurrence: None,
                track: Some(installed.reference.clone()),
            }]
        };
        let mut next_id = 1;
        assert_eq!(
            edit(&fixture.0, &mut snapshot, 1, successor(), &mut next_id)
                .await
                .unwrap_err()
                .code,
            "invalid_control"
        );
        assert_eq!(snapshot, original);
        assert_eq!(next_id, 1);

        snapshot.settings.pcm_window_ms = PlaybackSettings::DEFAULT_PCM_WINDOW_MS;
        edit(&fixture.0, &mut snapshot, 1, successor(), &mut next_id)
            .await
            .unwrap();
        assert_eq!(snapshot.entries.len(), 2);
        assert_eq!(snapshot.entries[1].occurrence, 2);
        assert_eq!(snapshot.position_ms, 10);
    });
}

#[test]
fn high_rate_pcm_sessions_can_be_checkpointed_and_resumed_without_changing_the_clock() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let accounts = fixture.accounts();
        let (captured, _) = auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        for rate in [192_001,352_800,384_000] {
            let profile = format!("clock-{rate}");
            let start=Start::parse(&serde_json::json!({"type":"start","track":installed.reference,"interactive":true,"profile":profile,"normalize":"off","sample_rate":rate}).to_string()).unwrap();
            let saved=initial_state(&fixture.0,&captured,&start).await.expect("admitted high clock must persist");
            let resume=Start::parse(&serde_json::json!({"type":"resume","profile":profile}).to_string()).unwrap();
            let restored=initial_state(&fixture.0,&captured,&resume).await.unwrap();
            assert_eq!(restored.settings.sample_rate,Some(rate));assert_eq!(restored.entries,saved.entries);
        }
    });
}

#[test]
fn acknowledged_source_coverage_retires_listen_later_and_retains_completion_proof() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 4_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let body = serde_json::json!({"reference":installed.reference,"selected":true}).to_string();
        assert_eq!(
            crate::accounts_test_support::http(
                address,
                "POST",
                "/api/me/v1/listen-later",
                Some(&token),
                &body
            )
            .0,
            200
        );
        let mut socket = upgraded_socket(address, &token);
        start(&mut socket, &[&installed.reference], None);
        next_text(&mut socket, "queue");
        next_text(&mut socket, "format");
        finish(&mut socket, 0);
        let (status, queue, _) = crate::accounts_test_support::http(
            address,
            "GET",
            "/api/me/v1/listen-later",
            Some(&token),
            "",
        );
        assert_eq!(status, 200);
        assert!(queue["items"].as_array().unwrap().is_empty(), "{queue}");
        let data = private_data(&fixture);
        assert_eq!(data.listen_later.completed.len(), 1);
        server.abort();
    });
}

#[test]
fn separate_partial_sessions_complete_listen_later_without_inventing_a_complete_visit() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        assert_eq!(
            http(
                address,
                "POST",
                "/api/me/v1/listen-later",
                Some(&token),
                &serde_json::json!({"reference":installed.reference,"selected":true}).to_string()
            )
            .0,
            200
        );
        let mut first = upgraded_socket(address, &token);
        start(&mut first, &[&installed.reference], None);
        next_text(&mut first, "queue");
        next_text(&mut first, "format");
        receive_audio(&mut first, 0, 4_000);
        stopped(&mut first, 0, 4_000);
        let data = private_data(&fixture);
        assert_eq!(data.listen_later.len(), 1);
        assert_eq!(data.listen_later[0].tracks[0].spans, vec![[0, 500_000]]);
        let mut second = upgraded_socket(address, &token);
        start(&mut second, &[&installed.reference], None);
        next_text(&mut second, "queue");
        next_text(&mut second, "format");
        send(
            &mut second,
            serde_json::json!({"type":"seek","epoch":0,"frames":0,"position_ms":500}),
        );
        await_reset(&mut second, 1);
        send(
            &mut second,
            serde_json::json!({"type":"reset_ack","epoch":1}),
        );
        assert_eq!(next_text(&mut second, "format")["position_ms"], 500);
        finish(&mut second, 1);
        let data = private_data(&fixture);
        assert!(data.listen_later.is_empty());
        assert_eq!(data.listen_later.completed.len(), 1);
        assert_eq!(data.plays.len(), 2);
        assert!(data.plays.iter().all(|play| !play.completed));
        assert_eq!(
            aede_core::listening::completed_albums(
                fixture.0.catalog.read().await.as_ref().unwrap(),
                &data,
                &data.listen_later.completed[0].owner
            )
            .len(),
            1
        );
        server.abort();
    });
}

#[test]
fn source_selected_sub8k_clock_checkpoints_survive_stop_and_resume() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let mut wav = crate::playback_test_support::wav_bytes(4_000);
        wav[24..28].copy_from_slice(&4_000_u32.to_le_bytes());
        wav[28..32].copy_from_slice(&8_000_u32.to_le_bytes());
        let input = fixture.0.data_dir.join("source-clock.wav");
        std::fs::write(&input, &wav).unwrap();
        let (source, references) =
            crate::playback_test_support::install_native_fixture(&fixture, input, "source.wav")
                .await;
        assert_eq!(references.len(), 1);
        let catalog_path = store::catalog_path(&fixture.0.data_dir);
        let unchanged =
            [&source, &catalog_path].map(|path| (path.clone(), std::fs::read(path).unwrap()));
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let alice = owner(&fixture, "alice");
        let retire = |socket: &mut Socket, frames| {
            send(
                socket,
                serde_json::json!({"type":"stop","epoch":0,"frames":frames}),
            );
            let mut replies = Vec::new();
            loop {
                match socket.next() {
                    ServerFrame::Text(frame) => replies.push(frame),
                    ServerFrame::Binary(_) => {}
                    ServerFrame::Close => {
                        socket.close();
                        return replies;
                    }
                }
            }
        };
        let mut failures = Vec::new();
        for (profile, output_rate) in [(None, 4_000_u32), (Some("source-clock"), 4_000)] {
            let mut request = serde_json::json!({
                "type":"start", "tracks":references, "interactive":true, "normalize":"off",
            });
            if let Some(profile) = profile {
                request["profile"] = profile.into();
            }
            // Captured source clocks do not expand the explicit Start option.
            for invalid in [0_u32, 4_000, 7_999, 384_001] {
                let mut explicit = request.clone();
                explicit["sample_rate"] = invalid.into();
                if Start::parse(&explicit.to_string()).is_ok() {
                    failures.push(format!("explicit clock {invalid} must remain refused"));
                }
            }
            let mut socket = upgraded_socket(address, &token);
            send(&mut socket, request);
            next_text(&mut socket, "queue");
            let format = next_text(&mut socket, "format");
            if format["sample_rate"] != output_rate {
                failures.push(format!(
                    "profile={profile:?}: wrong initial format {format}"
                ));
            }
            let frames = u64::from(output_rate) / 10;
            receive_audio(&mut socket, 0, frames as usize);
            let replies = retire(&mut socket, frames);
            drop(socket);
            if replies.iter().any(|frame| frame["type"] == "error")
                || !replies.iter().any(|frame| frame["type"] == "saved")
                || !replies
                    .iter()
                    .any(|frame| frame["type"] == "recorded" && frame["ms_played"] == 100)
            {
                failures.push(format!(
                    "profile={profile:?}: Stop must save 100 ms: {replies:?}"
                ));
            }
            let data = private_data(&fixture);
            let Some(profile) = profile else {
                if !data.playback_states.is_empty() {
                    failures.push("transient playback must not create a named checkpoint".into());
                }
                continue;
            };
            let saved = data.playback_state(&alice, profile);
            if saved.is_none_or(|saved| {
                saved.position_ms != 100 || saved.settings.sample_rate != Some(output_rate)
            }) {
                failures.push(format!(
                    "profile={profile}: lost source clock or cursor: {saved:?}"
                ));
            }
            let listens = data.plays.len();
            let mut resumed = upgraded_socket(address, &token);
            send(
                &mut resumed,
                serde_json::json!({"type":"resume","profile":profile}),
            );
            let queue = next_text(&mut resumed, "queue");
            let format = next_text(&mut resumed, "format");
            if queue["position_ms"] != 100
                || format["position_ms"] != 100
                || format["sample_rate"] != output_rate
            {
                failures.push(format!(
                    "profile={profile}: wrong resumed cursor/clock: {queue}; {format}"
                ));
            }
            receive_audio(&mut resumed, 0, 1);
            let replies = retire(&mut resumed, 0);
            drop(resumed);
            if replies
                .iter()
                .any(|frame| frame["type"] == "error" || frame["type"] == "recorded")
                || !replies.iter().any(|frame| frame["type"] == "saved")
            {
                failures.push(format!(
                    "profile={profile}: unconsumed resume must preserve its checkpoint: {replies:?}"
                ));
            }
            let after = private_data(&fixture);
            if after.plays.len() != listens
                || after
                    .playback_state(&alice, profile)
                    .is_none_or(|saved| saved.position_ms != 100)
            {
                failures.push(format!(
                    "profile={profile}: resume replayed history or lost the confirmed cursor"
                ));
            }
        }
        server.abort();
        let _ = server.await;
        for (path, before) in unchanged {
            assert_eq!(std::fs::read(path).unwrap(), before);
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}
