use super::*;
use crate::{
    accounts_test_support::{Fixture, http, login},
    playback_test_support::{ServerFrame, install_wav, upgraded_socket, wav_bytes},
    test_support::{start_server, test_runtime},
};
use aede_core::{listen_later, model, tags::RawTags};

fn listen(source: TrackSource, index: usize) -> history::Listened {
    history::Listened {
        index,
        source,
        started_at: clock::now_seconds(),
        ms_played: 500,
        position_ms: 500,
        completed: true,
        started_stamp: u64::MAX,
        heard: vec![[0, 500_000]],
        end_us: Some(500_000),
    }
}

#[test]
fn history_refuses_retimed_cue_coverage_before_the_catalogue_is_rescanned() {
    let fixture = Fixture::new();
    let music = fixture.0.data_dir.join("cue-history");
    std::fs::create_dir(&music).unwrap();
    let audio = music.join("programme.ape");
    let cue = music.join("programme.cue");
    let original = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
    std::fs::write(&audio, original).unwrap();
    let sheet = concat!(
        "TITLE \"Example Edition\"\nPERFORMER \"Example Artist\"\nFILE \"programme.ape\" WAVE\n",
        "TRACK 01 AUDIO\nTITLE \"First\"\nINDEX 01 00:00:00\n",
        "TRACK 02 AUDIO\nTITLE \"Second\"\nINDEX 01 00:01:00\n",
    );
    std::fs::write(&cue, sheet).unwrap();
    let (catalog, report) =
        aede_core::scan::scan(&[music], None, &Default::default(), |_| {}).unwrap();
    assert!(report.failures.is_empty(), "{report:?}");
    let selected = catalog
        .tracks
        .iter()
        .find(|track| track.image_member.as_deref() == Some("cue-track-01"))
        .unwrap();
    let reference = EntityRef::of(&catalog, EntityKind::Track, selected.id).unwrap();
    let source = source_from_catalog(&catalog, &reference).unwrap();
    assert_eq!(source.file.properties.duration_ms, Some(1_000));
    store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();

    let accounts = fixture.accounts();
    let account = accounts.find("alice").unwrap();
    let (principal, _) = auth::start_session(&fixture.0, &accounts, account).unwrap();
    let mut visit = listen(source, 0);
    visit.position_ms = 1_000;
    visit.ms_played = 1_000;
    visit.heard = vec![[0, 1_000_000]];
    visit.end_us = Some(1_000_000);
    let record = ListenRecord {
        state: fixture.0.clone(),
        captured: principal,
        listens: vec![visit],
    };
    let path = user::user_path(&fixture.0.data_dir);
    let mut data = UserData::default();
    listen_later::set(&catalog, &mut data, &account.id, &reference, true, 1).unwrap();
    user::save(&data, &path).unwrap();
    let pending = std::fs::read(&path).unwrap();

    std::fs::write(&cue, sheet.replace("00:01:00", "00:01:01")).unwrap();
    validate_source(&record.listens[0].source).unwrap();
    let outcome = record.persist().unwrap();
    assert!(outcome.failed);
    assert!(outcome.saved.is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), pending);

    std::fs::write(&cue, sheet.replace("TITLE \"First\"", "TITLE \"Retitled\"")).unwrap();
    let outcome = record.persist().unwrap();
    assert!(!outcome.failed);
    assert_eq!(outcome.saved, [0]);
    let data = user::load(&path).unwrap().unwrap();
    assert!(data.listen_later.entries.is_empty());
    assert_eq!(data.listen_later.completed.len(), 1);
    assert_eq!(data.plays.len(), 1);
    assert_eq!(std::fs::read(&audio).unwrap(), original);
}

#[test]
fn sqlite_history_uses_current_disk_rows_and_preserves_unrelated_personal_evidence() {
    let (fixture, installed) = test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 4_000).await;
        (fixture, installed)
    });
    let state = &fixture.0;
    let reference = EntityRef::parse_token(&installed.reference).unwrap();
    let accounts = fixture.accounts();
    let account = accounts.find("alice").unwrap();
    let bob = &accounts.find("bob").unwrap().id;
    let (principal, _) = auth::start_session(state, &accounts, account).unwrap();
    let path = &state.data_dir;
    let user_path = user::user_path(path);
    let (first, second, release) = {
        let shared = state.catalog.blocking_read();
        let base = shared.as_ref().unwrap();
        let original = source_from_catalog(base, &reference).unwrap();
        let source = base.file(original.file.id).unwrap();
        let mut files = Vec::new();
        let mut seconds = Vec::new();
        for (name, album, track) in [
            ("01.wav", "First Album", "1"),
            ("02.wav", "First Album", "2"),
            ("03.wav", "Second Album", "1"),
        ] {
            let file_path = path.join(name);
            std::fs::write(&file_path, wav_bytes(4_000)).unwrap();
            let metadata = std::fs::metadata(&file_path).unwrap();
            let file_path = file_path.to_str().unwrap().to_owned();
            let mut tags = RawTags {
                properties: source.properties.clone(),
                ..RawTags::default()
            };
            tags.insert("album", album);
            tags.insert("artist", "Same artist");
            tags.insert("title", name);
            tags.insert("tracknumber", track);
            files.push(model::ScannedFile {
                path: file_path.clone(),
                size: metadata.len(),
                mtime: clock::mtime_seconds(&metadata),
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            });
            seconds.push((file_path, clock::mtime_subseconds(&metadata)));
        }
        let mut catalog = model::build(files, vec![], clock::now_seconds(), &[]);
        catalog.file_mtime_subseconds.extend(seconds);
        catalog.files[0].fingerprint = Some(aede_core::fingerprint::Fingerprint {
            data: "first-fingerprint".into(),
            seconds: 1,
        });
        let exact = |name: &str| {
            let key = path.join(name);
            let reference = EntityRef::new(EntityKind::Track, key.to_str().unwrap());
            source_from_catalog(&catalog, &reference).unwrap()
        };
        let first = exact("01.wav");
        let second = exact("02.wav");
        let release = first.album.clone().unwrap();
        assert_eq!(second.album, Some(release.clone()));
        let unrelated = exact("03.wav");
        let mut data = UserData::default();
        data.record_play(Play {
            owner: bob.clone(),
            track: unrelated.reference.clone(),
            at: 1,
            ms_played: 500,
            position_ms: Some(500),
            completed: true,
        });
        data.remember_played_file(catalog.file(unrelated.file.id).unwrap());
        listen_later::set(&catalog, &mut data, &account.id, &release, true, 1).unwrap();
        let _writer = StoreLock::try_acquire(path).unwrap();
        let legacy = store::catalog_path(path);
        store::save(&catalog, &legacy).unwrap();
        store::sqlite::migrate(path).unwrap();
        let retained_path = aede_core::conclusions::conclusions_path(path);
        let mut retained = aede_core::conclusions::load(&retained_path)
            .unwrap()
            .unwrap();
        let mut stale = retained.files[&first.file.path].clone();
        stale.size = second.file.size;
        stale.mtime = second.file.mtime;
        stale.mtime_subseconds = Some((second.mtime_subseconds + 1) % 1_000_000_000);
        retained.files.insert(second.file.path.clone(), stale);
        aede_core::conclusions::save(&retained, &retained_path).unwrap();
        user::save(&data, &user_path).unwrap();
        (first, second, release)
    };
    // The server still has the catalogue from before publication. The writer
    // must neither trust it nor hydrate a replacement full graph to save.
    let first_record = ListenRecord {
        state: state.clone(),
        captured: principal.clone(),
        listens: vec![listen(first.clone(), 0)],
    };
    let outcome = first_record.persist().unwrap();
    assert_eq!(outcome.saved, [0]);
    assert!(!outcome.failed);
    {
        let data = user::load(&user_path).unwrap().unwrap();
        assert_eq!(data.plays.len(), 2);
        assert_eq!(data.listen_later.iter().count(), 1);
        assert_eq!(data.listen_later.completed.len(), 1);
        assert!(
            data.track_identities
                .iter()
                .any(|row| row.path == first.file.path
                    && row.fingerprint.as_deref() == Some("first-fingerprint"))
        );
        assert!(
            data.track_identities
                .iter()
                .any(|row| row.path.ends_with("03.wav"))
        );
    }
    // Recreate the situation after restoring an older user.json into a
    // library where the current file has already moved to its new folder.
    let old = EntityRef::new(EntityKind::Track, "/old-library/02.wav");
    {
        let _writer = StoreLock::try_acquire(path).unwrap();
        let mut data = user::load(&user_path).unwrap().unwrap();
        let reader = store::sqlite::browse::Reader::open(&store::catalog_path(path))
            .unwrap()
            .unwrap();
        let catalogue = reader.track_source(&second.reference).unwrap();
        let mut previous_file = catalogue.file(second.file.id).unwrap().clone();
        previous_file.path = old.key.clone();
        data.remember_played_file(&previous_file);
        data.record_play(Play {
            owner: account.id.clone(),
            track: old.clone(),
            at: 1,
            ms_played: 345,
            position_ms: Some(345),
            completed: false,
        });
        user::save(&data, &user_path).unwrap();
    }
    std::fs::write(&first.path, wav_bytes(4_001)).unwrap();
    let outcome = ListenRecord {
        state: state.clone(),
        captured: principal,
        listens: vec![listen(first.clone(), 0), listen(second.clone(), 1)],
    }
    .persist()
    .unwrap();
    assert_eq!(outcome.saved, [1]);
    assert!(outcome.failed);
    let data = user::load(&user_path).unwrap().unwrap();
    assert_eq!(data.plays.len(), 4);
    assert_eq!(data.play_count(&account.id, &first.reference), 1);
    assert_eq!(data.play_count(&account.id, &second.reference), 2);
    assert_eq!(data.play_count(&account.id, &old), 0);
    assert!(
        data.track_identities
            .iter()
            .any(|row| { row.path == second.file.path && row.fingerprint.is_none() })
    );
    assert!(
        data.listen_later
            .iter()
            .all(|row| row.reference != release.to_token())
    );
    let trophies: serde_json::Value = serde_json::from_str(
        &data
            .client_preferences
            .iter()
            .find(|row| row.owner == account.id && row.key == "aede.achievements.v1")
            .unwrap()
            .value,
    )
    .unwrap();
    assert!(trophies["unlocked"]["albums-1"].is_number());
    assert!(trophies["unlocked"]["artists-1"].is_null());
}

#[test]
fn sqlite_playback_confirms_consumed_history_on_the_real_socket_without_loading_the_graph() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 4_000).await;
        let path = store::catalog_path(&fixture.0.data_dir);
        {
            let mut catalog = fixture.0.catalog.write().await;
            let catalog = catalog.as_mut().unwrap();
            let mut source_data = aede_core::json::Json::obj();
            source_data.set("format", "WAV".into());
            catalog.files[0].fingerprint = Some(aede_core::fingerprint::Fingerprint {
                data: "stream-fingerprint".into(),
                seconds: 1,
            });
            let file = &catalog.files[0];
            catalog.analyses.push(aede_core::analysis::FileAnalysis {
                path: file.path.clone(),
                source: "flaccompagnon".into(),
                size_bytes: file.size,
                modified_unix: file.mtime,
                source_data: Some(source_data),
                true_peak_dbtp: Some(-3.),
                ..Default::default()
            });
            store::save(catalog, &path).unwrap();
        }
        let mut publication = runtime::storage_stamp(&path);
        *fixture.0.loaded_stamp.write().await = publication;
        {
            let _writer = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
            store::sqlite::migrate(&fixture.0.data_dir).unwrap();
        }
        runtime::refresh_catalog(
            &store::catalog_path(&fixture.0.data_dir),
            &fixture.0,
            &mut publication,
            &mut None,
        )
        .await;
        assert!(fixture.0.catalog.read().await.is_none());
        let (address, server) = start_server(fixture.0.clone()).await;
        let alice = login(address, "alice");
        let prepare = format!(
            "/api/me/v1/presentation/playback?ref={}",
            crate::test_support::encoded(&installed.reference)
        );
        let (status, selection, _) = http(address, "GET", &prepare, Some(&alice), "");
        assert_eq!(status, 200, "{selection}");
        assert_eq!(selection["items"][0]["reference"], installed.reference);
        assert!(fixture.0.catalog.read().await.is_none());
        {
            let _reader = StoreLock::try_read(&fixture.0.data_dir).unwrap();
            let (status, again, _) = http(address, "GET", &prepare, Some(&alice), "");
            assert_eq!(status, 200, "{again}");
            assert_eq!(again, selection);
        }
        let mut socket = upgraded_socket(address, &alice);
        socket.send_text(
            &serde_json::json!({"type":"start","track":installed.reference,"normalize":"off","client_dsp":true})
                .to_string(),
        );
        let mut frames = 0;
        let mut formatted = false;
        let mut confirmed = false;
        loop {
            match socket.next() {
                ServerFrame::Binary(pcm) => {
                    frames += pcm.len() / 4;
                    socket
                        .send_text(&serde_json::json!({"type":"ack","frames":frames}).to_string());
                }
                ServerFrame::Text(frame) if frame["type"] == "recorded" => {
                    assert_eq!(frame["completed"], true);
                    assert_eq!(frame["ms_played"], 500);
                    confirmed = true;
                }
                ServerFrame::Text(frame) if frame["type"] == "format" => {
                    let peak = frame["pcm_peak"].as_f64().unwrap();
                    assert!((peak - 10_f64.powf(-3. / 20.)).abs() < 1e-6, "{frame}");
                    // The acknowledged source already has its evidence. A subsequent
                    // failure to read optional conclusions must not lose this listen.
                    let _writer = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
                    std::fs::write(
                        aede_core::conclusions::conclusions_path(&fixture.0.data_dir),
                        b"invalid conclusions",
                    )
                    .unwrap();
                    formatted = true;
                }
                ServerFrame::Text(frame) if frame["type"] == "error" => {
                    panic!("SQLite playback failed: {frame}");
                }
                ServerFrame::Text(_) => {}
                ServerFrame::Close => break,
            }
        }
        assert!(formatted);
        assert!(confirmed);
        assert_eq!(frames, 4_000);
        let data = user::load(&user::user_path(&fixture.0.data_dir))
            .unwrap()
            .unwrap();
        assert_eq!(data.plays.len(), 1);
        assert_eq!(data.plays[0].track.to_token(), installed.reference);
        assert_eq!(data.plays[0].position_ms, Some(500));
        assert_eq!(
            data.track_identities[0].fingerprint.as_deref(),
            Some("stream-fingerprint")
        );
        assert!(fixture.0.catalog.read().await.is_none());
        server.abort();
    });
}

#[test]
fn simultaneous_sqlite_playback_sessions_keep_every_confirmed_listen() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 4_000).await;
        {
            let _writer = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
            store::sqlite::migrate(&fixture.0.data_dir).unwrap();
        }
        *fixture.0.loaded_stamp.write().await =
            runtime::storage_stamp(&store::catalog_path(&fixture.0.data_dir));
        let (address, server) = start_server(fixture.0.clone()).await;
        let accounts = fixture.accounts();
        let reference = &installed.reference;
        let tokens = ["alice", "bob", "alice", "bob"].map(|name| login(address, name));
        std::thread::scope(|scope| {
            let (ready, arrivals) = std::sync::mpsc::channel();
            let mut releases = Vec::new();
            for token in tokens {
                let ready = ready.clone();
                let (release, wait) = std::sync::mpsc::channel();
                releases.push(release);
                scope.spawn(move || {
                    let mut socket = upgraded_socket(address, &token);
                    socket.send_text(
                        &serde_json::json!({"type":"start","track":reference,"normalize":"off"})
                            .to_string(),
                    );
                    let mut frames = 0;
                    loop {
                        match socket.next() {
                            ServerFrame::Binary(bytes) => frames += bytes.len() / 4,
                            ServerFrame::Text(frame) if frame["type"] == "eof" => {
                                assert_eq!(frames, 4_000);
                                assert_eq!(frame["frames"], frames);
                                ready.send(()).unwrap();
                                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                                socket.send_text(
                                    &serde_json::json!({"type":"ack","frames":frames}).to_string(),
                                );
                            }
                            ServerFrame::Text(frame) if frame["type"] == "recorded" => {
                                assert_eq!(frame["completed"], true);
                                assert_eq!(frame["ms_played"], 500);
                                break;
                            }
                            ServerFrame::Text(frame) if frame["type"] == "format" => {}
                            _ => panic!("playback session closed before saving its listen"),
                        }
                    }
                });
            }
            for _ in 0..releases.len() {
                arrivals.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            for release in releases {
                release.send(()).unwrap();
            }
        });
        let data = user::load(&user::user_path(&fixture.0.data_dir))
            .unwrap()
            .unwrap();
        let reference = EntityRef::parse_token(reference).unwrap();
        assert_eq!(data.plays.len(), 4);
        for name in ["alice", "bob"] {
            let owner = &accounts.find(name).unwrap().id;
            assert_eq!(data.play_count(owner, &reference), 2);
            assert_eq!(
                data.plays
                    .iter()
                    .filter(|play| &play.owner == owner)
                    .count(),
                2
            );
        }
        server.abort();
    });
}
