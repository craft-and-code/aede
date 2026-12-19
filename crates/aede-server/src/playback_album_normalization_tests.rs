use super::*;
use crate::accounts_test_support::Fixture;
use crate::test_support::test_runtime;

#[cfg(unix)]
#[test]
fn frozen_album_gain_rejects_same_size_and_mtime_source_replacement() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (references, paths) = super::super::normalization_tests::album(&fixture).await;
        let (sources, _) = current_sources_with_album(
            &fixture.0,
            &[EntityRef::parse_token(&references[0]).unwrap()],
            true,
            None,
        )
        .await
        .unwrap();
        let files = sources
            .iter()
            .map(|source| aede_core::playback::loudness::identity(&source.path).unwrap())
            .collect();
        let prepared = Prepared {
            sources,
            files,
            gain: None,
            peak_scope: "listening_stereo",
        };
        assert!(prepared.gain().is_ok());
        let previous = std::fs::metadata(&paths[1]).unwrap().modified().unwrap();
        let replacement = fixture.0.data_dir.join("replacement.wav");
        let mut bytes = std::fs::read(&paths[1]).unwrap();
        bytes[46] ^= 0x80;
        std::fs::write(&replacement, bytes).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(previous))
            .unwrap();
        std::fs::rename(replacement, &paths[1]).unwrap();
        validate_source(&prepared.sources[1]).unwrap();
        assert!(
            prepared.gain().is_err(),
            "the frozen programme must retain the shared file-revision evidence"
        );
    });
}

#[test]
fn album_preparation_checks_future_cue_boundaries_before_the_first_pcm_format() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let music = fixture.0.data_dir.join("cue-album");
        fs::create_dir(&music).unwrap();
        let audio = music.join("disc.ape");
        let sheet = music.join("disc.cue");
        let original_audio = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
        fs::write(&audio, original_audio).unwrap();
        let original_sheet = "TITLE Edition\nPERFORMER Artist\nFILE disc.ape WAVE\nTRACK 01 AUDIO\nTITLE First\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nTITLE Second\nINDEX 01 00:00:25\nTRACK 03 AUDIO\nTITLE Third\nINDEX 01 00:00:50\n";
        fs::write(&sheet, original_sheet).unwrap();
        let (catalog, report) = aede_core::scan::scan(&[music], None, &Default::default(), |_| {}).unwrap();
        assert!(report.failures.is_empty(), "{report:?}");
        assert_eq!(catalog.tracks.len(), 3);
        let first = catalog.tracks.iter().find(|track| track.track_no == Some(1)).unwrap();
        let reference = EntityRef::of(&catalog, EntityKind::Track, first.id).unwrap();
        *fixture.0.catalog.write().await = Some(catalog);

        let (sources, _) = current_sources_with_album(&fixture.0, std::slice::from_ref(&reference), true, None).await.unwrap();
        assert_eq!(sources.len(), 3);
        let files = sources.iter().map(|source| aede_core::playback::loudness::identity(&source.path).unwrap()).collect();
        let frozen = Prepared { sources, files, gain: None, peak_scope: "listening_stereo" };
        let retitled = original_sheet.replace("TITLE Third", "TITLE Retitled");
        fs::write(&sheet, &retitled).unwrap();
        assert!(matches!(frozen.gain(), Ok(None)));

        let retimed = retitled.replace("INDEX 01 00:00:50", "INDEX 01 00:00:51");
        fs::write(&sheet, &retimed).unwrap();
        validate_playback_source(&frozen.sources[0]).expect("the requested track still has the same bounds");
        assert!(matches!(frozen.gain(), Err(error) if error.code == "source_changed"));

        let accounts = fixture.accounts();
        let (principal, _) = auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        for measure_missing in [false, true] {
            let request = serde_json::json!({"type":"start", "track":reference.to_token(),
                "client_dsp":true, "normalize":"album", "prepare_album_normalization":true,
                "measure_album_normalization":measure_missing});
            let start = Start::parse(&request.to_string()).unwrap();
            let (sources, catalog) = current_sources(&fixture.0, &start.references).await.unwrap();
            let (mut output, worker) = spawn(&fixture.0, &principal, sources,
                settings(catalog, fixture.0.data_dir.clone(), &start),
                Arc::new(AtomicBool::new(false)), true, measure_missing);
            let mut failed = false;
            while let Some(event) = output.recv().await {
                match event {
                    ProducerEvent::Preparing => {}
                    ProducerEvent::Error(error) => { assert_eq!(error.code, "source_changed"); failed = true; }
                    _ => panic!("a retimed album member must be refused before declaring a PCM format"),
                }
            }
            worker.await.unwrap();
            assert!(failed);
        }
        assert_eq!(fs::read(&audio).unwrap(), original_audio);
        assert_eq!(fs::read_to_string(&sheet).unwrap(), retimed);
        assert!(!aede_core::conclusions::conclusions_path(&fixture.0.data_dir).exists());
    });
}

#[test]
fn cancelled_album_preparation_releases_queued_catalogue_snapshot_before_worker_availability() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let (references, paths) = super::super::normalization_tests::album(&fixture).await;
        let accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let start = Start::parse(
            &serde_json::json!({
                "type":"start", "track":references[0], "interactive":true,
                "client_dsp":true, "normalize":"album", "prepare_album_normalization":true,
                "measure_album_normalization":false,
            })
            .to_string(),
        )
        .unwrap();
        let (sources, catalog) = current_sources(&fixture.0, &start.references)
            .await
            .unwrap();
        let baseline_config = settings(catalog.clone(), fixture.0.data_dir.clone(), &start);
        let config = settings(catalog, fixture.0.data_dir.clone(), &start);
        let catalog_path = store::catalog_path(&fixture.0.data_dir);
        let user_path = user::user_path(&fixture.0.data_dir);
        let cache_path = aede_core::conclusions::conclusions_path(&fixture.0.data_dir);
        let untouched = paths
            .iter()
            .chain([&catalog_path, &user_path, &cache_path])
            .map(|path| (path.clone(), std::fs::read(path).ok()))
            .collect::<Vec<_>>();
        // The exact same source/settings form an admissible complete-album
        // preparation and reach real PCM when its worker is available.
        let (mut output, baseline) = spawn(
            &fixture.0,
            &principal,
            sources.clone(),
            baseline_config,
            Arc::new(AtomicBool::new(false)),
            true,
            false,
        );
        let mut formatted = false;
        let mut audio = false;
        let mut ended = false;
        while let Some(event) = output.recv().await {
            match event {
                ProducerEvent::Format(format) => {
                    assert!(format.album_normalization.is_some());
                    formatted = true;
                }
                ProducerEvent::Audio { bytes, .. } => audio |= !bytes.is_empty(),
                ProducerEvent::Eof { .. } => ended = true,
                ProducerEvent::Error(failure) => panic!("baseline preparation: {}", failure.code),
                _ => {}
            }
        }
        baseline.await.unwrap();
        assert!(formatted && audio && ended);
        let capacity = fixture.0.playback_preparation_slots.available_permits();
        let (release, blocker) = crate::test_support::hold_blocking_worker().await;
        let cancelled = Arc::new(AtomicBool::new(false));
        let (output, mut job) = spawn(
            &fixture.0,
            &principal,
            sources,
            config,
            cancelled.clone(),
            true,
            false,
        );
        // Read-lock acquisition happens before the source-selector worker is
        // queued. This observes the real preparation permit and snapshot,
        // without pausing a fake callback or depending on a scheduling sleep.
        let admitted = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if fixture.0.playback_preparation_slots.available_permits() == capacity - 1
                    && fixture.0.catalog.try_write().is_err()
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .is_ok();
        // Both actual callers do this after preparation Stop/disconnect:
        // retire the producer, then close its bounded outgoing receiver.
        cancelled.store(true, AtomicOrdering::Release);
        drop(output);
        let outcome = tokio::time::timeout(Duration::from_millis(500), &mut job).await;
        let retired_before_release = matches!(&outcome, Ok(Ok(())));
        let publication_available = fixture.0.catalog.try_write().is_ok();
        let returned_capacity = fixture.0.playback_preparation_slots.available_permits();
        // The old outer job waits for this worker despite cancellation. Drain
        // it and its subsequent cancelled stage before any behavior assertion.
        drop(release);
        blocker.await.unwrap();
        if outcome.is_err() {
            job.await.unwrap();
        }
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        let mut failures = Vec::new();
        if !admitted {
            failures.push("the real programme selection never acquired its preparation snapshot");
        }
        if !retired_before_release {
            failures.push("cancelled album job waited for a blocking worker instead of retiring");
        }
        if !publication_available {
            failures.push("cancelled album job still prevents catalogue publication");
        }
        if returned_capacity != capacity {
            failures.push("cancelled queued selection still occupies preparation admission");
        }
        for (path, before) in untouched {
            assert_eq!(
                std::fs::read(path).ok(),
                before,
                "source/catalogue/cache/private bytes changed"
            );
        }
        assert_eq!(
            fixture.0.playback_preparation_slots.available_permits(),
            capacity
        );
        assert!(fixture.0.catalog.try_write().is_ok());
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn cancelled_album_preparation_retains_admission_for_a_running_catalogue_selector() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let (references, paths) = super::super::normalization_tests::album(&fixture).await;
        let accounts = fixture.accounts();
        let (principal, _) =
            auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
        let mut policy = aede_core::parental::ParentalStore::default();
        policy
            .set_policy(
                &principal.owner,
                aede_core::parental::Policy {
                    enabled: true,
                    blocked_artists: vec!["artist:unselected".into()],
                    ..Default::default()
                },
                0,
            )
            .unwrap();
        let policy_path = aede_core::parental::path(&fixture.0.data_dir);
        policy.save(&policy_path).unwrap();
        let projected =
            crate::parental::scoped(fixture.0.clone(), principal.owner.clone(), false, true)
                .await
                .unwrap();
        let start = Start::parse(
            &serde_json::json!({
                "type":"start", "track":references[0], "interactive":true,
                "client_dsp":true, "normalize":"album", "prepare_album_normalization":true,
                "measure_album_normalization":false,
            })
            .to_string(),
        )
        .unwrap();
        let (sources, catalog) = current_sources(&projected, &start.references)
            .await
            .unwrap();
        let config = settings(catalog.clone(), fixture.0.data_dir.clone(), &start);
        let (mut output, baseline) = spawn(
            &projected,
            &principal,
            sources.clone(),
            settings(catalog, fixture.0.data_dir.clone(), &start),
            Arc::new(AtomicBool::new(false)),
            true,
            false,
        );
        let mut formatted = false;
        let mut audio = false;
        let mut ended = false;
        while let Some(event) = output.recv().await {
            match event {
                ProducerEvent::Format(_) => formatted = true,
                ProducerEvent::Audio { bytes, .. } => audio |= !bytes.is_empty(),
                ProducerEvent::Eof { .. } => ended = true,
                ProducerEvent::Error(failure) => panic!("baseline preparation: {}", failure.code),
                _ => {}
            }
        }
        baseline.await.unwrap();
        assert!(formatted && audio && ended);

        // A fresh scope has no retained artist-identity base. Reusing the
        // already-cached visible graph does not initialize that separate base.
        let mut state =
            crate::parental::scoped(fixture.0.clone(), principal.owner.clone(), false, false)
                .await
                .unwrap();
        state.catalog = projected.catalog.clone();
        let shared = state
            .parental_scope
            .as_ref()
            .unwrap()
            .shared_catalog
            .clone();
        assert!(!Arc::ptr_eq(&state.catalog, &shared));
        assert!(
            crate::parental::visible_sources(&state, aede_core::sources::Sources::default(),)
                .is_err()
        );
        let catalog_path = store::catalog_path(&fixture.0.data_dir);
        let user_path = user::user_path(&fixture.0.data_dir);
        let cache_path = aede_core::conclusions::conclusions_path(&fixture.0.data_dir);
        let untouched = paths
            .iter()
            .chain([&catalog_path, &user_path, &cache_path, &policy_path])
            .map(|path| (path.clone(), std::fs::read(path).ok()))
            .collect::<Vec<_>>();
        let capacity = state.playback_preparation_slots.available_permits();
        let visible_guard = state.catalog.write().await;
        let cancelled = Arc::new(AtomicBool::new(false));
        let (mut output, mut job) = spawn(
            &state,
            &principal,
            sources,
            config,
            cancelled.clone(),
            true,
            false,
        );
        // selected_sources initializes the identity base only after taking
        // ownership of the shared snapshot, before waiting for this visible
        // write-lock. Unlike a queued task, this worker has actually started.
        let running = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if crate::parental::visible_sources(&state, aede_core::sources::Sources::default())
                    .is_ok()
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .is_ok();
        let admitted = state.playback_preparation_slots.available_permits() == capacity - 1;
        let snapshot_taken = shared.try_write().is_err();
        let no_publication = matches!(output.try_recv(), Err(mpsc::error::TryRecvError::Empty));
        cancelled.store(true, AtomicOrdering::Release);
        drop(output);
        let outcome = tokio::time::timeout(Duration::from_millis(500), &mut job).await;
        let join_ok = match &outcome {
            Ok(result) => result.is_ok(),
            Err(_) => true,
        };
        let retained_capacity = state.playback_preparation_slots.available_permits();
        let retained_snapshot = shared.try_write().is_err();
        // Release and drain every real task before the red assertion, even
        // when cancellation already completed the outer job prematurely.
        drop(visible_guard);
        if outcome.is_err() {
            job.await.unwrap();
        }
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        assert!(join_ok, "the outer preparation job must not panic");
        assert!(
            running && admitted && snapshot_taken,
            "the real selector must start and retain its shared snapshot"
        );
        assert!(
            no_publication,
            "a blocked source selection cannot publish format or PCM"
        );
        assert!(
            retained_snapshot,
            "a started selector owns its snapshot until work finishes"
        );
        assert_eq!(
            state.playback_preparation_slots.available_permits(),
            capacity
        );
        assert!(shared.try_write().is_ok());
        for (path, before) in untouched {
            assert_eq!(
                std::fs::read(path).ok(),
                before,
                "source/catalogue/cache/private/policy bytes changed"
            );
        }
        assert_eq!(
            retained_capacity,
            capacity - 1,
            "cancellation must not return admission while the real selector is still running"
        );
    });
}
