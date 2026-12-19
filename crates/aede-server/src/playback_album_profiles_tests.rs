use super::*;

#[test]
fn admitted_playback_waits_for_album_profile_preparation_capacity_instead_of_refusing_a_burst() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = crate::accounts_test_support::Fixture::new();
        let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
        let reference = EntityRef::parse_token(&installed.reference).unwrap();
        let accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let _playback = fixture
            .0
            .playback_slots
            .clone()
            .try_acquire_owned()
            .unwrap();
        let preparation_capacity = fixture.0.playback_preparation_slots.available_permits();
        let preparations = fixture
            .0
            .playback_preparation_slots
            .clone()
            .acquire_many_owned(preparation_capacity.try_into().unwrap())
            .await
            .unwrap();
        let start = Start::parse(
            &serde_json::json!({
                "type":"start", "track": installed.reference, "interactive":true,
                "normalize":"off", "album_dsp":"client",
            })
            .to_string(),
        )
        .unwrap();
        let selected = [reference];
        let mut pending = Box::pin(sources(&fixture.0, &selected, &principal, &start));
        std::future::poll_fn(|cx| {
            assert!(pending.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        // The sole blocking worker completes source preparation before this barrier.
        // Polling afterwards isolates profile admission from that earlier async work.
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        std::future::poll_fn(|cx| {
            assert!(
                pending.as_mut().poll(cx).is_pending(),
                "profile loading must wait for preparation admission"
            );
            std::task::Poll::Ready(())
        })
        .await;
        drop(preparations);
        let (sources, _) = pending
            .await
            .unwrap_or_else(|failure| panic!("admitted playback failed: {}", failure.code));
        assert_eq!(sources.len(), 1);
        assert!(sources[0].album_dsp.is_none());
        assert_eq!(
            fixture.0.playback_preparation_slots.available_permits(),
            preparation_capacity
        );
    });
}

#[tokio::test]
async fn source_corrections_follow_the_current_owner_and_explicit_processing_intent() {
    let fixture = crate::accounts_test_support::Fixture::new();
    let accounts = fixture.accounts();
    let (alice, _) =
        auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
    let (bob, _) =
        auth::start_session(&fixture.0, &accounts, accounts.find("bob").unwrap()).unwrap();
    {
        let mut held = fixture.0.catalog.write().await;
        let catalog = held.as_mut().unwrap();
        let paths: Vec<_> = catalog.files.iter().map(|file| file.path.clone()).collect();
        for path in paths {
            catalog.file_mtime_subseconds.insert(path, 0);
        }
    }
    let catalog = fixture.0.catalog.read().await.clone().unwrap();
    let reference = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let album = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut base = aede_audio::playback::PlaybackProfile::neutral();
    base.preamp = -3.;
    let mut data = UserData::default();
    data.entry(&alice.owner, &album, 1).album_dsp =
        Some(Arc::new(user::AlbumProfile::from_profile(&base).unwrap()));
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
    let start=Start::parse(&serde_json::json!({"type":"start","track":reference.to_token(),"interactive":true,"normalize":"off","album_dsp":"client"}).to_string()).unwrap();
    let reader = StoreLock::try_read(&fixture.0.data_dir).unwrap();
    let (captured, _) = sources(&fixture.0, std::slice::from_ref(&reference), &alice, &start)
        .await
        .unwrap();
    drop(reader);
    assert_eq!(captured[0].album_dsp.as_ref().unwrap().preamp_db(), -3.);
    let (other, _) = sources(&fixture.0, std::slice::from_ref(&reference), &bob, &start)
        .await
        .unwrap();
    assert!(other[0].album_dsp.is_none());
    let bypass=Start::parse(&serde_json::json!({"type":"start","track":reference.to_token(),"interactive":true,"normalize":"off"}).to_string()).unwrap();
    assert!(
        sources(
            &fixture.0,
            std::slice::from_ref(&reference),
            &alice,
            &bypass
        )
        .await
        .unwrap()
        .0[0]
            .album_dsp
            .is_none()
    );
    data.entry(&alice.owner, &album, 2).album_dsp = None;
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
    assert!(
        sources(&fixture.0, std::slice::from_ref(&reference), &alice, &start)
            .await
            .unwrap()
            .0[0]
            .album_dsp
            .is_none()
    );
    assert!(captured[0].album_dsp.is_some());
}

#[tokio::test]
async fn client_delivery_preserves_wire_pcm_and_server_delivery_applies_album_gain_once() {
    let fixture = crate::accounts_test_support::Fixture::new();
    let installed = crate::playback_test_support::install_stereo_wav(&fixture, 4000).await;
    let original = std::fs::read(&installed.path).unwrap();
    let reference = EntityRef::parse_token(&installed.reference).unwrap();
    let (sources, catalog) = current_sources(&fixture.0, std::slice::from_ref(&reference))
        .await
        .unwrap();
    let mut profile = aede_audio::playback::PlaybackProfile::neutral();
    profile.preamp = -6.;
    let album = Arc::new(user::AlbumProfile::from_profile(&profile).unwrap());
    let render = |delivery: &str, correction: bool, target: f64| {
        let mut sources = sources.clone();
        if correction {
            sources[0].album_dsp = Some(album.clone());
        }
        let start=Start::parse(&serde_json::json!({"type":"start","track":installed.reference,"normalize":"off","interactive":true,"album_dsp":delivery}).to_string()).unwrap();
        let mut config = settings(catalog.clone(), fixture.0.data_dir.clone(), &start);
        config.target_lufs = target;
        configure(&mut config, &sources);
        let (mut receiver, worker) =
            spawn_producer(sources, config, Arc::new(AtomicBool::new(false)));
        async move {
            let mut samples = Vec::new();
            let mut format = None;
            while let Some(event) = receiver.recv().await {
                match event {
                    ProducerEvent::Format(value) => format = Some(value),
                    ProducerEvent::Audio { bytes, .. } => samples.extend(
                        bytes
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|b| f32::from_le_bytes(*b)),
                    ),
                    ProducerEvent::Error(failure) => panic!("{failure:?}"),
                    _ => {}
                }
            }
            worker.await.unwrap();
            (format.unwrap(), samples)
        }
    };
    let (legacy, baseline) = render("off", false, -18.).await;
    let (empty, unchanged) = render("client", false, -18.).await;
    assert_eq!(baseline, unchanged);
    assert!(legacy.client_dsp.is_none());
    assert!(empty.client_dsp.is_none());
    let (client, wire) = render("client", true, -18.).await;
    assert_eq!(wire, baseline);
    assert_eq!(client.client_dsp, Some(true));
    assert_eq!(client.album_dsp, Some(album.document()));
    let (server, processed) = render("server", true, -18.).await;
    assert!(server.album_dsp.is_none());
    assert!(server.client_dsp.is_none());
    assert_eq!(processed.len(), baseline.len());
    let scale = 10_f32.powf(-6. / 20.);
    assert!(
        processed
            .iter()
            .zip(&baseline)
            .all(|(actual, raw)| (*actual - *raw * scale).abs() < 0.000001)
    );
    let (_, without_measurement) = render("server", true, -23.).await;
    assert_eq!(
        without_measurement, processed,
        "an album offset is not loudness evidence"
    );
    assert_eq!(std::fs::read(&installed.path).unwrap(), original);
}

#[test]
fn original_dsd_and_integer_routes_refuse_album_correction_intent() {
    for route in [
        serde_json::json!({"dsd_output":"dop"}),
        serde_json::json!({"pcm_encoding":"s32le_v1"}),
    ] {
        let mut value = serde_json::json!({"type":"start","track":"track:/music/source.flac","interactive":true,"normalize":"off","album_dsp":"server"});
        value
            .as_object_mut()
            .unwrap()
            .extend(route.as_object().unwrap().clone());
        assert!(Start::parse(&value.to_string()).is_err());
    }
}

async fn album_profile_events(
    sources: Vec<TrackSource>,
    settings: ProducerSettings,
) -> Vec<ProducerEvent> {
    let (mut receiver, worker) =
        spawn_producer(sources, settings, Arc::new(AtomicBool::new(false)));
    let mut events = Vec::new();
    while let Some(event) = receiver.recv().await {
        events.push(event);
    }
    worker.await.unwrap();
    events
}

#[tokio::test]
async fn incompatible_album_eq_is_refused_before_format_and_preserves_a_completed_predecessor() {
    let fixture = crate::accounts_test_support::Fixture::new();
    let installed = crate::playback_test_support::install_wav(&fixture, 4_000).await;
    let reference = EntityRef::parse_token(&installed.reference).unwrap();
    let (mut sources, catalog) = current_sources(&fixture.0, &[reference]).await.unwrap();
    let uncorrected = sources[0].clone();
    let mut profile = aede_audio::playback::PlaybackProfile::neutral();
    let eq = &mut profile.effects.equalizer;
    eq.enabled = true;
    eq.bands[0].enabled = true;
    eq.bands[0].gain_db = 3.;
    eq.right = Some(Box::new(eq.clone()));
    eq.channels_linked = false;
    sources[0].album_dsp = Some(Arc::new(
        user::AlbumProfile::from_profile(&profile).unwrap(),
    ));

    for delivery in ["client", "server"] {
        let start = Start::parse(
            &serde_json::json!({
                "type":"start", "track":installed.reference, "normalize":"off",
                "interactive":true, "album_dsp":delivery,
            })
            .to_string(),
        )
        .unwrap();
        let mut settings = settings(catalog.clone(), fixture.0.data_dir.clone(), &start);
        configure(&mut settings, &sources);
        let events = album_profile_events(sources.clone(), settings).await;
        assert!(
            matches!(events.as_slice(), [ProducerEvent::Error(error)] if error.code == "processing_failed"),
            "{delivery} must refuse an independent correction for a mono source before sending format or PCM"
        );
    }

    let start = Start::parse(
        &serde_json::json!({
            "type":"start", "tracks":[installed.reference, installed.reference],
            "normalize":"off", "sample_rate":16_000, "album_dsp":"server",
        })
        .to_string(),
    )
    .unwrap();
    let settings = settings(catalog, fixture.0.data_dir.clone(), &start);
    let events = album_profile_events(vec![uncorrected, sources.remove(0)], settings).await;
    assert!(
        matches!(events.last(), Some(ProducerEvent::Error(error)) if error.code == "processing_failed")
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ProducerEvent::Track(track) if track.index != 0))
    );
    let completed = events.iter().find_map(|event| match event {
        ProducerEvent::TrackEnd(track) => Some((track.index, track.end_frame)),
        _ => None,
    });
    assert_eq!(
        completed,
        Some((0, 8_000)),
        "the first track retains its resampler tail and end marker"
    );
    let frames: u64 = events
        .iter()
        .filter_map(|event| match event {
            ProducerEvent::Audio { frames, .. } => Some(*frames),
            _ => None,
        })
        .sum();
    assert_eq!(frames, 8_000);
}

#[tokio::test]
async fn client_peak_requires_evidence_for_the_admitted_programme_and_effects() {
    let fixture = crate::accounts_test_support::Fixture::new();
    let installed = crate::playback_test_support::install_stereo_wav(&fixture, 4_000).await;
    let reference = EntityRef::parse_token(&installed.reference).unwrap();
    let (sources, mut catalog) = current_sources(&fixture.0, &[reference]).await.unwrap();
    assert!(sources[0].album.is_some());
    let file = &sources[0].file;
    let mut report = aede_core::json::Json::obj();
    report.set("format", "WAV".into());
    catalog.analyses.push(aede_core::analysis::FileAnalysis {
        path: file.path.clone(),
        source: "flaccompagnon".into(),
        size_bytes: file.size,
        modified_unix: file.mtime,
        source_data: Some(report),
        true_peak_dbtp: Some(-6.),
        ..Default::default()
    });
    let mut profile = aede_audio::playback::PlaybackProfile::neutral();
    profile.effects.equalizer.enabled = true;
    profile.effects.equalizer.bands[0].enabled = true;
    profile.effects.equalizer.bands[0].gain_db = 3.;
    let album_profile = Arc::new(user::AlbumProfile::from_profile(&profile).unwrap());
    for (normalize, server_eq, expected_peak) in [
        ("track", false, Some(10_f64.powf(-6. / 20.))),
        ("album", false, None),
        ("track", true, None),
    ] {
        let start = Start::parse(
            &serde_json::json!({
                "type":"start", "track":installed.reference, "normalize":normalize,
                "interactive":true, "client_dsp":true,
                "album_dsp":if server_eq { "server" } else { "off" },
            })
            .to_string(),
        )
        .unwrap();
        let mut sources = sources.clone();
        if server_eq {
            sources[0].album_dsp = Some(album_profile.clone());
        }
        let settings = settings(catalog.clone(), fixture.0.data_dir.clone(), &start);
        let events = album_profile_events(sources, settings).await;
        let Some(ProducerEvent::Format(format)) = events.first() else {
            panic!("expected PCM format in {normalize} mode");
        };
        assert_eq!(
            format.pcm_peak, expected_peak,
            "{normalize}, server EQ={server_eq}"
        );
    }
}

#[tokio::test]
async fn album_profile_preparation_waits_for_a_short_personal_store_writer() {
    let fixture = crate::accounts_test_support::Fixture::new();
    let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
    let reference = EntityRef::parse_token(&installed.reference).unwrap();
    let accounts = fixture.accounts();
    let (principal, _) =
        auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
    let held = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
    let start = Start::parse(&serde_json::json!({"type":"start","track":installed.reference,"interactive":true,"normalize":"off","album_dsp":"client"}).to_string()).unwrap();
    let selected = [reference];
    let mut pending = Box::pin(sources(&fixture.0, &selected, &principal, &start));
    let early = tokio::time::timeout(Duration::from_millis(150), pending.as_mut()).await;
    drop(held);
    assert!(
        early.is_err(),
        "a short store write must not immediately refuse DSP: {:?}",
        early.err()
    );
    let (sources, _) = pending
        .await
        .unwrap_or_else(|e| panic!("DSP preparation failed: {}", e.code));
    assert_eq!(sources.len(), 1);
    assert!(sources[0].album_dsp.is_none());
}

#[tokio::test]
async fn album_profile_preparation_reports_store_failures_without_checkpoint_diagnostics() {
    for ending in ["busy", "enrichment", "corrupt", "revoked", "shutdown"] {
        let fixture = crate::accounts_test_support::Fixture::new();
        let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
        let reference = EntityRef::parse_token(&installed.reference).unwrap();
        let mut accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let held = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
        let path = user::user_path(&fixture.0.data_dir);
        if ending == "corrupt" {
            std::fs::write(&path, b"retained malformed data").unwrap();
        }
        let start = Start::parse(&serde_json::json!({"type":"start","track":installed.reference,"interactive":true,"normalize":"off","album_dsp":"client"}).to_string()).unwrap();
        let selected = [reference];
        let mut pending = Box::pin(sources(&fixture.0, &selected, &principal, &start));
        if ending == "enrichment" {
            crate::jobs::tests::mark_running_enrichment(&fixture.0);
        }
        let result = if matches!(ending, "busy" | "enrichment") {
            let failure = tokio::time::timeout(Duration::from_secs(4), pending.as_mut())
                .await
                .unwrap();
            drop(held);
            failure
        } else {
            assert!(
                tokio::time::timeout(Duration::from_millis(150), pending.as_mut())
                    .await
                    .is_err()
            );
            if ending == "revoked" {
                accounts.revoke("alice", 20).unwrap();
                aede_core::accounts::save(
                    &accounts,
                    &aede_core::accounts::accounts_path(&fixture.0.data_dir),
                )
                .unwrap();
            } else if ending == "shutdown" {
                let _ = fixture.0.shutdown.send(());
            }
            drop(held);
            pending.await
        };
        let failure = result.err().expect("preparation must refuse this state");
        assert_eq!(
            failure.code,
            match ending {
                "busy" => "album_profile_busy",
                "enrichment" => "enrichment_playback_busy",
                "corrupt" => "album_profile_unavailable",
                "revoked" => "authentication_expired",
                "shutdown" => "server_shutdown",
                _ => unreachable!(),
            }
        );
        if ending == "corrupt" {
            assert_eq!(std::fs::read(path).unwrap(), b"retained malformed data");
        }
    }
}

#[test]
fn album_profile_preparation_refuses_shutdown_while_queued_and_after_work_completes() {
    let mut failures = Vec::new();
    for result_ready in [false, true] {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let fixture = crate::accounts_test_support::Fixture::new();
            let installed = crate::playback_test_support::install_wav(&fixture, 400).await;
            let reference = EntityRef::parse_token(&installed.reference).unwrap();
            let accounts = fixture.accounts();
            let (principal, _) =
                auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
            let album = {
                let catalog = fixture.0.catalog.read().await;
                let catalog = catalog.as_ref().unwrap();
                let track = catalog.track(reference.resolve(catalog).unwrap()).unwrap();
                EntityRef::of(catalog, EntityKind::Release, track.release_id.unwrap()).unwrap()
            };
            let mut profile = aede_audio::playback::PlaybackProfile::neutral();
            profile.preamp = -3.;
            let mut data = UserData::default();
            data.entry(&principal.owner, &album, 1).album_dsp =
                Some(Arc::new(user::AlbumProfile::from_profile(&profile).unwrap()));
            let user_path = user::user_path(&fixture.0.data_dir);
            user::save(&data, &user_path).unwrap();
            let catalog_path = store::catalog_path(&fixture.0.data_dir);
            let untouched = [&installed.path, &user_path, &catalog_path]
                .map(|path| (path.clone(), std::fs::read(path).unwrap()));
            let start = Start::parse(&serde_json::json!({
                "type":"start", "track":installed.reference, "interactive":true,
                "normalize":"off", "album_dsp":"client",
            }).to_string()).unwrap();
            let selected = [reference];
            let baseline = sources(&fixture.0, &selected, &principal, &start).await.unwrap();
            assert_eq!(baseline.0[0].album_dsp.as_ref().unwrap().preamp_db(), -3.);
            let capacity = fixture.0.playback_preparation_slots.available_permits();
            let _retained_shutdown = fixture.0.shutdown.subscribe();
            // Hold the worker before polling so even a fast source selector
            // cannot finish and start profile preparation in the first poll.
            let (release_sources, source_blocker) = crate::test_support::hold_blocking_worker().await;
            let mut pending = Box::pin(sources(&fixture.0, &selected, &principal, &start));
            std::future::poll_fn(|context| {
                assert!(pending.as_mut().poll(context).is_pending());
                std::task::Poll::Ready(())
            }).await;
            drop(release_sources);
            source_blocker.await.unwrap();
            // Finish current_sources without resuming its caller. The next
            // poll reaches the distinct private-profile worker admission.
            tokio::task::spawn_blocking(|| ()).await.unwrap();
            let (release, worker) = crate::test_support::hold_blocking_worker().await;
            std::future::poll_fn(|context| {
                assert!(pending.as_mut().poll(context).is_pending());
                std::task::Poll::Ready(())
            }).await;
            assert_eq!(fixture.0.playback_preparation_slots.available_permits(), capacity - 1);
            let mut held = Some((release, worker));
            if result_ready {
                let (release, worker) = held.take().unwrap();
                drop(release);
                worker.await.unwrap();
                // The profile result and shutdown will both be ready when the
                // suspended caller resumes; a stale result must not win.
                tokio::task::spawn_blocking(|| ()).await.unwrap();
            }
            fixture.0.shutdown.send(()).unwrap();
            let outcome = tokio::time::timeout(Duration::from_millis(500), pending.as_mut()).await;
            let refused_before_release = matches!(outcome, Ok(Err(StreamFailure {
                code:"server_shutdown", ..
            })));
            // Cleanup precedes every behavior assertion, including on the old
            // implementation whose queued JoinHandle wait ignores shutdown.
            drop(pending);
            if let Some((release, worker)) = held {
                drop(release);
                worker.await.unwrap();
            }
            tokio::task::spawn_blocking(|| ()).await.unwrap();
            if !refused_before_release {
                failures.push(format!(
                    "result_ready={result_ready}: profile preparation did not refuse shutdown before resuming the caller"
                ));
            }
            assert_eq!(fixture.0.playback_preparation_slots.available_permits(), capacity);
            assert!(fixture.0.catalog.try_write().is_ok());
            for (path, before) in untouched {
                assert_eq!(std::fs::read(path).unwrap(), before);
            }
        });
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
