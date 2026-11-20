use super::*;
use crate::accounts_test_support::{Fixture, login};
use crate::playback_test_support::{ServerFrame, install_wav_at_rate, upgraded_socket};
use crate::test_support::{start_server, test_runtime};

pub(super) async fn album(fixture: &Fixture) -> (Vec<String>, Vec<PathBuf>) {
    let first = install_wav_at_rate(fixture, 48_000, 1, 48_000).await;
    let second = fixture.0.data_dir.join("second.wav");
    let paths = vec![first.path, second];
    for (path, amplitude) in paths.iter().zip([0.025_f32, 0.1]) {
        let mut bytes = crate::playback_test_support::wav_bytes(48_000);
        bytes[24..28].copy_from_slice(&48_000_u32.to_le_bytes());
        bytes[28..32].copy_from_slice(&96_000_u32.to_le_bytes());
        for (index, sample) in bytes[44..].as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let phase = std::f32::consts::TAU * 1000. * index as f32 / 48_000.;
            sample.copy_from_slice(&((phase.sin() * amplitude * 32_767.) as i16).to_le_bytes());
        }
        std::fs::write(path, bytes).unwrap();
    }
    let mut guard = fixture.0.catalog.write().await;
    let catalog = guard.as_mut().unwrap();
    let mut file = catalog.files[0].clone();
    file.id = catalog.files.len() as u32;
    let mut track = catalog.tracks[0].clone();
    track.id = catalog.tracks.len() as u32;
    track.file_id = file.id;
    catalog.releases[track.release_id.unwrap() as usize]
        .track_ids
        .push(track.id);
    let mut recording = catalog.recordings[track.recording_id as usize].clone();
    recording.id = catalog.recordings.len() as u32;
    recording.mbid = None;
    recording.track_ids = vec![track.id];
    for work in &recording.work_ids {
        catalog.works[*work as usize]
            .recording_ids
            .push(recording.id);
    }
    track.recording_id = recording.id;
    catalog.recordings.push(recording);
    catalog.files.push(file);
    catalog.tracks.push(track);
    for (file, path) in catalog.files.iter_mut().zip(&paths) {
        let metadata = std::fs::metadata(path).unwrap();
        file.path = path.to_str().unwrap().into();
        file.size = metadata.len();
        file.mtime = clock::mtime_seconds(&metadata);
        catalog
            .file_mtime_subseconds
            .insert(file.path.clone(), clock::mtime_subseconds(&metadata));
    }
    // Retain valid per-track evidence, as in a report predating album proofs.
    catalog.analyses = paths
        .iter()
        .map(|path| {
            let identity = aede_core::playback::loudness::identity(path).unwrap();
            let measured = aede_core::playback::loudness::measure_track(path)
                .unwrap()
                .unwrap();
            let mut source = aede_core::json::Json::obj();
            source.set("format", "WAV".into());
            aede_core::analysis::FileAnalysis {
                path: identity.path,
                source: "flaccompagnon".into(),
                size_bytes: identity.size,
                modified_unix: identity.mtime,
                integrated_lufs: Some(f64::from(measured.integrated_lufs)),
                true_peak_dbtp: measured.true_peak.map(|peak| f64::from(20. * peak.log10())),
                source_data: Some(source),
                ..Default::default()
            }
        })
        .collect();
    store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    let references = catalog
        .tracks
        .iter()
        .map(|track| {
            EntityRef::of(catalog, EntityKind::Track, track.id)
                .unwrap()
                .to_token()
        })
        .collect();
    (references, paths)
}

fn receive_pcm(address: std::net::SocketAddr, token: &str, start: serde_json::Value) -> Vec<f32> {
    let mut socket = upgraded_socket(address, token);
    socket.send_text(&start.to_string());
    let mut samples = Vec::new();
    let mut eof = false;
    let mut formatted = false;
    loop {
        match socket.next() {
            ServerFrame::Binary(bytes) => {
                assert!(formatted, "preparation cannot submit PCM before its format");
                samples.extend(
                    bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|sample| f32::from_le_bytes(*sample)),
                );
                socket.send_text(
                    &serde_json::json!({"type":"ack","frames":samples.len()}).to_string(),
                );
            }
            ServerFrame::Text(frame) => match frame["type"].as_str().unwrap() {
                "preparing" => {
                    assert!(!formatted);
                    assert_eq!(frame["stage"], "album_normalization");
                }
                "format" => {
                    formatted = true;
                    assert_eq!(frame["sample_rate"], 48_000);
                    assert_eq!(frame["channels"], 1);
                }
                "eof" => {
                    assert_eq!(frame["frames"], samples.len());
                    eof = true;
                }
                "error" => panic!("{frame}"),
                _ => {}
            },
            ServerFrame::Close => break,
        }
    }
    assert!(eof);
    samples
}

fn gain_db(actual: &[f32], original: &[f32]) -> f32 {
    assert_eq!(actual.len(), original.len());
    let energy = |samples: &[f32]| samples.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>();
    (10. * (energy(actual) / energy(original)).log10()) as f32
}

fn prepared_request(reference: &str) -> serde_json::Value {
    serde_json::json!({"type":"start","track":reference,"client_dsp":true,"normalize":"album","prepare_album_normalization":true})
}

#[test]
fn album_preparation_opt_in_is_strictly_scoped_to_native_album_pcm() {
    let base = prepared_request("track:source");
    assert!(
        Start::parse(&base.to_string())
            .unwrap()
            .prepare_album_normalization
    );
    for change in [
        serde_json::json!({"prepare_album_normalization":null}),
        serde_json::json!({"prepare_album_normalization":"true"}),
        serde_json::json!({"client_dsp":false}),
        serde_json::json!({"normalize":"off"}),
        serde_json::json!({"normalize":"track"}),
        serde_json::json!({"dsd_output":"dop"}),
        serde_json::json!({"pcm_encoding":"s32le"}),
        serde_json::json!({"profile":"saved"}),
    ] {
        let mut input = base.clone();
        for (key, value) in change.as_object().unwrap() {
            input[key] = value.clone();
        }
        assert!(Start::parse(&input.to_string()).is_err(), "{input}");
    }
    let mut queue = base;
    queue.as_object_mut().unwrap().remove("track");
    queue["tracks"] = serde_json::json!(["track:source"]);
    assert!(Start::parse(&queue.to_string()).is_err());
}

#[test]
fn native_album_preparation_uses_whole_catalogue_programme_without_changing_legacy_transport() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (references, paths) = album(&fixture).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let request = |mode| serde_json::json!({"type":"start","track":references[0],"client_dsp":true,"normalize":mode});
        let raw = receive_pcm(address, &token, request("off"));
        let track = receive_pcm(address, &token, request("track"));
        assert!(gain_db(&track, &raw) > 15., "the old report's track evidence is usable");
        let missing = receive_pcm(address, &token, request("album"));
        assert_eq!(missing, raw, "the reuse-only transport cannot invent album loudness");

        let cached_request = |reference: &str| {
            let mut input = prepared_request(reference);
            input["measure_album_normalization"] = serde_json::json!(false);
            input
        };
        let reuse_missing = receive_pcm(address, &token, cached_request(&references[0]));
        assert_eq!(reuse_missing, raw, "reuse-only full-album context never measures unknown loudness");
        let cache = aede_core::conclusions::load(&aede_core::conclusions::conclusions_path(&fixture.0.data_dir)).unwrap();
        assert!(cache.is_none_or(|cache| cache.loudness_programmes.is_empty()));

        let programme = aede_audio::loudness::ProgrammeCache::default()
            .measure(&paths, || Ok(()))
            .unwrap();
        let measurement = programme.measurement().unwrap();
        let expected_gain = -18. - measurement.integrated_lufs;
        let fallback = receive_pcm(address, &token, prepared_request(&references[0]));
        assert!((gain_db(&fallback, &raw) - expected_gain).abs() < 0.001);
        let held = aede_core::conclusions::load(&aede_core::conclusions::conclusions_path(&fixture.0.data_dir)).unwrap().unwrap();
        assert_eq!(held.loudness_programmes.len(), 1);
        assert_eq!(held.loudness_programmes[0].files.len(), 2);
        let other_raw = receive_pcm(address, &token, serde_json::json!({"type":"start","track":references[1],"normalize":"off"}));
        let other = receive_pcm(address, &token, cached_request(&references[1]));
        assert!((gain_db(&other, &other_raw) - expected_gain).abs() < 0.001, "both native voices use one full-album gain");
        std::fs::remove_file(aede_core::conclusions::conclusions_path(&fixture.0.data_dir)).unwrap();
        let proof = programme.report(aede_core::PCM_DECODER_PROVENANCE, || Ok(())).unwrap();
        {
            let mut guard = fixture.0.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.analyses[0].source_data.as_mut().unwrap().set(
                "album_loudness",
                aede_core::json::parse(&proof.to_string()).unwrap(),
            );
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        }
        let singleton = receive_pcm(address, &token, request("album"));
        assert_eq!(singleton, raw, "a native singleton does not carry its full album context");
        let queue = receive_pcm(address, &token, serde_json::json!({"type":"start","tracks":references,"normalize":"album"}));
        assert!((gain_db(&queue[..raw.len()], &raw) - (-18. - measurement.integrated_lufs)).abs() < 0.001);
        assert_eq!(queue.len(), 2 * raw.len());
        let conclusions = aede_core::conclusions::load(&aede_core::conclusions::conclusions_path(&fixture.0.data_dir)).unwrap();
        assert!(conclusions.is_none_or(|cache| cache.loudness_programmes.is_empty()), "transport never publishes a new measurement");
        let prepared = receive_pcm(address, &token, cached_request(&references[0]));
        assert!((gain_db(&prepared, &raw) - expected_gain).abs() < 0.001);
        assert!(!aede_core::conclusions::conclusions_path(&fixture.0.data_dir).exists(), "current FC evidence takes priority without remeasurement");
        {
            let mut guard = fixture.0.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            let mut stale = proof;
            stale["decoder"] = serde_json::json!("outdated decoder");
            catalog.analyses[0].source_data.as_mut().unwrap().set("album_loudness", aede_core::json::parse(&stale.to_string()).unwrap());
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        }
        let stale_reuse = receive_pcm(address, &token, cached_request(&references[0]));
        assert_eq!(stale_reuse, raw, "stale FC evidence cannot trigger decoding without permission");
        assert!(!aede_core::conclusions::conclusions_path(&fixture.0.data_dir).exists());
        let stale_fallback = receive_pcm(address, &token, prepared_request(&references[0]));
        assert!((gain_db(&stale_fallback, &raw) - expected_gain).abs() < 0.001);
        assert_eq!(aede_core::conclusions::load(&aede_core::conclusions::conclusions_path(&fixture.0.data_dir)).unwrap().unwrap().loudness_programmes.len(), 1);
        server.abort();
    });
}

#[test]
fn native_album_preparation_stop_before_admission_has_no_audio_history_or_measurement() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (references, _) = album(&fixture).await;
        let held = fixture
            .0
            .playback_preparation_slots
            .clone()
            .acquire_many_owned(2)
            .await
            .unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        let mut request = prepared_request(&references[0]);
        request["interactive"] = serde_json::json!(true);
        socket.send_text(&request.to_string());
        let ServerFrame::Text(queue) = socket.next() else {
            panic!("interactive queue before preparation")
        };
        assert_eq!(queue["type"], "queue");
        socket.send_text(&serde_json::json!({"type":"stop","epoch":0,"frames":0}).to_string());
        let mut saved = false;
        loop {
            match socket.next() {
                ServerFrame::Text(frame) => {
                    assert_eq!(
                        frame["type"], "saved",
                        "no format, error or history is expected: {frame}"
                    );
                    saved = true;
                }
                ServerFrame::Binary(_) => panic!("a cancelled preparation cannot emit PCM"),
                ServerFrame::Close => break,
            }
        }
        assert!(saved);
        assert_eq!(fixture.0.playback_preparation_slots.available_permits(), 0);
        assert!(!aede_core::conclusions::conclusions_path(&fixture.0.data_dir).exists());
        assert!(
            user::load(&user::user_path(&fixture.0.data_dir))
                .unwrap()
                .is_none()
        );
        drop(held);
        server.abort();
    });
}

#[test]
fn native_album_preparation_refuses_a_changed_future_member_before_any_pcm() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (references, paths) = album(&fixture).await;
        std::fs::write(&paths[1], b"changed future album source").unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        socket.send_text(&prepared_request(&references[0]).to_string());
        loop {
            match socket.next() {
                ServerFrame::Text(frame) if frame["type"] == "preparing" => {}
                ServerFrame::Text(frame) => {
                    assert_eq!(frame["type"], "error", "{frame}");
                    assert_eq!(frame["code"], "source_changed", "{frame}");
                    break;
                }
                _ => panic!("future member refusal must precede format and PCM"),
            }
        }
        assert!(!aede_core::conclusions::conclusions_path(&fixture.0.data_dir).exists());
        server.abort();
    });
}

#[test]
fn native_album_preparation_cannot_measure_a_future_member_hidden_from_its_owner() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (references, _) = album(&fixture).await;
        {
            let mut guard = fixture.0.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.artists.push(aede_core::model::Artist {
                id: 1,
                name: "Blocked".into(),
                sort_name: "Blocked".into(),
                key: "blocked".into(),
                ..Default::default()
            });
            catalog.credits.push(aede_core::model::Credit {
                artist_id: 1,
                entity_kind: EntityKind::Track,
                entity_id: 1,
                role: "main".into(),
                credited_as: None,
                attributes: vec![],
                began: None,
                ended: None,
                order: None,
                source: "tags".into(),
                source_id: None,
            });
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        }
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let token = login(address, "alice");
        crate::parental_test_support::save_policy(
            address,
            &admin,
            "alice",
            crate::parental_test_support::policy(vec!["artist:blocked"]),
        );
        let mut socket = upgraded_socket(address, &token);
        socket.send_text(&prepared_request(&references[0]).to_string());
        let ServerFrame::Text(frame) = socket.next() else {
            panic!("whole-programme permission refusal before PCM")
        };
        assert_eq!(frame["type"], "error", "{frame}");
        assert_eq!(frame["code"], "parental_artist_blocked", "{frame}");
        assert!(!aede_core::conclusions::conclusions_path(&fixture.0.data_dir).exists());
        server.abort();
    });
}

#[test]
fn native_album_preparation_rechecks_authorization_after_queued_admission() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (references, _) = album(&fixture).await;
        let held = fixture
            .0
            .playback_preparation_slots
            .clone()
            .acquire_many_owned(2)
            .await
            .unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        let mut request = prepared_request(&references[0]);
        request["interactive"] = serde_json::json!(true);
        socket.send_text(&request.to_string());
        let ServerFrame::Text(queue) = socket.next() else {
            panic!("queue before preparation")
        };
        assert_eq!(queue["type"], "queue");
        assert_eq!(
            crate::accounts_test_support::http(
                address,
                "DELETE",
                "/api/auth/v1/session",
                Some(&token),
                ""
            )
            .0,
            204
        );
        drop(held);
        loop {
            match socket.next() {
                ServerFrame::Text(frame) if frame["type"] == "error" => {
                    assert_eq!(frame["code"], "authentication_expired", "{frame}");
                    break;
                }
                ServerFrame::Text(frame) if frame["type"] == "preparing" => {}
                _ => panic!("revoked preparation must not publish Format or PCM"),
            }
        }
        assert!(!aede_core::conclusions::conclusions_path(&fixture.0.data_dir).exists());
        server.abort();
    });
}

#[test]
fn cached_album_preparation_is_explicit_and_never_admits_unscoped_measurement_controls() {
    let mut input = prepared_request("track:source");
    input["measure_album_normalization"] = serde_json::json!(false);
    assert!(Start::parse(&input.to_string()).is_ok());
    for invalid in [
        serde_json::Value::Null,
        serde_json::json!("false"),
        serde_json::json!(1),
    ] {
        input["measure_album_normalization"] = invalid;
        assert!(Start::parse(&input.to_string()).is_err());
    }
    input["measure_album_normalization"] = serde_json::json!(false);
    input["prepare_album_normalization"] = serde_json::json!(false);
    assert!(Start::parse(&input.to_string()).is_err());
}

#[test]
fn cue_track_from_album_plays_with_default_album_normalization_without_spilling() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let music = fixture.0.data_dir.join("music");
        std::fs::create_dir(&music).unwrap();
        std::fs::write(
            music.join("disc.ape"),
            include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape"),
        ).unwrap();
        std::fs::write(
            music.join("disc.cue"),
            "TITLE \"Example Edition\"\nPERFORMER \"Example Artist\"\nFILE disc.ape WAVE\nTRACK 01 AUDIO\nTITLE First\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nTITLE Second\nINDEX 01 00:01:00",
        ).unwrap();
        let (catalog, report) = aede_core::scan::scan(
            &[music], None, &Default::default(), |_| {},
        ).unwrap();
        assert!(report.failures.is_empty(), "{report:?}");
        let edition = EntityRef::of(&catalog, EntityKind::Release, catalog.releases[0].id).unwrap();
        let path = fixture.0.data_dir.join(store::sqlite::FILE);
        store::save_catalog_only(&catalog, &path).unwrap();
        crate::runtime::refresh_catalog(&path, &fixture.0, &mut None, &mut None).await;
        assert!(fixture.0.catalog.read().await.is_none());
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let url = format!("/api/v1/presentation/tracks?limit=50&ref={}", crate::test_support::encoded(&edition.to_token()));
        let (status, body, _) = crate::accounts_test_support::http(address, "GET", &url, Some(&token), "");
        assert_eq!(status, 200, "{body}");
        let rows = body["items"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["title"], "First");
        assert_eq!(rows[1]["title"], "Second");
        assert_eq!(body["storage"]["total_bytes"], catalog.files[0].size);
        let reference = rows[0]["reference"].as_str().unwrap();
        let mut request = prepared_request(reference);
        request["measure_album_normalization"] = false.into();
        let mut socket = upgraded_socket(address, &token);
        socket.send_text(&request.to_string());
        let mut consumed = 0;
        loop {
            match socket.next() {
                ServerFrame::Binary(samples) => {
                    for frame in samples.as_chunks::<8>().0 {
                        let expected = ((consumed % 30_001) as f32 - 15_000.0) / 32768.0;
                        assert_eq!(f32::from_le_bytes(frame[..4].try_into().unwrap()), expected);
                        consumed += 1;
                    }
                    socket.send_text(&serde_json::json!({"type":"ack","frames":consumed}).to_string());
                }
                ServerFrame::Text(value) if value["type"] == "error" => panic!("{value}"),
                ServerFrame::Text(value) if value["type"] == "format" => {
                    assert_eq!(value["duration_ms"], 1000);
                    assert_eq!(value["sample_rate"], 44_100);
                    assert_eq!(value["channels"], 2);
                }
                ServerFrame::Text(value) if value["type"] == "eof" => {
                    assert_eq!(value["frames"], 44_100);
                    assert_eq!(consumed, 44_100);
                    break;
                }
                ServerFrame::Close => panic!("cue track closed before its verified EOF"),
                _ => {}
            }
        }
        drop(socket);
        server.abort();
    });
}
